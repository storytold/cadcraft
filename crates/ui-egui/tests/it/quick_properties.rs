//! Quick Properties keeps a field's unconfirmed text with the drawing it was typed in, and applies it
//! to the object it was typed for when a click picks another one (#4998).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

fn texts(app: &CadApp) -> Vec<(String, String)> {
    app.session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some((e.handle.hex(), t.value.clone())) } else { None })
        .collect()
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown).predicate(|node| !node.is_hidden()))
}

#[test]
fn text_typed_in_one_drawing_never_reaches_another() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("text", json!({ "at": [0, 0], "text": "First", "height": 1 })).unwrap();
    let handle = texts(&app)[0].0.clone();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    let first = app.session.active;
    // Quick Properties' Layer and Linetype boxes have no accessible name yet, which this test
    // does not cover.
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1200.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                cadcraft_ui_egui::quick::quick_properties(app, ui.ctx());
            },
            app,
        );
    h.run_steps(4);
    // Typed into the Contents field, not confirmed yet.
    field(&h, "First").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "First").type_text("Typed");
    h.run_steps(2);
    // Meanwhile a script or an agent opens another drawing and selects a text there with the
    // same handle (handles repeat across drawings).
    h.state_mut().run("new", json!({})).unwrap();
    h.state_mut().run("text", json!({ "at": [0, 0], "text": "Second", "height": 1 })).unwrap();
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    // Enter, as the field had focus: the second drawing keeps its text.
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle.clone(), "Second".to_string())]);
    h.state_mut().run("document.switch", json!({ "index": first })).unwrap();
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle, "First".to_string())]);
}

/// The whole window without its palettes, Quick Properties on: a circle of radius 2 and a line, the
/// circle selected.
fn circle_and_line() -> (Harness<'static, CadApp>, String, String) {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.show_palettes = false;
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("circle", json!({ "center": [0, 0], "radius": 2 })).unwrap();
    app.run("line", json!({ "points": [[-20, 12], [20, 12]] })).unwrap();
    let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    let [circle, line] = <[String; 2]>::try_from(handles).unwrap();
    app.run("zoom", json!({ "mode": "extents" })).unwrap();
    app.run("select", json!({ "handles": [circle] })).unwrap();
    (window(app), circle, line)
}

fn window(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1500.0, 1100.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(8);
    h
}

/// Types `text` over the Radius, without Enter.
fn type_radius(h: &mut Harness<'static, CadApp>, text: &str) {
    type_over(h, "Radius", text);
}

fn type_over(h: &mut Harness<'static, CadApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

fn radius(h: &Harness<'static, CadApp>, circle: &str) -> f64 {
    let handle = Handle(u64::from_str_radix(circle, 16).unwrap());
    let EntityKind::Circle(c) = &h.state().session.doc().unwrap().entity(handle).unwrap().kind else { panic!("no circle") };
    c.radius
}

fn select(h: &mut Harness<'static, CadApp>, handles: &[&String]) {
    h.state_mut().run("select", json!({ "handles": handles })).unwrap();
    h.run_steps(3);
}

#[test]
fn a_click_on_another_object_applies_the_value_to_the_first() {
    let (mut h, circle, line) = circle_and_line();
    type_radius(&mut h, "3");
    let pos = h.state().canvas.xf.unwrap().to_screen(Vec2::new(-12.0, 12.0));
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    // The press and the release in frames of their own, as a mouse sends them.
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(3);
    }
    assert_eq!(radius(&h, &circle), 3.0);
    assert!(h.state().session.selection().iter().any(|s| s.hex() == line), "the click still picks");
    // One edit, in one undo step.
    h.state_mut().run("undo", json!({})).unwrap();
    assert_eq!(radius(&h, &circle), 2.0);
}

/// The window also goes away when nothing is selected any more or a command starts.
#[test]
fn a_value_is_applied_when_the_window_goes_away() {
    let (mut h, circle, _) = circle_and_line();
    type_radius(&mut h, "3");
    select(&mut h, &[]);
    assert_eq!(radius(&h, &circle), 3.0);
    select(&mut h, &[&circle]);
    type_radius(&mut h, "4");
    h.state_mut().start("line");
    h.run_steps(3);
    assert_eq!(radius(&h, &circle), 4.0);
    assert!(h.state().session.running.is_some(), "the command goes on");
    assert!(h.query_by_role_and_label(Role::TextInput, "Radius").is_none(), "and the window is gone");
}

/// An undo that also changes the selection keeps its result and Redo: what was being typed is dropped.
#[test]
fn an_undo_while_typing_is_not_edited_over() {
    let (mut h, circle, line) = circle_and_line();
    type_radius(&mut h, "3");
    h.key_press(Key::Enter);
    h.run_steps(3);
    type_radius(&mut h, "7");
    h.state_mut().run("undo", json!({})).unwrap();
    select(&mut h, &[&line]);
    assert_eq!(radius(&h, &circle), 2.0);
    h.state_mut().run("redo", json!({})).unwrap();
    assert_eq!(radius(&h, &circle), 3.0);
}

/// A field that has the keyboard, with nothing typed in it, shows what an undo put back and leaves it so.
#[test]
fn a_field_nothing_is_typed_in_follows_an_undo() {
    let (mut h, circle, line) = circle_and_line();
    type_radius(&mut h, "3");
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Radius").focus();
    h.run_steps(2);
    h.state_mut().run("undo", json!({})).unwrap();
    select(&mut h, &[&circle]);
    select(&mut h, &[&line]);
    assert_eq!(radius(&h, &circle), 2.0);
}

