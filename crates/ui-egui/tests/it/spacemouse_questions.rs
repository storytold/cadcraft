//! A button of a 3D mouse bound to a command does nothing while the app asks a question, because
//! a command behind one could change what the answer saves or discards (#4517). Calibrate changes
//! no drawing, so it stays available.

use cadcraft_engine::autosave::Recoverable;
use cadcraft_engine::doc::{Common, EntityKind, RawTag, Space, Unknown};
use cadcraft_ui_egui::spacemouse::Status;
use cadcraft_ui_egui::spacemouse::bindings::{Binding, CALIBRATE, run_binding};
use cadcraft_ui_egui::{CadApp, Services, save_changed, save_loss};
use serde_json::json;

use crate::save_changed_on_disk::{Folder, THEIRS, opened};

fn circle() -> Binding {
    Binding::with_params("circle", json!({"center": [0, 0], "radius": 2}))
}

fn objects(app: &CadApp) -> usize {
    app.session.doc().expect("a drawing").model.len()
}

/// Press buttons bound to a command that draws, one that opens a drawing and one that prompts.
fn presses_do_nothing(app: &mut CadApp) {
    let before = (app.session.docs.len(), objects(app));
    for binding in [circle(), Binding::new("new"), Binding::new("line")] {
        run_binding(app, &binding).expect("ignored");
        assert_eq!((app.session.docs.len(), objects(app)), before, "{} ran behind the question", binding.command);
        assert!(!app.session.prompting(), "{} started a prompt behind the question", binding.command);
    }
    app.spacemouse.status = Status::Connected;
    run_binding(app, &Binding::new(CALIBRATE)).expect("calibrate");
    assert!(std::mem::take(&mut app.spacemouse.calibrate_requested), "Calibrate stays available");
}

/// The buttons work again once the question is answered.
fn presses_work_again(app: &mut CadApp) {
    let before = objects(app);
    run_binding(app, &circle()).expect("runs");
    assert_eq!(objects(app), before + 1);
}

#[test]
fn bound_buttons_do_nothing_behind_the_lossy_save_warning() {
    let dir = Folder::new("button-lossy");
    let (mut app, _) = opened(&dir, "plan.dwg", Services::default());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().expect("a drawing").add(&Space::Model, Common::default(), mline).expect("adds");

    run_binding(&mut app, &Binding::new("qsave")).expect("asks");
    assert!(app.save_loss.is_some());
    presses_do_nothing(&mut app);

    app.answer_save_loss(save_loss::Choice::Cancel);
    presses_work_again(&mut app);
}

#[test]
fn bound_buttons_do_nothing_behind_the_changed_file_question() {
    let dir = Folder::new("button-changed");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).expect("another program saves");

    run_binding(&mut app, &Binding::new("qsave")).expect("asks");
    assert!(app.save_changed.is_some());
    presses_do_nothing(&mut app);

    app.answer_save_changed(save_changed::Choice::Cancel);
    presses_work_again(&mut app);
}

#[test]
fn bound_buttons_do_nothing_behind_drawing_recovery() {
    let dir = Folder::new("button-recovery");
    let (mut app, _) = opened(&dir, "plan.dxf", Services::default());
    app.recovery.items = vec![Recoverable { path: dir.path_str("plan.sv$"), drawing: "Plan.dxf".into(), modified: 0, bytes: 0 }];
    presses_do_nothing(&mut app);

    app.recovery.items.clear();
    presses_work_again(&mut app);
}
