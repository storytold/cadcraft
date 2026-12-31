//! AutoLISP in the app (#758): a dropped `.lsp` file loads (its `c:` functions become
//! commands), and a long routine runs a slice per frame so the window stays live.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};

#[test]
fn a_dropped_lisp_file_loads_and_defines_its_commands() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.open_bytes("Hello.LSP", b"(defun c:hello () (princ \"hi from lisp\") (princ))");
    assert!(app.session.log.iter().any(|l| l == "Hello.LSP successfully loaded."), "{:?}", app.session.log);
    // Still the same drawing: a LISP file isn't opened as one.
    assert_eq!(app.session.docs.len(), 1);
    app.session.cmdline("HELLO").unwrap();
    assert_eq!(app.session.log.last().map(String::as_str), Some("hi from lisp"));
}

#[test]
fn a_long_routine_runs_across_frames() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.open_bytes("loop.lsp", b"(setq i 0) (while (< i 2000000) (setq i (1+ i))) (princ \"done\")");
    assert!(app.session.lisp_busy(), "a slice per frame");
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut frames = 0;
    while app.session.lisp_running() && frames < 1000 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear(); // no renderer here
        frames += 1;
    }
    assert!(!app.session.lisp_running());
    assert!(frames > 1, "it took more than one frame");
    // The file is loaded when its last form has run: "done" first, then the success line.
    let log = &app.session.log;
    assert_eq!(log.last().map(String::as_str), Some("loop.lsp successfully loaded."), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.as_str() == "loop.lsp successfully loaded.").count(), 1, "{log:?}");
    assert!(log.iter().any(|l| l == "done"), "{log:?}");
}

/// A click on the canvas answers a routine's `getpoint`. No command runs while a routine waits,
/// and clicks used to go to object selection instead (found running the app by hand).
#[test]
fn a_canvas_click_answers_a_routine_waiting_for_a_point() {
    use cadcraft_engine::geom::Vec2;
    use egui::{Event, Modifiers, PointerButton, vec2};
    let mut app = CadApp::new(Session::new(), Services::default());
    app.canvas.zoom_pending = false;
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h.state_mut().session.cmdline("(setq p (getpoint \"\nPick: \"))").unwrap();
    h.run_steps(2);
    let target = Vec2::new(1.0, 2.0);
    let pos = h.state().canvas.xf.unwrap().to_screen(target);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let app = h.state();
    assert!(!app.session.lisp_running(), "the click answered the prompt");
    let p = app.session.lisp_var("P").as_point().expect("a point");
    assert!((p[0] - target.x).abs() < 0.05 && (p[1] - target.y).abs() < 0.05, "{p:?}");
    assert!(app.session.selection().is_empty(), "the click selected nothing");
}

/// On the Start page a dropped LISP file is refused where the user can see it, and LISP still
/// works in the next drawing (#4526).
#[test]
fn a_lisp_file_dropped_with_no_drawing_is_refused_and_says_why() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.open_bytes("a.lsp", b"(defun c:a () (princ))");
    let status = app.status.as_ref().map(|(message, _)| message.clone()).unwrap_or_default();
    assert!(status.contains("no drawing is open"), "{status:?}");
    // A page embedding the web app is not told that a file couldn't be opened.
    assert!(app.take_open_error().is_none());

    app.session.new_drawing(false);
    app.open_bytes("a.lsp", b"(defun c:a () (princ))");
    assert!(app.session.log.iter().any(|l| l == "a.lsp successfully loaded."), "{:?}", app.session.log);
}

