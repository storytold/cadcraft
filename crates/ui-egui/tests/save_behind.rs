//! A user's save of a large drawing is written while the window goes on (#1078). In a test binary
//! of its own because the engine's I/O hooks are set once per process.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{BEHIND_FROM, IoHooks, set_io, set_write_as};
use cadcraft_engine::doc::{Block, Common, Drawing, EntityKind, Point, Space};
use cadcraft_engine::file_access::{AutomationRoots, confine};
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

use cadcraft_ui_egui::closing::Choice;
use cadcraft_ui_egui::{CadApp, Services, control, menus};

const ORIGINAL: &[u8] = b"original";

/// Writes the number of objects. A drawing with a layer HOLD is written only once `<path>.go` is
/// there; one with a layer FAIL can't be.
fn write(d: &Drawing, path: &str) -> Result<Vec<u8>, String> {
    let has = |n: &str| d.layers.iter().any(|l| l.name == n);
    let start = Instant::now();
    while has("HOLD") && !Path::new(&format!("{path}.go")).exists() {
        assert!(start.elapsed() < Duration::from_secs(60), "nobody let the save go on");
        std::thread::sleep(Duration::from_millis(5));
    }
    if has("FAIL") { Err("the disk is full".into()) } else { Ok(format!("objects {}", d.model.len()).into_bytes()) }
}

/// Reads only an empty drawing and one that references Plan.dxf.
fn read(bytes: &[u8], _: &str) -> Result<Drawing, String> {
    let mut d = Drawing::new_metric();
    match bytes {
        b"empty" => {}
        b"refers to the plan" => {
            let mut b = Block::new("Plan");
            b.xref_path = Some("Plan.dxf".into());
            d.blocks.insert("Plan".into(), std::sync::Arc::new(b));
        }
        _ => return Err("no reader in this test".into()),
    }
    Ok(d)
}

struct Case {
    app: CadApp,
    ctx: egui::Context,
    path: PathBuf,
}

