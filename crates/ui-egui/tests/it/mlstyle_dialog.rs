//! The Multiline Style Manager (#5092): New, Modify, Set Current, Rename and Delete change the
//! drawing's multiline styles as `mlstyle` does.

use cadcraft_color::Color;
use cadcraft_doc::MLineStyle;
use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs};
use egui::{Key, Modifiers, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

fn manager(setup: impl FnOnce(&mut CadApp)) -> Harness<'static, CadApp> {
    harness(setup, false)
}

/// The manager open on a new drawing after `setup`, drawn with the GPU renderer when `render`.
fn harness(setup: impl FnOnce(&mut CadApp), render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    setup(&mut app);
    assert!(app.cmdline("MLSTYLE").is_none());
    let builder = Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en")
        })
        .with_size(vec2(1000.0, 640.0));
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        move |ui, app: &mut CadApp| {
            if render {
                cadcraft_ui_egui::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            }
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h
}

fn click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(Role::Button)).click();
    h.run_steps(3);
}

fn check(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(Role::CheckBox)).click();
    h.run_steps(3);
}

/// Replaces the text of the field `label`, and stays in it.
fn type_into(h: &mut Harness<'static, CadApp>, label: &str, text: &str) {
    h.get(by().label(label).role(Role::TextInput)).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.key_press(Key::Backspace);
    h.get(by().label(label).role(Role::TextInput)).type_text(text);
    h.run_steps(2);
}

fn style(h: &Harness<'static, CadApp>, name: &str) -> Option<MLineStyle> {
    h.state().session.doc().unwrap().mline_style(name).cloned()
}

fn wall(app: &mut CadApp) {
    let elements = json!([{ "offset": 120, "color": "red" }, { "offset": -120 }]);
    app.run("mlstyle", json!({ "name": "Wall", "elements": elements, "endCaps": { "angle": 170 }, "current": false })).unwrap();
}

#[test]
fn new_copies_the_chosen_style_and_ok_makes_it_in_one_step() {
    let mut h = manager(wall);
    click(&mut h, "Wall");
    click(&mut h, "New...");
    type_into(&mut h, "Name", "Wall 200");
    type_into(&mut h, "Offset, element 1", "100");
    type_into(&mut h, "Offset, element 2", "-100");
    click(&mut h, "Add");
    check(&mut h, "Fill");
    check(&mut h, "Line, Start");
    check(&mut h, "Outer arc, End");
    assert!(style(&h, "Wall 200").is_none(), "made on OK");
    click(&mut h, "OK");
    let new = style(&h, "Wall 200").unwrap();
    assert_eq!(new.elements.iter().map(|e| e.offset).collect::<Vec<_>>(), [100.0, 0.0, -100.0]);
    assert_eq!(new.elements[0].color, Color::Index(1), "copied");
    assert_eq!(new.fill, Some(Color::ByLayer));
    assert!(new.start_caps.line && !new.end_caps.line);
    assert!(new.end_caps.outer_arc && !new.start_caps.outer_arc);
    assert!((new.end_caps.angle.to_degrees() - 170.0).abs() < 1e-6);
    assert_eq!(style(&h, "Wall").unwrap().elements.len(), 2, "the style it started from stays");
    // It is the chosen one, so Set Current takes it.
    click(&mut h, "Set Current");
    assert_eq!(h.state().session.doc().unwrap().current_mline_style().name, "Wall 200");
    for _ in 0..2 {
        h.state_mut().run("u", json!({})).unwrap();
    }
    assert!(style(&h, "Wall 200").is_none(), "one step each");
    assert!(style(&h, "Wall").is_some());
}

#[test]
fn a_refused_value_keeps_the_page_and_cancel_changes_nothing() {
    let mut h = manager(wall);
    let before = style(&h, "Wall");
    click(&mut h, "Wall");
    click(&mut h, "Modify...");
    check(&mut h, "Display joints");
    // Leaving the field and OK are one click. An emptied field is refused too.
    for typed in ["5", ""] {
        type_into(&mut h, "Angle, Start", typed);
        click(&mut h, "OK");
        h.get_by_label("Angle: enter 10 to 170 degrees");
        assert_eq!(style(&h, "Wall"), before);
    }
    click(&mut h, "Cancel");
    assert_eq!(style(&h, "Wall"), before);
    h.get_by_label("Modify...");
}