/// A LISP file named at launch with a drawing still being read waits for that drawing: a routine
/// lives in the drawing that is active when it loads, and the one that opens is the one worked in.
#[test]
fn a_launch_lisp_file_waits_for_the_drawing_being_read() {
    use std::time::{Duration, Instant};

    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
    let dir = crate::temp_dir::TempDir::new("launch-lisp");
    let plan = dir.file("plan.dxf", b"0\nEOF\n");
    let tools = dir.file("tools.lsp", b"(defun c:hello () (princ \"hi from lisp\") (princ))");
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.open_path(std::path::Path::new(&plan));
    assert!(app.opening.busy());
    // The stand-in drawing a launch makes while the file is read.
    app.session.new_drawing(false);
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&tools)]);
    assert!(!app.session.log.iter().any(|l| l.contains("successfully loaded")), "waits for the read: {:?}", app.session.log);

    let t = Instant::now();
    while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
        app.finish_opening();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.finish_opening();
    assert_eq!(app.session.state().unwrap().title, "plan.dxf", "the drawing that opened is active");
    assert!(app.session.log.iter().any(|l| l.ends_with("tools.lsp successfully loaded.")), "{:?}", app.session.log);
    app.session.cmdline("HELLO").unwrap();
    assert_eq!(app.session.log.last().map(String::as_str), Some("hi from lisp"), "known in the drawing that opened");
}

/// Launch LISP files go one after another: while a routine waits, the rest stay queued (not
/// refused and dropped), and the drawing's startup files are loaded before the first of them.
#[test]
fn launch_lisp_files_keep_their_order_and_wait_for_a_running_routine() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-queue");
    dir.file("acad.lsp", b"(setq base 5)");
    let first = dir.file("first.lsp", b"(setq a (+ base 1)) (setq p (getpoint \"\nPick: \"))");
    let second = dir.file("second.lsp", b"(setq b (+ a 1))");
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.set_lisp_support_dir(Some(dir.to_path_buf()));
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&first), std::path::PathBuf::from(&second)]);
    assert_eq!(app.session.lisp_var("A").as_number(), Some(6.0), "acad.lsp ran before the launch file");
    assert!(app.session.lisp_running(), "the first file waits for a point");
    assert!(app.session.lisp_var("B").as_number().is_none(), "the second file is not tried while a routine runs");

    app.session.cancel();
    app.finish_opening();
    assert_eq!(app.session.lisp_var("B").as_number(), Some(7.0), "the second file loads once the routine ended");
}

/// Files queued behind a waiting routine stay with the drawing the first one was loaded in.
#[test]
fn queued_launch_lisp_files_stay_with_the_drawing_the_first_one_ran_in() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-target");
    let first = dir.file("first.lsp", b"(setq p (getpoint \"\nPick: \"))");
    let second = dir.file("second.lsp", b"(setq b 1)");
    for close_it in [false, true] {
        let mut app = CadApp::new(Session::new(), Services::default());
        let started = app.session.state().unwrap().uid;
        app.open_lisp_files_after_reads([std::path::PathBuf::from(&first), std::path::PathBuf::from(&second)]);
        app.session.cancel();
        app.session.new_drawing(false);
        assert_ne!(app.session.state().unwrap().uid, started);
        if close_it {
            app.session.execute("close", &serde_json::json!({ "index": 0 })).unwrap();
        }
        app.finish_opening();
        if close_it {
            assert!(app.session.lisp_var("B").as_number().is_none(), "not run in the survivor");
            assert!(app.session.log.iter().any(|l| l.contains("second.lsp: not loaded")), "{:?}", app.session.log);
        } else {
            assert_eq!(app.session.state().unwrap().uid, started, "back in the drawing of the first file");
            assert_eq!(app.session.lisp_var("B").as_number(), Some(1.0));
        }
    }
}

/// A file that makes another drawing as it loads does not take the files queued behind it along.
#[test]
fn queued_launch_lisp_files_go_back_to_their_drawing_after_a_file_changes_drawings() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-new");
    let first = dir.file("first.lsp", b"(command \"NEW\")");
    let second = dir.file("second.lsp", b"(setq b 1)");
    let mut app = CadApp::new(Session::new(), Services::default());
    let started = app.session.state().unwrap().uid;
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&first), std::path::PathBuf::from(&second)]);
    assert_eq!(app.session.docs.len(), 2, "the first file made a drawing: {:?}", app.session.log);
    assert_eq!(app.session.state().unwrap().uid, started, "the second file went back to the first drawing");
    assert_eq!(app.session.lisp_var("B").as_number(), Some(1.0));
}