impl Case {
    /// A drawing of `n` points with unsaved changes, opened from a file; `layers` tell [`write`]
    /// what to do.
    fn new(tag: &str, n: usize, layers: &[&str]) -> Self {
        set_io(IoHooks { read, write, plot: None });
        set_write_as(|d, path, _| write(d, path));
        let dir = std::env::temp_dir().join(format!("cadcraft-behind-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Plan.dxf");
        std::fs::write(&path, ORIGINAL).unwrap();
        let mut d = Drawing::new_metric();
        for i in 1..n {
            d.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(i as f64, 0.0, 0.0), angle: 0.0 })).unwrap();
        }
        let mut s = Session::empty();
        s.open_drawing(d, "Plan.dxf", Some(path.to_string_lossy().into_owned()));
        let mut app = CadApp::new(s, Services::default());
        for l in layers {
            app.session.execute("layer.new", &json!({ "name": l })).unwrap();
        }
        let mut c = Self { app, ctx: egui::Context::default(), path };
        c.draw();
        assert!(c.dirty());
        c
    }

    fn draw(&mut self) {
        self.app.session.execute("point", &json!({ "at": [0, 5] })).unwrap();
    }

    fn save(&mut self) {
        menus::activate(&mut self.app, "qsave");
    }

    fn dirty(&self) -> bool {
        self.app.session.docs[0].is_dirty()
    }

    fn on_disk(&self) -> String {
        String::from_utf8(std::fs::read(&self.path).unwrap()).unwrap()
    }

    fn go(&self) {
        std::fs::write(format!("{}.go", self.path.display()), "").unwrap();
    }

    fn frame(&mut self) {
        self.app.logic(&self.ctx);
    }

    /// Frames until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&CadApp) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}");
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn status(&self) -> String {
        self.app.status.clone().unwrap_or_default().0
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        self.go();
        self.app.session.finish_save();
        if let Some(d) = self.path.parent() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

const LARGE: usize = BEHIND_FROM;

#[test]
fn a_large_drawing_can_be_edited_while_it_is_saved_and_the_edit_stays_unsaved() {
    let mut c = Case::new("edit", LARGE, &["HOLD"]);
    c.save();
    assert!(c.app.session.saving().is_some(), "the save returned with the file still to be written");
    assert!(c.status().contains("Saving Plan.dxf"));
    c.draw();
    c.frame();
    assert_eq!(c.on_disk().as_bytes(), ORIGINAL, "the file is replaced only once the new one is ready");
    c.go();
    c.until("saved", |a| a.session.saving().is_none());
    assert_eq!(c.on_disk(), format!("objects {LARGE}"), "the drawing as it was when the save started");
    assert!(c.dirty(), "the edit made meanwhile is unsaved");
    assert!(c.status().contains("Saved Plan.dxf"));
    // Taking the edit back gives the drawing that was saved.
    c.app.session.execute("undo", &json!({})).unwrap();
    assert!(!c.dirty());
}

#[test]
fn a_small_drawing_is_saved_at_once() {
    let mut c = Case::new("small", 10, &[]);
    c.save();
    assert!(c.app.session.saving().is_none() && !c.dirty());
    assert_eq!(c.on_disk(), "objects 10");
}

#[test]
fn saving_again_meanwhile_saves_the_later_edits_too() {
    let mut c = Case::new("again", LARGE, &["HOLD"]);
    c.save();
    c.save();
    c.draw();
    c.save();
    c.go();
    c.until("saved with the edit", |a| !a.session.docs[0].is_dirty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
}

#[test]
fn closing_waits_for_the_file_and_does_not_ask() {
    let mut c = Case::new("close", LARGE, &["HOLD"]);
    c.save();
    c.app.request_close(None);
    c.frame();
    assert_eq!(c.app.session.docs.len(), 1);
    assert!(c.app.close_prompt().is_none(), "nothing to ask: the changes are being saved");
    c.go();
    c.until("closed", |a| a.session.docs.is_empty());
    assert_eq!(c.on_disk(), format!("objects {LARGE}"));
}

#[test]
fn quitting_waits_for_the_file() {
    let mut c = Case::new("quit", LARGE, &["HOLD"]);
    c.save();
    assert!(c.app.request_quit(), "the window stays until the file is written");
    c.frame();
    assert!(!c.app.quit_requested);
    c.go();
    c.until("quits", |a| a.quit_requested);
    assert!(!c.app.request_quit());
}

#[test]
fn quitting_asks_about_an_edit_made_meanwhile() {
    let mut c = Case::new("quit-edit", LARGE, &["HOLD"]);
    c.save();
    c.draw();
    assert!(c.app.request_quit());
    c.go();
    c.until("quits", |a| a.quit_requested);
    assert!(c.app.request_quit());
    assert_eq!(c.app.close_prompt(), Some("Plan.dxf"));
    // Save here closes only once this file is there too.
    c.app.answer_close(Choice::Save);
    assert!(c.app.session.docs.is_empty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
}

#[test]
fn a_failed_save_says_why_and_keeps_the_drawing_unsaved_and_open() {
    let mut c = Case::new("fail", LARGE, &["HOLD", "FAIL"]);
    c.save();
    c.app.request_close(None);
    c.go();
    c.until("over", |a| a.session.saving().is_none());
    c.frame();
    assert!(c.dirty() && c.app.session.docs.len() == 1);
    assert!(c.status().contains("the disk is full"), "{}", c.status());
    assert!(c.app.session.log.iter().any(|l| l.contains("the disk is full")));
    assert_eq!(c.on_disk().as_bytes(), ORIGINAL);
}

#[test]
fn a_file_someone_else_writes_meanwhile_is_not_replaced() {
    let mut c = Case::new("changed", LARGE, &[]);
    c.save();
    c.until("saved", |a| !a.session.docs[0].is_dirty());
    c.app.session.execute("layer.new", &json!({ "name": "HOLD" })).unwrap();
    c.save();
    assert!(c.app.session.saving().is_some());
    std::fs::write(&c.path, "a colleague's work").unwrap();
    c.go();
    c.until("over", |a| a.session.saving().is_none());
    assert_eq!(c.on_disk(), "a colleague's work");
    assert!(c.dirty());
    assert!(c.status().contains("changed on disk"), "{}", c.status());
    // The next save finds the change, and asks.
    c.save();
    assert!(c.app.save_changed.is_some());
}

#[test]
fn a_save_by_a_script_or_an_agent_returns_when_the_file_is_there() {
    let mut c = Case::new("agent", LARGE, &[]);
    let r = c.app.run("qsave", json!({})).unwrap();
    assert!(r.get("saving").is_none() && r["bytes"].is_u64());
    assert!(!c.dirty());
    assert_eq!(c.on_disk(), format!("objects {LARGE}"));
}

#[test]
fn a_save_by_an_agent_waits_for_the_users() {
    let mut c = Case::new("agent-waits", LARGE, &["HOLD"]);
    c.save();
    c.draw();
    c.go();
    c.app.run("qsave", json!({})).unwrap();
    assert!(!c.dirty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
    c.frame();
    assert!(!c.dirty(), "the first save's result does not take back the second's");
}

#[test]
fn a_command_running_meanwhile_goes_on() {
    let mut c = Case::new("running", LARGE, &["HOLD"]);
    c.app.start("line");
    c.app.cmdline("0,0");
    c.save();
    c.app.cmdline("10,0");
    c.go();
    c.until("saved", |a| a.session.saving().is_none());
    c.app.cmdline("20,0");
    c.app.cmdline("");
    assert_eq!(c.on_disk(), format!("objects {LARGE}"));
    assert_eq!(c.app.session.docs[0].doc.model.len(), LARGE + 2);
    assert!(c.dirty());
    assert_eq!(c.app.run("qsave", Value::Null), Ok(json!({ "path": c.path.to_string_lossy(), "saving": true })));
}

/// Save As to `name` beside the drawing's file, as the dialog starts it.
fn save_as(c: &mut Case, name: &str) -> PathBuf {
    let to = c.path.with_file_name(name);
    let path = to.to_string_lossy().into_owned();
    c.app.services.pick_save = Some(Box::new(move |_| Some(path.clone())));
    c.app.run("ui.saveas.pick", Value::Null).unwrap();
    to
}

#[test]
fn a_save_as_that_fails_leaves_the_original_alone_also_when_save_was_pressed_meanwhile() {
    let mut c = Case::new("as-fails", LARGE, &["HOLD", "FAIL"]);
    let copy = save_as(&mut c, "Copy.dxf");
    assert!(c.app.session.saving().is_some_and(|(_, p)| p.ends_with("Copy.dxf")));
    c.draw();
    c.save();
    // Now the drawing itself could be written.
    c.app.session.doc_mut().unwrap().layers.retain(|l| l.name != "FAIL" && l.name != "HOLD");
    std::fs::write(format!("{}.go", copy.display()), "").unwrap();
    c.until("over", |a| a.session.saving().is_none());
    for _ in 0..5 {
        c.frame();
    }
    assert_eq!(c.on_disk().as_bytes(), ORIGINAL, "Plan.dxf keeps what it had");
    assert!(c.app.session.saving().is_none() && c.dirty() && !copy.exists());
    assert!(c.status().contains("the disk is full"), "{}", c.status());
    // Pressed again, it is meant for Plan.dxf.
    c.save();
    c.until("saved", |a| !a.session.docs[0].is_dirty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
}

#[test]
fn a_save_as_sees_the_file_another_save_is_about_to_write() {
    let mut c = Case::new("as-exists", LARGE, &["HOLD"]);
    let target = save_as(&mut c, "New.dxf");
    // Another drawing, whose name is typed without the extension, so the file dialog did not ask.
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::ZERO, angle: 0.0 })).unwrap();
    c.app.session.open_drawing(d, "Other", None);
    c.app.ui.save_format = cadcraft_ui_egui::SaveFormat::Dxf;
    let typed = target.with_extension("").to_string_lossy().into_owned();
    c.app.services.pick_save = Some(Box::new(move |_| Some(typed.clone())));
    let go = format!("{}.go", target.display());
    assert!(!target.exists());
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(go, "").unwrap();
    });
    let r = c.app.run("ui.saveas.pick", Value::Null);
    later.join().unwrap();
    assert!(r.as_ref().is_err_and(|e| e.contains("already exists")), "{r:?}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), format!("objects {LARGE}"));
}

#[test]
fn a_typed_save_over_the_control_channel_returns_when_the_file_is_there_or_why_it_is_not() {
    let call = |c: &mut Case, text: &str| {
        let (req, _reply) = control::ControlRequest::new("cmdline.input", json!({ "text": text }));
        match control::handle(&mut c.app, &egui::Context::default(), &req) {
            control::Outcome::Done(v) => v["result"].clone(),
            control::Outcome::Screenshot { .. } => Value::Null,
        }
    };
    let mut c = Case::new("typed", LARGE, &[]);
    let r = call(&mut c, "qsave");
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(c.on_disk(), format!("objects {LARGE}"));
    assert!(!c.dirty());
    // With a user's save under way: also what was changed since.
    c.app.session.execute("layer.new", &json!({ "name": "HOLD" })).unwrap();
    c.save();
    c.draw();
    c.go();
    call(&mut c, "qsave");
    assert!(!c.dirty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
    // Also when there is nothing to add to what is being written, and when a save already waits.
    for later_edit in [false, true] {
        let _ = std::fs::remove_file(format!("{}.go", c.path.display()));
        c.draw();
        c.save();
        if later_edit {
            c.draw();
            c.save();
        }
        c.go();
        call(&mut c, "qsave");
        assert!(c.app.session.saving().is_none() && !c.dirty());
        assert_eq!(c.on_disk(), format!("objects {}", c.app.session.docs[0].doc.model.len()));
    }
    c.app.session.execute("layer.new", &json!({ "name": "FAIL" })).unwrap();
    c.save();
    let r = call(&mut c, "qsave");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("the disk is full")), "{r}");
    c.app.session.doc_mut().unwrap().layers.retain(|l| l.name != "FAIL");
    // Any other line does not wait.
    std::fs::remove_file(format!("{}.go", c.path.display())).unwrap();
    c.draw();
    c.save();
    call(&mut c, "point 1,1");
    assert!(c.app.session.saving().is_some());
    for (tag, n) in [("typed-fails", LARGE), ("typed-fails-small", 10)] {
        let mut c = Case::new(tag, n, &["FAIL"]);
        let r = call(&mut c, "qsave");
        assert!(r["error"].as_str().is_some_and(|e| e.contains("the disk is full")), "{r}");
        assert!(c.dirty());
    }
}