/// The spaces around a text are part of it: they stay when its field is only passed through, and
/// when they are typed. A blank one is not taken, except for a dimension, which measures again.
#[test]
fn a_text_keeps_the_spaces_around_it() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.show_palettes = false;
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("text", json!({ "at": [0, 0], "text": " A ", "height": 1 })).unwrap();
    app.run("mtext", json!({ "at": [0, 5], "text": " A ", "height": 1, "width": 20 })).unwrap();
    app.run("dimlinear", json!({ "p1": [0, 10], "p2": [9, 10], "at": [5, 12] })).unwrap();
    let handles: Vec<Handle> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
    app.run("properties.set", json!({ "handles": [handles[2].hex()], "textOverride": " A " })).unwrap();
    let mut h = window(app);
    let value = |h: &Harness<'static, CadApp>, i: usize| match &h.state().session.doc().unwrap().entity(handles[i]).unwrap().kind {
        EntityKind::Text(t) => t.value.clone(),
        EntityKind::MText(t) => t.contents.clone(),
        EntityKind::Dimension(d) => d.text.clone(),
        other => panic!("{}", other.type_name()),
    };
    for (i, label) in ["Contents", "Contents", "Text override"].into_iter().enumerate() {
        select(&mut h, &[&handles[i].hex()]);
        let revision = h.state().session.state().unwrap().revision;
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!((value(&h, i).as_str(), h.state().session.state().unwrap().revision), (" A ", revision), "{label} {i}");
        type_over(&mut h, label, "  B ");
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(value(&h, i), "  B ", "{label} {i}");
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.key_press(Key::Backspace);
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(value(&h, i), if i == 2 { "" } else { "  B " }, "{label} {i}");
        // Spaces alone are blank too.
        if i != 2 {
            type_over(&mut h, label, "   ");
            h.key_press(Key::Enter);
            h.run_steps(3);
            assert_eq!(value(&h, i), "  B ", "{label} {i}");
        }
    }
}

#[test]
fn esc_drops_what_was_typed() {
    let (mut h, circle, _) = circle_and_line();
    type_radius(&mut h, "3");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().session.selection().is_empty());
    assert_eq!(radius(&h, &circle), 2.0);
}

#[test]
fn layer_and_linetype_down_then_escape_leave_mixed_drawing_unchanged() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.run("linetype", json!({ "load": "DASHED" })).unwrap();
    let a = app.run("line", json!({ "points": [[0, 0], [5, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    let b = app.run("line", json!({ "points": [[0, 5], [5, 5]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    app.run("properties.set", json!({ "handles": [b], "layer": "Walls", "linetype": "DASHED" })).unwrap();
    app.run("select", json!({ "handles": [a, b] })).unwrap();
    let before_rev = app.session.state().unwrap().revision;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1200.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                cadcraft_ui_egui::quick::quick_properties(app, ui.ctx());
            },
            app,
        );
    h.run_steps(4);
    for label in ["Layer", "Linetype"] {
        h.get_by_role_and_label(Role::ComboBox, label).click();
        h.run_steps(3);
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    let state = h.state().session.state().unwrap();
    assert_eq!(state.revision, before_rev, "browsing and escaping must not edit the drawing");
    assert!(state.doc.layer("*VARIES*").is_none(), "Escape must not create a *VARIES* layer");
    let layers: Vec<String> = state.doc.model.iter().map(|e| e.common.layer.clone()).collect();
    assert_eq!(layers, vec!["0".to_string(), "Walls".to_string()]);
}

#[test]
fn enter_in_quick_properties_returns_focus_even_when_unchanged_or_emptied() {
    // 1. Unchanged and emptied numeric field (Radius).
    let (mut h, circle, _) = circle_and_line();
    h.get_by_role_and_label(Role::TextInput, "Radius").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::TextInput, "Radius").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(radius(&h, &circle), 2.0);
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "unchanged Radius Enter returns focus to drawing");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // Emptied Radius field: Enter returns focus to drawing without mutating the circle.
    select(&mut h, &[&circle]);
    h.get_by_role_and_label(Role::TextInput, "Radius").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(radius(&h, &circle), 2.0);
    h.event(Event::Text("CIRCLE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("circle"), "emptied Radius Enter returns focus to drawing");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // 2. Unchanged text field (Contents of a Text object).
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.show_palettes = false;
    app.run("qpmode", json!({ "on": true })).unwrap();
    let t = app.run("text", json!({ "at": [0, 0], "text": "Label", "height": 1 })).unwrap()["handle"].as_str().unwrap().to_string();
    app.run("select", json!({ "handles": [t] })).unwrap();
    let mut h = window(app);
    h.get_by_role_and_label(Role::TextInput, "Contents").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(t, "Label".to_string())]);
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "unchanged Contents Enter returns focus to drawing");
}

#[test]
fn closing_quick_properties_layer_list_returns_focus_and_ignores_wheel() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.show_palettes = false;
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("layer.new", json!({ "name": "LayerA" })).unwrap();
    let line = app.run("line", json!({ "points": [[0, 0], [5, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    app.run("select", json!({ "handles": [line.clone()] })).unwrap();
    let mut h = window(app);
    let layer_rect = h.get_by_role_and_label(Role::ComboBox, "Layer").rect();
    h.get_by_role_and_label(Role::ComboBox, "Layer").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_some(), "Layer list opened");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Layer").is_focused(), "focus left Quick Properties Layer after Escape");
    h.event(Event::PointerMoved(layer_rect.center()));
    h.run_steps(2);
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(4);
    let handle = Handle(u64::from_str_radix(&line, 16).unwrap());
    assert_eq!(h.state().session.doc().unwrap().entity(handle).unwrap().common.layer, "0", "wheel after Escape leaves layer unchanged");
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "LINE starts after closing Quick Properties Layer list");
}