/// Nor do startup files that only run when the queue goes on, in a drawing that had none yet.
#[test]
fn queued_launch_lisp_files_go_back_to_their_drawing_after_startup_files_change_drawings() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-startup");
    let first = dir.file("first.lsp", b"(setq p (getpoint \"\nPick: \"))");
    let second = dir.file("second.lsp", b"(setq b 1)");
    let mut app = CadApp::new(Session::new(), Services::default());
    let started = app.session.state().unwrap().uid;
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&first), std::path::PathBuf::from(&second)]);
    dir.file("acaddoc.lsp", b"(command \"NEW\")");
    app.session.set_lisp_support_dir(Some(dir.to_path_buf()));
    app.session.cancel();
    app.finish_opening();
    assert_eq!(app.session.docs.len(), 2, "the startup file made a drawing: {:?}", app.session.log);
    assert_eq!(app.session.state().unwrap().uid, started, "the second file went back to the first drawing");
    assert_eq!(app.session.lisp_var("B").as_number(), Some(1.0));
}

/// Going back to the drawing of the first file does not end a command started in another drawing:
/// the files wait until it ends.
#[test]
fn queued_launch_lisp_files_wait_for_a_command_running_in_another_drawing() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-busy");
    let first = dir.file("first.lsp", b"(setq p (getpoint \"\nPick: \"))");
    let second = dir.file("second.lsp", b"(setq b 1)");
    let mut app = CadApp::new(Session::new(), Services::default());
    let started = app.session.state().unwrap().uid;
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&first), std::path::PathBuf::from(&second)]);
    app.session.cancel();
    app.session.new_drawing(false);
    let other = app.session.state().unwrap().uid;
    app.session.cmdline("LINE").unwrap();
    assert!(app.session.running.is_some(), "LINE waits for a point");
    app.finish_opening();
    assert_eq!(app.session.state().unwrap().uid, other, "no switch while a command runs there");
    assert!(app.session.running.is_some(), "the command was not ended");
    assert!(app.session.lisp_var("B").as_number().is_none());

    app.session.cancel();
    app.finish_opening();
    assert_eq!(app.session.state().unwrap().uid, started, "back once the command ended");
    assert_eq!(app.session.lisp_var("B").as_number(), Some(1.0));
}

/// Startup files put off by a running command still come before the launch files, and both go into
/// the drawing the launch files were meant for.
#[test]
fn a_launch_lisp_file_waits_for_startup_files_put_off_by_a_command() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-put-off");
    dir.file("acaddoc.lsp", b"(setq base 5)");
    let tools = dir.file("tools.lsp", b"(setq a (if base (+ base 1) -1))");
    let mut app = CadApp::new(Session::new(), Services::default());
    let started = app.session.state().unwrap().uid;
    app.session.cmdline("LINE").unwrap();
    // Set only now: with the folder known, the files would have come before LINE.
    app.session.set_lisp_support_dir(Some(dir.to_path_buf()));
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&tools)]);
    app.finish_opening();
    assert!(!app.session.log.iter().any(|l| l.contains("successfully loaded")), "{:?}", app.session.log);
    assert!(app.session.running.is_some(), "LINE goes on");

    // NEW ends LINE and leaves another drawing active.
    app.session.new_drawing(false);
    app.finish_opening();
    assert_eq!(app.session.state().unwrap().uid, started);
    assert_eq!(app.session.lisp_var("A").as_number(), Some(6.0), "{:?}", app.session.log);
}