/// Whichever request starts a user's save, its reply comes once the file is there, or says why not.
#[test]
fn every_request_that_saves_replies_when_the_file_is_there_or_why_it_is_not() {
    let call = |c: &mut Case, method: &str, params: Value| {
        let (req, _reply) = control::ControlRequest::new(method, params);
        let control::Outcome::Done(v) = control::handle(&mut c.app, &egui::Context::default(), &req) else { panic!("no answer") };
        v
    };
    let routes = [
        ("cmdline.key", json!({ "key": "enter" })),
        ("ui.menu.invoke", json!({ "command": "qsave" })),
        ("ui.menu.invoke", json!({ "command": "ui.saveas.pick" })),
        ("engine.execute", json!({ "command": "ui.saveas.pick" })),
        ("app.save", Value::Null),
    ];
    for (method, params) in &routes {
        for n in [10, LARGE] {
            let what = format!("{method} {params} {n}");
            let mut c = Case::new("routes", n, &[]);
            let picked = c.path.to_string_lossy().into_owned();
            c.app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
            // The first QSAVE, for Enter to repeat.
            call(&mut c, "cmdline.input", json!({ "text": "qsave" }));
            c.draw();
            let r = call(&mut c, method, params.clone());
            assert!(r["ok"] == true && r["result"].get("error").is_none(), "{what}: {r}");
            assert!(c.app.session.saving().is_none() && !c.dirty(), "{what}");
            assert_eq!(c.on_disk(), format!("objects {}", n + 1), "{what}");
            c.app.session.execute("layer.new", &json!({ "name": "FAIL" })).unwrap();
            // That command is the last one now.
            c.app.session.note_user_command("qsave");
            let r = call(&mut c, method, params.clone());
            let error = r["error"].as_str().or(r["result"]["error"].as_str());
            assert!(error.is_some_and(|e| e.contains("the disk is full")), "{what}: {r}");
            assert!(c.dirty(), "{what}");
            // The failure is that request's alone.
            let r = call(&mut c, "ui.menu.invoke", json!({ "command": "ui.toggle.grid" }));
            assert!(r["result"].get("error").is_none(), "{what}: {r}");
        }
    }
}

