//! What is being typed or chosen in a window that stays open belongs to the drawing it was started in: with another
//! drawing in front, it must not be written to that one's object of the same name.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::{Value, json};

/// Two drawings that both ran `setup`, the second in front with the `dialog` window open.
fn harness(dialog: &str, setup: &[(&str, Value)]) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.run("new", json!({})).unwrap();
    for index in 0..2 {
        app.run("document.switch", json!({ "index": index })).unwrap();
        for (command, params) in setup {
            app.run(command, params.clone()).unwrap();
        }
    }
    app.ui.start_tab = false;
    app.ui.dialog = Some(dialog.into());
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// Ctrl+Tab (Control on macOS too): the other drawing comes to the front.
fn other_drawing(h: &mut Harness<'_, CadApp>) {
    let ctrl = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    h.key_press_modifiers(ctrl, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().session.active, 0);
}

#[test]
fn typed_text_stays_out_of_the_other_drawing() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let attribute = [
        ("attdef", json!({ "at": [0, 0], "height": 1, "tag": "ROOM", "prompt": "p" })),
        ("select", json!({ "window": [[-99, -99], [99, 99]], "crossing": true })),
        ("block", json!({ "name": "B", "base": [0, 0] })),
    ];
    let parameter = [("parameters", json!({ "name": "user1", "expr": "1" }))];
    let cases: [(&str, &str, &[(&str, Value)]); 3] =
        [("parameters", "user1", &parameter), ("battman", "Prompt", &attribute), ("stylesmanager", "Description", &[])];
    for (dialog, field, setup) in cases {
        for switch in [false, true] {
            let mut h = harness(dialog, setup);
            let before: Vec<u64> = h.state().session.docs.iter().map(|d| d.revision).collect();
            h.get_by_role_and_label(Role::TextInput, field).focus();
            h.run_steps(2);
            h.get_by_role_and_label(Role::TextInput, field).type_text("7");
            h.run_steps(2);
            if switch {
                other_drawing(&mut h);
            }
            h.key_press(Key::Enter);
            h.run_steps(3);
            let after: Vec<u64> = h.state().session.docs.iter().map(|d| d.revision).collect();
            assert_eq!(after[0], before[0], "{dialog}: the other drawing was changed");
            assert_eq!(after[1] != before[1], !switch, "{dialog}: Enter saves the text in its own drawing");
        }
    }
}

#[test]
fn drawing_units_start_again_from_the_drawing_in_front() {
    let mut h = harness("units", &[]);
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.state_mut().run("units", json!({ "lunits": 4 })).unwrap();
    h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
    h.run_steps(3);
    other_drawing(&mut h);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(h.state().session.docs[0].doc.header.i64("LUNITS", 2), 4, "OK gave this drawing the other one's units");
}
