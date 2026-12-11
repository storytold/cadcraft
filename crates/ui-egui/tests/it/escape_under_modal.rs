//! An Escape while "Save changes?" is up goes to the prompt only: the dialog or editor under it stays open.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui_kittest::Harness;
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    // An unsaved change, so closing the drawing asks first.
    h.state_mut().run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    h.run_steps(2);
    h
}

/// Opens "Save changes?" over what is on screen and presses Escape once.
fn escape_under_save_prompt(h: &mut Harness<'_, CadApp>) {
    h.state_mut().request_close(None);
    h.run_steps(2);
    assert!(h.state().close_prompt().is_some(), "the save prompt is up");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().close_prompt().is_none(), "Escape answers the save prompt");
}

#[test]
fn escape_under_the_save_prompt_keeps_the_dialogs_beneath() {
    for dialog in ["wblock", "hatch"] {
        let mut h = harness();
        h.state_mut().ui.dialog = Some(dialog.into());
        h.run_steps(2);
        assert_eq!(h.state().ui.dialog.as_deref(), Some(dialog), "{dialog} opens");
        escape_under_save_prompt(&mut h);
        assert_eq!(h.state().ui.dialog.as_deref(), Some(dialog), "{dialog} stays open under the prompt's Escape");
    }
}

#[test]
fn escape_under_the_save_prompt_keeps_the_mtext_editor() {
    let mut h = harness();
    h.state_mut().start("mtext");
    h.run_steps(2);
    h.state_mut().cmdline("0,0");
    h.state_mut().cmdline("20,-5");
    h.run_steps(2);
    assert!(h.state().session.running.as_ref().is_some_and(|r| r.id == "mtext"), "MTEXT asks for its text");
    escape_under_save_prompt(&mut h);
    assert!(h.state().session.running.as_ref().is_some_and(|r| r.id == "mtext"), "MTEXT keeps running under the prompt's Escape");
}