#[test]
fn each_drawing_saved_meanwhile_is_saved_when_it_is_the_active_one_again() {
    let mut c = Case::new("several", LARGE, &["HOLD"]);
    let other = c.path.with_file_name("Other.dxf");
    std::fs::write(&other, ORIGINAL).unwrap();
    c.app.session.open_drawing(Drawing::new_metric(), "Other.dxf", Some(other.to_string_lossy().into_owned()));
    c.app.session.active = 0;
    c.save();
    c.draw();
    c.save();
    c.app.session.active = 1;
    c.draw();
    c.save();
    c.go();
    c.until("the active one saved", |a| !a.session.docs[1].is_dirty());
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "objects 1");
    assert!(c.dirty());
    assert!(c.app.session.log.iter().any(|l| l.contains("Plan.dxf has changes made after it was saved")), "{:?}", c.app.session.log);
    c.app.session.active = 0;
    c.until("the first one saved", |a| !a.session.docs[0].is_dirty());
    assert_eq!(c.on_disk(), format!("objects {}", LARGE + 1));
}

#[test]
fn closing_one_and_then_all_meanwhile_closes_all() {
    let mut c = Case::new("close-all", LARGE, &["HOLD"]);
    c.app.session.open_drawing(Drawing::new_metric(), "Other", None);
    c.app.session.active = 0;
    c.save();
    c.app.request_close(None);
    c.app.request_close_all();
    c.go();
    c.until("closed", |a| a.session.docs.is_empty());
}

