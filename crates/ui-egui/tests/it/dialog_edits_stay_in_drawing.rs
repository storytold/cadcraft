//! What is being typed or chosen in a window that stays open belongs to the drawing it was started in: with another
//! drawing in front, it must not be written to that one's object of the same name.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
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

/// A True Color choice left unapplied in one drawing's plot style stays with it: in the other drawing, the style of
/// the same name in a table of the same name starts from its own colour (#5474).
#[test]
fn an_unapplied_true_color_stays_out_of_the_other_drawing() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let table = [
        ("stylesmanager", json!({ "action": "new", "name": "T.ctb", "kind": "colorDependent", "where": "drawing" })),
        ("pagesetup", json!({ "layout": "Model", "plotStyleTable": "T.ctb" })),
    ];
    let color = |h: &Harness<'_, CadApp>, i: usize| {
        let table = h.state().session.docs[i].doc.plot_style_tables.iter().find(|t| t.name == "T.ctb").cloned();
        table.and_then(|t| t.styles.iter().find(|s| s.name == "Color_1").and_then(|s| s.color))
    };
    let open_true_color = |h: &mut Harness<'_, CadApp>| {
        h.get_by_label("Object Color Color_1").click();
        h.run_steps(2);
        h.get_by_label("True Color").click();
        h.run_steps(2);
    };
    let mut h = harness("stylesmanager", &table);
    open_true_color(&mut h);
    let typed = 12u8;
    fn hex_field<'a>(h: &'a Harness<'_, CadApp>) -> egui_kittest::Node<'a> {
        h.get_all_by_role(Role::TextInput)
            .find(|n| !n.accesskit_node().is_hidden() && n.accesskit_node().label().as_deref() == Some("Hex color"))
            .expect("the hex color field")
    }
    hex_field(&h).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(format!("{typed:02X}0000")));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(hex_field(&h).accesskit_node().value().as_deref(), Some("0C0000"), "drawing 1 holds the unapplied true color draft");
    h.key_press(Key::Escape);
    h.run_steps(2);
    if h.query_by_label("Apply true color").is_some() {
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
    other_drawing(&mut h);
    open_true_color(&mut h);
    assert_ne!(hex_field(&h).accesskit_node().value().as_deref(), Some("0C0000"), "other drawing does not inherit drawing 1's true color draft");
    h.get_by_label("Apply true color").click();
    h.run_steps(3);
    let applied = color(&h, 0).expect("Apply gave the style a colour");
    assert_ne!(applied.0, typed, "Apply used the red typed in the other drawing");
    assert_eq!(color(&h, 1), None, "the drawing the red was typed in kept its style");
}

/// The first edit of a built-in table keeps a copy of it in the drawing. A value being typed then goes on into that
/// copy, for every selected style.
#[test]
fn a_value_typed_into_a_built_in_table_is_not_cut_off_by_its_first_edit() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let mut h = harness("stylesmanager", &[("pagesetup", json!({ "layout": "Model", "plotStyleTable": "default.ctb" }))]);
    for style in ["Select Color_1", "Select Color_2"] {
        h.get_by_label(style).click();
        h.run_steps(2);
    }
    h.get_by_label("Screening Color_1").focus();
    h.run_steps(2);
    // First edit keeps a copy of the built-in table in the drawing; a follow-up edit in the same
    // focused field must keep both focus and the multi-row selection across that copy.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("5".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for digit in ["5", "0"] {
        h.event(egui::Event::Text(digit.into()));
        h.run_steps(2);
    }
    h.key_press(Key::Enter);
    h.run_steps(3);
    let tables = &h.state().session.docs[1].doc.plot_style_tables;
    let table = tables.iter().find(|t| t.name == "default.ctb").expect("the edit kept a copy in the drawing");
    for style in ["Color_1", "Color_2"] {
        assert_eq!(table.styles.iter().find(|s| s.name == style).map(|s| s.screening), Some(50), "{style}");
    }
}

/// Dragging a value leaves the Description field focused: what was typed there for a built-in table goes on into the
/// copy the drag keeps in the drawing.
#[test]
fn a_typed_description_is_not_dropped_when_a_drag_first_edits_a_built_in_table() {
    cadcraft_engine::cmd::plotstyle_folder::set_plot_style_store(cadcraft_engine::cmd::plotstyle_folder::PlotStyleStore::memory());
    let mut h = harness("stylesmanager", &[("pagesetup", json!({ "layout": "Model", "plotStyleTable": "default.ctb" }))]);
    h.get_by_role_and_label(Role::TextInput, "Description").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Description").type_text("typed");
    h.run_steps(2);
    let from = h.get_by_label("Screening Color_1").rect().center();
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from - vec2(50.0, 0.0));
    h.run_steps(2);
    h.drop_at(from - vec2(50.0, 0.0));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let tables = &h.state().session.docs[1].doc.plot_style_tables;
    let table = tables.iter().find(|t| t.name == "default.ctb").expect("the drag kept a copy in the drawing");
    assert!(table.description.contains("typed"), "{}", table.description);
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