/// The drawing can change behind an open page (Undo, the automation interface).
#[test]
fn a_style_changed_behind_the_page() {
    let mut h = manager(wall);
    click(&mut h, "Wall");
    click(&mut h, "New...");
    type_into(&mut h, "Name", "Copy");
    let shown = style(&h, "Wall").unwrap();
    h.state_mut().run("mlstyle", json!({ "name": "Wall", "elements": [{ "offset": 5 }], "current": false })).unwrap();
    click(&mut h, "OK");
    assert_eq!(style(&h, "Copy").unwrap().elements, shown.elements, "the style in the preview");
    click(&mut h, "Modify...");
    type_into(&mut h, "Description", "outer walls");
    h.state_mut().run("mlstyle", json!({ "name": "Copy", "rename": "Brick" })).unwrap();
    click(&mut h, "OK");
    assert!(style(&h, "Copy").is_none(), "not made again");
    h.get(by().label_contains("changed or removed"));
    assert!(style(&h, "Brick").unwrap().description.is_empty());
}

#[test]
fn a_style_in_use_changes_only_its_description() {
    let mut h = manager(|app| {
        wall(app);
        app.run("mline", json!({ "points": [[0, 0], [1000, 0]], "style": "Wall" })).unwrap();
    });
    click(&mut h, "Wall");
    click(&mut h, "Delete");
    h.get(by().label_contains("in use"));
    assert!(style(&h, "Wall").is_some());
    click(&mut h, "Modify...");
    assert!(h.get(by().label("Display joints").role(Role::CheckBox)).accesskit_node().is_disabled());
    type_into(&mut h, "Description", "outer walls");
    click(&mut h, "OK");
    assert_eq!(style(&h, "Wall").unwrap().description, "outer walls");
}

/// A file can come without STANDARD, which the list shows all the same, and with a style whose
/// name could not be typed.
#[test]
fn names_of_a_file() {
    let mut h = manager(|app| {
        app.session.doc_mut().unwrap().mline_styles = vec![MLineStyle { name: "a|b".into(), ..MLineStyle::default() }];
    });
    click(&mut h, "a|b");
    click(&mut h, "New...");
    let ok = |h: &Harness<'static, CadApp>| !h.get(by().label("OK").role(Role::Button)).accesskit_node().is_disabled();
    assert!(ok(&h), "the name offered can be used");
    type_into(&mut h, "Name", "standard");
    assert!(!ok(&h));
    h.get_by_label("A multiline style with this name already exists.");
    click(&mut h, "Cancel");
    click(&mut h, "Rename");
    type_into(&mut h, "Name", "Standard");
    assert!(!ok(&h));
    // Deleting the style ends its rename.
    click(&mut h, "Delete");
    assert!(style(&h, "a|b").is_none());
    assert!(h.query(by().label("OK").role(Role::Button)).is_none());
}

#[test]
fn rename_and_delete() {
    let mut h = manager(wall);
    click(&mut h, "Wall");
    click(&mut h, "Rename");
    type_into(&mut h, "Name", "Brick");
    click(&mut h, "OK");
    assert!(style(&h, "Wall").is_none() && style(&h, "Brick").is_some());
    click(&mut h, "Delete");
    assert!(style(&h, "Brick").is_none());
    assert!(h.get(by().label("Delete").role(Role::Button)).accesskit_node().is_disabled(), "STANDARD stays");
}

#[test]
fn the_editor_is_cancelled_when_another_drawing_becomes_active() {
    let mut h = manager(|app| {
        wall(app);
        app.run("new", json!({})).unwrap();
        app.session.active = app.session.docs.len() - 2;
    });
    click(&mut h, "Wall");
    click(&mut h, "Modify...");
    let other = h.state().session.docs.len() - 1;
    h.state_mut().session.active = other;
    h.run_steps(4);
    assert!(h.query_by_label("OK").is_none(), "no OK left to write it into the other drawing");
}

/// With `CADCRAFT_MLSTYLE_SHOTS=<directory>`, pictures of the manager's pages to look at.
#[test]
fn pictures_of_the_pages() {
    let Some(directory) = std::env::var_os("CADCRAFT_MLSTYLE_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let setup = |app: &mut CadApp| {
        wall(app);
        let elements =
            json!([{ "offset": 120, "color": "red" }, { "offset": 40, "color": "cyan" }, { "offset": -40 }, { "offset": -120, "color": 30 }]);
        let caps = json!({ "outerArc": true, "innerArcs": true });
        app.run(
            "mlstyle",
            json!({ "name": "Cavity wall", "description": "Two leaves", "elements": elements, "fill": 252, "joints": true, "startCaps": caps }),
        )
        .unwrap();
    };
    for (name, clicks) in [("list.png", &[][..]), ("edit.png", &["Modify..."]), ("new.png", &["New..."]), ("rename.png", &["Rename"])] {
        let mut h = harness(setup, true);
        for c in clicks {
            click(&mut h, c);
        }
        h.run_steps(2);
        h.render().unwrap().save(directory.join(name)).unwrap();
    }
}