#[test]
fn a_users_save_is_in_the_history_and_enter_repeats_it() {
    let mut c = Case::new("history", 10, &[]);
    c.save();
    assert!(c.app.session.log.iter().any(|l| l == "Command: QSAVE"));
    c.draw();
    assert_eq!(c.app.session.repeat_command(), Some("qsave"));
    c.app.cmdline("");
    c.until("saved", |a| !a.session.docs[0].is_dirty());
}

#[test]
fn only_a_command_that_reads_a_file_waits_for_the_one_being_written() {
    let mut c = Case::new("reads", LARGE, &["HOLD"]);
    let h = c.app.session.doc().unwrap().model.iter().next().unwrap().handle;
    c.app.session.execute("block", &json!({ "name": "Part", "handles": [h.hex()], "keep": "retain" })).unwrap();
    c.save();
    c.app.session.execute("insert", &json!({ "name": "Part", "at": [0, 0] })).unwrap();
    assert!(c.app.session.saving().is_some(), "the drawing has this block");
    c.go();
    let file = c.path.to_string_lossy().into_owned();
    // There is no reader here, so they fail, but only once the file is the new one.
    c.app.session.execute("insert", &json!({ "file": file, "name": "Plan", "at": [0, 0] })).unwrap_err();
    assert!(c.app.session.saving().is_none());
    assert_ne!(c.on_disk().as_bytes(), ORIGINAL);
    // A blank drawing reads no file.
    c.draw();
    c.save();
    c.app.session.execute("new", &json!({ "metric": true })).unwrap();
    assert!(c.app.session.saving().is_some());
    c.app.session.active = 0;
    c.app.session.finish_save();
    for (id, p) in [
        ("new", json!({ "template": file })),
        ("import", json!({ "path": file })),
        ("layout.template", json!({ "path": file, "layouts": "*" })),
        ("blocklibrary", json!({ "path": file })),
        ("blocklibimport", json!({ "path": file, "name": "Library" })),
    ] {
        c.draw();
        c.save();
        assert!(c.app.session.saving().is_some());
        c.app.session.execute(id, &p).unwrap_err();
        assert!(c.app.session.saving().is_none(), "{id}");
    }
}

