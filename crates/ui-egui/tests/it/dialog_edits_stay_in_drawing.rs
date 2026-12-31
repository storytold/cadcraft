//! What is being typed or chosen in a window that stays open belongs to the drawing it was started in: with another
//! drawing in front, it must not be written to that one's object of the same name.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Key, vec2};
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
    // The Properties palette has a Description row of its own.
    app.run("ui.dock", json!({ "operation": "close", "panel": "properties" })).unwrap();
    app.ui.dialog = Some(dialog.into());
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

/// The other drawing comes to the front while a field keeps the keyboard, as a script or a drawing opened from the
/// desktop does it.
fn other_drawing(h: &mut Harness<'_, CadApp>) {
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(3);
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

/// The Block Editor works in the same drawing, on the block's own objects and tables.
#[test]
fn text_typed_in_the_block_editor_stays_there() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let mut h = harness("stylesmanager", &[]);
    h.state_mut().run("bedit", json!({ "name": "B", "create": true })).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Description").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Description").type_text("7");
    h.run_steps(2);
    h.state_mut().run("bclose", json!({ "save": false })).unwrap();
    let before = h.state().session.state().unwrap().revision;
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.state().unwrap().revision, before, "the drawing was changed");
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

/// The Plot Style Manager's New and Rename windows act on the drawing in front.
#[test]
fn a_new_or_renamed_plot_style_table_stays_out_of_the_other_drawing() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let table = [
        ("stylesmanager", json!({ "action": "new", "name": "T.ctb", "kind": "colorDependent", "where": "drawing" })),
        ("pagesetup", json!({ "layout": "Model", "plotStyleTable": "T.ctb" })),
    ];
    let tables = |h: &Harness<'_, CadApp>, i: usize| -> Vec<String> {
        h.state().session.docs[i].doc.plot_style_tables.iter().map(|t| t.name.clone()).collect()
    };
    for (button, field) in [("New...", "Name"), ("Rename...", "New name")] {
        for switch in [false, true] {
            let mut h = harness("stylesmanager", &table);
            let before = [tables(&h, 0), tables(&h, 1)];
            h.get_by_label(button).click();
            h.run_steps(3);
            if button == "New..." {
                h.get_by_label("This drawing only").click();
                h.run_steps(2);
            }
            h.get_by_role_and_label(Role::TextInput, field).focus();
            h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
            h.run_steps(2);
            h.get_by_role_and_label(Role::TextInput, field).type_text("other");
            h.run_steps(2);
            if switch {
                other_drawing(&mut h);
            }
            h.key_press(Key::Enter);
            h.run_steps(3);
            assert_eq!(tables(&h, 0), before[0], "{button} changed the other drawing");
            assert_eq!(tables(&h, 1) != before[1], !switch, "{button} works in its own drawing");
        }
    }
}

/// The Plot Style Manager's Delete and Replace questions asked in the Block Editor go with it: BCLOSE brings back the
/// drawing behind it, which has the editor's drawing ID and the same table of that name.
#[test]
fn a_plot_style_question_asked_in_the_block_editor_ends_with_it() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let table = [
        ("stylesmanager", json!({ "action": "new", "name": "T.ctb", "kind": "colorDependent", "where": "drawing", "description": "file" })),
        ("pagesetup", json!({ "layout": "Model", "plotStyleTable": "T.ctb" })),
    ];
    let description = |h: &Harness<'_, CadApp>| -> Option<String> {
        h.state().session.doc().ok()?.plot_style_tables.iter().find(|t| t.name.eq_ignore_ascii_case("T.ctb")).map(|t| t.description.clone())
    };
    for (n, (opener, answer)) in [("Delete...", "Delete"), ("Import JSON into drawing...", "Replace")].into_iter().enumerate() {
        for close in [false, true] {
            let mut h = harness("stylesmanager", &table);
            // A file of the table as it was, for Import to offer to replace the drawing's table with.
            let saved = h.state_mut().run("stylesmanager", json!({ "action": "save", "name": "T.ctb", "where": "drawing" })).unwrap();
            let file = std::env::temp_dir().join(format!("cadcraft-bclose-question-{}-{n}-{close}.json", std::process::id()));
            std::fs::write(&file, saved["text"].as_str().unwrap()).unwrap();
            let path = file.to_string_lossy().into_owned();
            h.state_mut().services.pick_plot_style_open = Some(Box::new(move || Some(path.clone())));
            h.state_mut().run("stylesmanager", json!({ "action": "set", "name": "T.ctb", "description": "drawing" })).unwrap();
            h.state_mut().run("bedit", json!({ "name": "B", "create": true })).unwrap();
            h.run_steps(3);
            h.get_by_label(opener).click();
            h.run_steps(3);
            assert!(h.query_by_role_and_label(Role::Button, answer).is_some(), "{answer} asks first");
            if close {
                h.state_mut().run("bclose", json!({ "save": false })).unwrap();
                h.run_steps(3);
            }
            if let Some(button) = h.query_by_role_and_label(Role::Button, answer) {
                button.click();
            }
            h.run_steps(3);
            let _ = std::fs::remove_file(&file);
            let after = description(&h);
            if close {
                assert_eq!(after.as_deref(), Some("drawing"), "{answer} reached the drawing behind the Block Editor");
            } else {
                assert_ne!(after.as_deref(), Some("drawing"), "{answer} works in the Block Editor");
            }
        }
    }
}