/// When the drawing a launch named does not open, its LISP files are not run in the stand-in.
#[test]
fn a_launch_lisp_file_is_not_loaded_when_its_drawing_does_not_open() {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
    let dir = crate::temp_dir::TempDir::new("launch-lisp-cancel");
    let plan = dir.file("plan.dxf", b"0\nEOF\n");
    let tools = dir.file("tools.lsp", b"(setq loaded 1)");
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.open_path(std::path::Path::new(&plan));
    app.session.new_drawing(false);
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&tools)]);
    assert!(app.cancel_opening());
    app.finish_opening();
    assert!(app.session.lisp_var("LOADED").as_number().is_none(), "not run in the stand-in");
    assert!(app.session.log.iter().any(|l| l.contains("tools.lsp: not loaded")), "{:?}", app.session.log);
    // Nothing is left queued to run in a drawing opened later.
    app.session.new_drawing(false);
    app.finish_opening();
    assert!(app.session.lisp_var("LOADED").as_number().is_none());
}

/// A start with `plan.dxf` and `tools.lsp` while `acad.lsp` holds `startup`: the blank stand-in
/// is up, and the read is still to be picked up.
fn launch_with_a_drawing(dir: &crate::temp_dir::TempDir, startup: &[u8]) -> CadApp {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
    dir.file("acad.lsp", startup);
    let plan = dir.file("plan.dxf", b"0\nEOF\n");
    let tools = dir.file("tools.lsp", b"(setq loaded 1)");
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.session.set_lisp_support_dir(Some(dir.to_path_buf()));
    app.open_path(std::path::Path::new(&plan));
    app.session.new_drawing(true);
    app.mark_stand_in();
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&tools)]);
    app
}

fn wait_for_the_read(app: &mut CadApp) {
    let t = std::time::Instant::now();
    while app.opening.busy() && t.elapsed() < std::time::Duration::from_secs(10) {
        app.finish_opening();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.finish_opening();
}

/// A startup file that makes another drawing does not take the launch files with it.
#[test]
fn a_launch_lisp_file_stays_with_its_drawing_when_a_startup_file_makes_another() {
    let dir = crate::temp_dir::TempDir::new("launch-lisp-acad-new");
    let mut app = launch_with_a_drawing(&dir, b"(command \"NEW\")");
    app.session.lisp_tick();
    wait_for_the_read(&mut app);
    assert_eq!(app.session.state().unwrap().title, "plan.dxf", "{:?}", app.session.log);
    assert_eq!(app.session.lisp_var("LOADED").as_number(), Some(1.0), "{:?}", app.session.log);
}

/// A file named at launch is the person's: a frame that carries the agent folders, as one does
/// while input an agent queued is still waiting, does not hold it to them.
#[test]
fn a_launch_lisp_file_loaded_by_a_later_frame_is_the_persons() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};
    use std::time::{Duration, Instant};

    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
    let granted = crate::temp_dir::TempDir::new("launch-lisp-granted");
    let plan = granted.file("plan.dxf", b"0\nEOF\n");
    let own = crate::temp_dir::TempDir::new("launch-lisp-own");
    let data = own.file("data.txt", b"mine").replace('\\', "/");
    let tools = own.file("tools.lsp", format!("(setq got (if (open \"{data}\" \"r\") 1 0))"));
    let roots = AutomationRoots::new(Some(&granted), Some(&granted)).unwrap().unwrap();
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.open_path(std::path::Path::new(&plan));
    app.session.new_drawing(false);
    app.open_lisp_files_after_reads([std::path::PathBuf::from(&tools)]);

    let t = Instant::now();
    while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
        confine(Some(&roots), || app.finish_opening());
        std::thread::sleep(Duration::from_millis(5));
    }
    confine(Some(&roots), || app.finish_opening());
    assert_eq!(app.session.lisp_var("GOT").as_number(), Some(1.0), "{:?}", app.session.log);
}