#[test]
fn a_command_that_writes_a_drawing_file_comes_after_the_save_under_way() {
    let mut c = Case::new("writes", LARGE, &[]);
    c.app.session.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    for ext in ["dwt", "dxf"] {
        let target = c.path.with_file_name(format!("Out.{ext}"));
        let path = target.to_string_lossy().into_owned();
        c.draw();
        c.save();
        assert!(c.app.session.saving().is_some());
        let (id, p) = if ext == "dwt" { ("layout.saveas", json!({ "name": "Sheet", "path": path })) } else { ("export", json!({ "path": path })) };
        c.app.session.execute(id, &p).unwrap();
        assert!(c.app.session.saving().is_none(), "{id}");
        assert!(target.exists());
    }
}

/// The answers typed at the prompts of a command come after a save that started since it did.
#[test]
fn a_file_written_from_a_prompt_comes_after_the_save_under_way() {
    let mut c = Case::new("prompts", LARGE, &[]);
    let block = json!({ "name": "PART", "base": [0, 5], "handles": [c.app.session.docs[0].doc.model.iter().last().unwrap().handle.hex()] });
    c.app.session.execute("block", &block).unwrap();
    let target = c.path.with_file_name("Part.dxf");
    let path = target.to_string_lossy().into_owned();
    c.draw();
    c.save();
    c.app.session.execute("-wblock", &json!({ "path": path, "name": "PART" })).unwrap();
    assert!(c.app.session.saving().is_none() && target.exists());
    std::fs::remove_file(&target).unwrap();
    for answer in ["-wblock", &path, "", "PART"] {
        assert!(!target.exists());
        c.save();
        assert!(c.app.session.saving().is_some());
        assert_eq!(c.app.cmdline(answer), None);
        assert!(c.app.session.saving().is_none(), "{answer}");
    }
    assert!(target.exists());
}

#[test]
fn a_save_as_that_failed_drops_the_save_that_waits_also_when_another_save_starts_first() {
    let mut c = Case::new("fail-then-other", LARGE, &["HOLD", "FAIL"]);
    let mut d = c.app.session.docs[0].doc.as_ref().clone();
    d.layers.retain(|l| l.name != "HOLD" && l.name != "FAIL");
    let other = c.path.with_file_name("Other.dxf");
    std::fs::write(&other, ORIGINAL).unwrap();
    let target = save_as(&mut c, "New.dxf");
    c.draw();
    c.save();
    std::fs::write(format!("{}.go", target.display()), "").unwrap();
    // A command takes the failure in and another drawing's save starts, all before the next frame.
    c.app.session.finish_save();
    c.app.session.doc_mut().unwrap().layers.retain(|l| l.name != "FAIL");
    c.go();
    c.app.session.open_drawing(d, "Other.dxf", Some(other.to_string_lossy().into_owned()));
    c.draw();
    c.app.session.save_behind("qsave", &json!({})).unwrap();
    assert!(c.app.session.saving().is_some());
    c.until("the other saved", |a| a.session.saving().is_none() && !a.session.docs[1].is_dirty());
    c.app.session.active = 0;
    for _ in 0..3 {
        c.frame();
    }
    assert!(c.app.session.saving().is_none() && c.dirty());
    assert_eq!(c.on_disk().as_bytes(), ORIGINAL, "the later edits don't go to the file the user left");
}

