//! A user's save of a large drawing is written while the window goes on (#1078). In a test binary
//! of its own because the engine's I/O hooks are set once per process.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{BEHIND_FROM, IoHooks, set_io};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Point, Space};
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

use cadcraft_ui_egui::closing::Choice;
use cadcraft_ui_egui::{CadApp, Services, menus};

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

struct Case {
    app: CadApp,
    ctx: egui::Context,
    path: PathBuf,
}

impl Case {
    /// A drawing of `n` points with unsaved changes, opened from a file; `layers` tell [`write`]
    /// what to do.
    fn new(tag: &str, n: usize, layers: &[&str]) -> Self {
        set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write, plot: None });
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
