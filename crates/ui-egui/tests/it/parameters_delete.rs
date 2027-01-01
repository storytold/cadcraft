//! The Parameters Manager deletes one dimensional constraint from its row (#2579), and says why
//! when an expression still uses its name.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::{Live, Role};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use serde_json::json;

/// Two circles with a radius constraint each (`rad1`, `rad2`), a horizontal line, and `user1`
/// which uses `rad1`; the Parameters Manager open.
fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("circle", json!({ "center": [0, 0], "radius": 5 })).unwrap();
    app.run("circle", json!({ "center": [30, 0], "radius": 3 })).unwrap();
    app.run("line", json!({ "points": [[0, 20], [10, 20]] })).unwrap();
    let handles: Vec<(bool, String)> =
        app.session.doc().unwrap().model.iter().map(|e| (matches!(e.kind, EntityKind::Circle(_)), e.handle.hex())).collect();
    for (circle, h) in &handles {
        if *circle {
            app.run("dcradius", json!({ "h1": h })).unwrap();
        } else {
            app.run("gchorizontal", json!({ "h1": h })).unwrap();
        }
    }
    app.run("parameters", json!({ "name": "user1", "expr": "rad1*2" })).unwrap();
    app.ui.dialog = Some("parameters".into());
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1280.0, 760.0))
        .with_step_dt(1.0 / 60.0)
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

fn click(h: &mut Harness<'_, CadApp>, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Click the Delete button of the parameter `name`'s row.
fn delete_row(h: &mut Harness<'_, CadApp>, name: &str) {
    let pos = h.get_by_role_and_label(Role::Button, &format!("Delete {name}")).rect().center();
    click(h, pos);
}

/// The names of the drawing's constraints, `-` for an unnamed (geometric) one.
fn constraints(h: &Harness<'_, CadApp>) -> Vec<String> {
    let d = h.state().session.doc().unwrap();
    d.constraints.iter().map(|c| if c.name.is_empty() { "-".into() } else { c.name.clone() }).collect()
}

/// Whether the dialog says that `rad1` is still used.
fn says_why(h: &Harness<'_, CadApp>) -> bool {
    h.query_by_label_contains("is used by `user1`").is_some()
}

#[test]
fn delete_on_a_dimensional_row_removes_only_that_constraint() {
    let mut h = harness();
    let before = constraints(&h);
    assert_eq!(before.len(), 3, "{before:?}");

    delete_row(&mut h, "rad2");
    let expected: Vec<String> = before.iter().filter(|n| *n != "rad2").cloned().collect();
    assert_eq!(constraints(&h), expected);
    assert!(!says_why(&h));

    // `user1` uses rad1: it stays, and the dialog says why, to screen readers too.
    delete_row(&mut h, "rad1");
    assert_eq!(constraints(&h), expected);
    assert!(says_why(&h), "the refusal is shown in the dialog");
    assert_eq!(h.get_by_label_contains("is used by `user1`").accesskit_node().live(), Live::Polite);

    // Once nothing uses it, it goes, and the message with it.
    delete_row(&mut h, "user1");
    assert!(!says_why(&h));
    delete_row(&mut h, "rad1");
    assert!(!constraints(&h).contains(&"rad1".to_string()));
    assert_eq!(constraints(&h).len(), 1, "the geometric constraint stays");
}

#[test]
fn a_refusal_keeps_the_focus_and_ends_with_the_window() {
    let mut h = harness();
    h.get_by_role_and_label(Role::Button, "Delete rad1").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Delete rad1").click();
    h.run_steps(3);
    assert!(says_why(&h));
    assert!(h.get_by_role_and_label(Role::Button, "Delete rad1").is_focused());

    // Closed by something other than the window's own button, and opened again.
    h.state_mut().ui.dialog = None;
    h.run_steps(3);
    h.state_mut().ui.dialog = Some("parameters".into());
    h.run_steps(3);
    assert!(!says_why(&h));
}

#[test]
fn a_long_refusal_leaves_the_table_where_it_is() {
    let mut h = harness();
    let row = |h: &Harness<'_, CadApp>| h.get_by_role_and_label(Role::Button, "Delete rad1").rect();
    let before = row(&h);

    // A name nobody has, long enough to wrap the reason.
    let unknown = "x".repeat(400);
    let field = h.get_by_role_and_label(Role::TextInput, "user1").rect().center();
    click(&mut h, field);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text(unknown.clone()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);

    // The whole reason is there for a screen reader, on one line.
    let shown = h.get_by_label_contains(&unknown);
    assert_eq!(shown.accesskit_node().live(), Live::Polite);
    assert_eq!(row(&h), before);
}

#[test]
fn delete_follows_a_rename_made_in_the_same_pass() {
    // A name that is taken, and one that is refused: the row goes either way.
    for typed in ["width", "1x"] {
        let mut h = harness();
        let name = h.get(By::new().role(Role::Button).label("user1").include_labels()).rect().center();
        h.event(Event::PointerMoved(name));
        h.run_steps(2);
        for pressed in [true, false, true, false] {
            h.event(Event::PointerButton { pos: name, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(2);
        h.event(Event::Text(typed.into()));
        h.run_steps(2);

        // The button is held down, then Enter and the release reach the dialog in one frame
        // (`event` would give each its own).
        let pos = h.get_by_role_and_label(Role::Button, "Delete user1").rect().center();
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        h.event(button(true));
        h.run_steps(1);
        let enter = Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        h.input_mut().events.extend([enter, button(false)]);
        h.run_steps(3);

        let d = h.state().session.doc().unwrap();
        let left: Vec<&str> = d.parametric.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(left.is_empty(), "{typed}: {left:?}");
        assert!(h.query_by_label_contains("no parameter").is_none(), "{typed}");
        // Only the refused name is reported.
        assert_eq!(h.query_by_label_contains("invalid parameter name").is_some(), typed == "1x", "{typed}");
    }
}

#[test]
fn an_edit_and_a_delete_refused_together_both_say_why() {
    let mut h = harness();
    let field = h.get_by_role_and_label(Role::TextInput, "rad1").rect().center();
    click(&mut h, field);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("nope".into()));
    h.run_steps(2);

    // No Enter: the click ends the edit, which is refused, and so is the delete.
    delete_row(&mut h, "rad1");
    assert!(h.query_by_label_contains("nope").is_some(), "the edit's reason");
    assert!(says_why(&h), "the delete's reason");
    // Both in the one line, in the order they happened.
    let why = h.get_by_label_contains("is used by `user1`").accesskit_node().value().unwrap_or_default();
    let (edit, delete) = (why.find("nope"), why.find("is used by `user1`"));
    assert!(edit.is_some() && edit < delete, "{why}");
    assert!(!why.contains(['\n', '\r']), "the reasons are on one line: {why:?}");
}

#[test]
fn delete_is_not_lost_to_an_expression_still_being_typed() {
    let mut h = harness();
    let field = h.get_by_role_and_label(Role::TextInput, "user1").rect().center();
    click(&mut h, field);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("5".into()));
    h.run_steps(2);

    // No Enter: the click ends the edit, which lets rad1 go.
    delete_row(&mut h, "rad1");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.parametric.parameters.iter().map(|p| p.expr.as_str()).collect::<Vec<_>>(), ["5"]);
    assert!(!constraints(&h).contains(&"rad1".to_string()), "{:?}", constraints(&h));
}