#[test]
fn a_typed_save_that_only_asks_keeps_the_error_of_the_one_before() {
    let mut c = Case::new("typed-asks", LARGE, &["HOLD"]);
    c.go();
    c.save();
    c.until("saved", |a| !a.session.docs[0].is_dirty());
    std::fs::remove_file(format!("{}.go", c.path.display())).unwrap();
    c.draw();
    c.save();
    c.draw();
    // Another program changes the file meanwhile.
    std::fs::write(&c.path, b"by another program").unwrap();
    c.go();
    let (req, _reply) = control::ControlRequest::new("cmdline.input", json!({ "text": "qsave" }));
    let control::Outcome::Done(r) = control::handle(&mut c.app, &egui::Context::default(), &req) else { panic!("no answer") };
    assert!(c.app.save_changed.is_some(), "it asks");
    assert!(r["result"]["error"].is_string(), "{r}");
    assert!(c.dirty());
    assert_eq!(c.on_disk(), "by another program");
}

#[test]
fn a_save_an_agent_leaves_for_later_stays_within_its_folders() {
    for user_too in [false, true] {
        let mut c = Case::new(if user_too { "agent-user" } else { "agent-later" }, LARGE, &["HOLD"]);
        c.save();
        c.draw();
        let nowhere = AutomationRoots::none();
        confine(Some(&nowhere), || c.save());
        if user_too {
            c.save();
        }
        c.go();
        c.until("over", |a| a.session.saving().is_none());
        for _ in 0..3 {
            c.frame();
        }
        c.until("over", |a| a.session.saving().is_none());
        assert_eq!(c.dirty(), !user_too, "written only when the user asked for it too");
        assert_eq!(c.on_disk(), format!("objects {}", LARGE + usize::from(user_too)));
    }
}

#[test]
fn a_close_that_waits_stops_also_when_something_else_took_the_failure_in() {
    let mut c = Case::new("fail-taken", LARGE, &["HOLD", "FAIL"]);
    c.save();
    c.app.request_close(None);
    c.go();
    // Save As waits for the file before it checks the name; this one is taken.
    let taken = c.path.with_extension("").to_string_lossy().into_owned();
    c.app.ui.save_format = cadcraft_ui_egui::SaveFormat::Dxf;
    c.app.services.pick_save = Some(Box::new(move |_| Some(taken.clone())));
    c.app.run("ui.saveas.pick", Value::Null).unwrap_err();
    assert!(c.app.session.saving().is_none());
    c.frame();
    assert!(c.app.close_prompt().is_none() && c.app.session.docs.len() == 1);
    assert!(c.status().contains("the disk is full"), "{}", c.status());
    // It stops that close only.
    c.app.request_close(None);
    assert!(c.app.close_prompt().is_some());
}

/// REFCLOSE Save can write the file of a reference, so it waits; Discard writes none.
#[test]
fn an_edited_reference_is_saved_after_the_save_under_way() {
    for typed in [false, true] {
        for option in ["Discard", "Save"] {
            let mut c = Case::new("refclose", LARGE, &["HOLD"]);
            // Another drawing, with a reference being edited.
            c.app.session.open_drawing(Drawing::new_metric(), "Other.dxf", None);
            let s = &mut c.app.session;
            let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
            let h = line["handles"][0].as_str().or(line["handle"].as_str()).unwrap().to_string();
            s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [h], "keep": "convert" })).unwrap();
            let reference = s.docs[1].doc.model.iter().last().unwrap().handle.hex();
            s.execute("refedit", &json!({ "handle": reference })).unwrap();
            s.active = 0;
            c.save();
            assert!(c.app.session.saving().is_some());
            c.app.session.active = 1;
            if option == "Save" {
                c.go();
            }
            if typed {
                assert_eq!((c.app.cmdline("refclose"), c.app.cmdline(option)), (None, None));
            } else {
                c.app.session.execute("refclose", &json!({ "option": option.to_lowercase() })).unwrap();
            }
            assert!(c.app.session.docs[1].doc.refedit.is_none());
            assert_eq!(c.app.session.saving().is_some(), option == "Discard", "{option}, typed: {typed}");
        }
    }
}

