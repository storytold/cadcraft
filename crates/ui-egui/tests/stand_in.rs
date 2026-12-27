//! The blank drawing that stands in while a launch file is read (#2148), with frames drawn
//! meanwhile as a start draws them, and with startup LISP files. A test binary of its own: its
//! reader, set for the whole process, waits until the test lets it finish.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use egui_kittest::Harness;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static RELEASE: AtomicBool = AtomicBool::new(false);

#[test]
fn the_stand_in_is_still_unused_after_the_frames_drawn_while_the_file_is_read() {
    set_io(IoHooks {
        read: |_, _| {
            let started = Instant::now();
            while !RELEASE.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(Drawing::new_metric())
        },
        write: |_, _| Err("no writer in this test".into()),
        plot: None,
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-stand-in-frames-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("plan.dxf");
    std::fs::write(&file, b"0\nEOF\n").unwrap();
    // `acaddoc.lsp` calls what `acad.lsp` defines: both must load into the drawing that stays.
    std::fs::write(dir.join("acad.lsp"), r#"(defun probe () (command "_LINE" "0,0" "1,1" ""))"#).unwrap();
    std::fs::write(dir.join("acaddoc.lsp"), "(probe)").unwrap();
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.session.set_lisp_support_dir(Some(dir.clone()));
    app.open_path(&file);
    app.session.new_drawing(true);
    app.mark_stand_in();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    assert!(h.state().opening.busy(), "the read is held");
    RELEASE.store(true, Ordering::SeqCst);
    let started = Instant::now();
    while h.state().opening.busy() && started.elapsed() < Duration::from_secs(30) {
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.run_steps(3);
    let paths: Vec<_> = h.state().session.docs.iter().map(|d| d.path.clone()).collect();
    assert_eq!(paths, [Some(file.to_string_lossy().into_owned())]);
    assert_eq!(h.state().session.state().unwrap().doc.entity_count(), 1, "the startup files ran here");
    let _ = std::fs::remove_dir_all(&dir);
}
