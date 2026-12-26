//! The Start page's version line stays in its own column when a downstream build adds a long
//! `+label` to the version. (Its own test binary: the build version is process-wide.)

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Rect, Shape, vec2};
use egui_kittest::Harness;

/// Painted texts and where they are.
fn texts(shape: &Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

#[test]
fn a_long_build_label_does_not_reach_the_recent_files() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(Vec::new()), plot: None });
    // The widest letters the label allows, at its longest.
    cadcraft_ui_egui::dialogs::set_build_version(&format!("0.21.0+{}", "M".repeat(40)));
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.ui.recent_files = vec!["/tmp/section.dwg".to_string()];
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1200.0, 760.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    let mut found = Vec::new();
    for s in &h.output().shapes {
        texts(&s.shape, &mut found);
    }
    let version = found.iter().find(|(t, _)| t.starts_with("Version ")).expect("the version line is drawn");
    let file = found.iter().find(|(t, _)| t == "section.dwg").expect("the recent file is drawn");
    assert!(version.1.right() < file.1.left(), "the version line {:?} reaches the file name {:?}", version.1, file.1);
}