/// Saving a drawing without changes writes it all the same: its file may be gone.
#[test]
fn a_drawing_without_changes_is_saved_too_once_the_save_under_way_is_over() {
    let mut c = Case::new("clean", LARGE, &["HOLD"]);
    let other = c.path.with_file_name("Other.dxf");
    std::fs::write(&other, ORIGINAL).unwrap();
    c.app.session.open_drawing(Drawing::new_metric(), "Other.dxf", Some(other.to_string_lossy().into_owned()));
    c.app.session.active = 0;
    c.save();
    assert!(c.app.session.saving().is_some());
    std::fs::remove_file(&other).unwrap();
    c.app.session.active = 1;
    assert!(!c.app.session.docs[1].is_dirty());
    c.save();
    c.go();
    c.until("the other is there", |_| other.exists());
    // An edit undone meanwhile leaves nothing to write once more.
    c.until("over", |a| a.session.saving().is_none());
    std::fs::remove_file(format!("{}.go", c.path.display())).unwrap();
    c.app.session.active = 0;
    c.draw();
    c.save();
    c.draw();
    c.save();
    c.app.session.execute("undo", &json!({})).unwrap();
    c.go();
    c.until("over", |a| a.session.saving().is_none());
    c.frame();
    assert!(c.app.session.saving().is_none() && !c.dirty());
}

/// The references of a drawing are read after the file being written, which one of them may be.
#[test]
fn a_drawing_opened_meanwhile_reads_its_references_once_the_file_is_there() {
    let mut c = Case::new("references", LARGE, &["HOLD"]);
    c.save();
    for (contents, waits) in [("empty", false), ("refers to the plan", true)] {
        let host = c.path.with_file_name("Host.dxf");
        std::fs::write(&host, contents).unwrap();
        let read = cadcraft_engine::cmd::file::read_file(&host).unwrap();
        if waits {
            c.go();
        }
        c.app.session.finish_open(read).unwrap();
        assert_eq!(c.app.session.saving().is_none(), waits, "{contents}");
    }
    assert_eq!(c.on_disk(), format!("objects {LARGE}"));
}

/// A save that waited and then failed is in the status bar, not the one before it that went well.
#[test]
fn a_save_that_waited_and_failed_says_so_in_the_status_bar() {
    let mut c = Case::new("waited", LARGE, &["HOLD"]);
    c.save();
    let other = c.path.with_file_name("Other.dxf");
    std::fs::write(&other, ORIGINAL).unwrap();
    c.app.session.open_drawing(Drawing::new_metric(), "Other.dxf", Some(other.to_string_lossy().into_owned()));
    c.app.session.execute("layer.new", &json!({ "name": "FAIL" })).unwrap();
    c.save();
    c.go();
    c.until("saved", |a| a.session.saving().is_none());
    c.frame();
    assert!(c.status().contains("the disk is full"), "{}", c.status());
    assert!(!c.dirty() && c.app.session.docs[1].is_dirty());
}

/// QSAVE of a drawing without a file asks for one, and is the command Enter repeats all the same.
#[test]
fn a_first_save_is_in_the_history_and_enter_repeats_it() {
    let mut c = Case::new("first", 10, &[]);
    let file = c.path.with_file_name("First.dxf");
    let picked = file.to_string_lossy().into_owned();
    c.app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
    c.app.session.open_drawing(Drawing::new_metric(), "Drawing1", None);
    c.draw();
    c.save();
    assert!(file.exists());
    assert_eq!(c.app.session.log.iter().filter(|l| *l == "Command: QSAVE").count(), 1);
    assert_eq!(c.app.session.repeat_command(), Some("qsave"));
    c.draw();
    c.app.cmdline("");
    c.until("saved again", |a| !a.session.docs[1].is_dirty());
}
