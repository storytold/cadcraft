//! A value typed in Properties and not confirmed with Enter is applied to the object it was typed
//! for, also when what takes the keyboard from its field picks another object (#4994).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

/// The whole window with the objects `draw` makes; the ones it returns are selected.
fn window(draw: impl FnOnce(&mut CadApp) -> Vec<String>) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    let selected = draw(&mut app);
    app.run("zoom", json!({ "mode": "extents" })).unwrap();
    app.run("select", json!({ "handles": selected })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 1100.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(8);
    h
}

fn line(app: &mut CadApp, y: f64) -> String {
    app.run("line", json!({ "points": [[0, y], [10, y]] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// Types `text` over what the field `label` shows, without Enter.
fn type_into(h: &mut Harness<'static, CadApp>, label: &str, text: &str) {
    h.get(by().role(Role::TextInput).label(label).predicate(|node| !node.is_hidden())).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

/// Clicks the drawing at `at`, the press and the release in frames of their own, as a mouse sends them.
fn click(h: &mut Harness<'static, CadApp>, at: Vec2) {
    let pos = h.state().canvas.xf.unwrap().to_screen(at);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(3);
    }
}

fn kind(h: &Harness<'static, CadApp>, handle: &str) -> EntityKind {
    let handle = Handle(u64::from_str_radix(handle, 16).unwrap());
    h.state().session.doc().unwrap().entity(handle).unwrap().kind.clone()
}

fn start_x(h: &Harness<'static, CadApp>, handle: &str) -> f64 {
    let EntityKind::Line(l) = kind(h, handle) else { panic!("{handle} is no line") };
    l.a.x
}

/// Two lines, the lower one selected and 3 typed as its Start X.
fn two_lines() -> (Harness<'static, CadApp>, String, String) {
    let (mut first, mut second) = (String::new(), String::new());
    let mut h = window(|app| {
        (first, second) = (line(app, 0.0), line(app, 6.0));
        vec![first.clone()]
    });
    type_into(&mut h, "Start X", "3");
    (h, first, second)
}

#[test]
fn a_click_on_another_object_applies_the_value_to_the_first() {
    let (mut h, first, second) = two_lines();
    click(&mut h, Vec2::new(4.0, 6.0));
    assert_eq!((start_x(&h, &first), start_x(&h, &second)), (3.0, 0.0));
    assert!(h.state().session.selection().iter().any(|s| s.hex() == second), "the click still picks");
    // One edit, in one undo step.
    h.state_mut().run("undo", json!({})).unwrap();
    assert_eq!(start_x(&h, &first), 0.0);
}

#[test]
fn a_selection_changed_by_a_script_applies_the_value_to_the_first() {
    let (mut h, first, second) = two_lines();
    h.state_mut().run("select", json!({ "handles": [second] })).unwrap();
    h.run_steps(3);
    h.event(Event::Text("7".into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!((start_x(&h, &first), start_x(&h, &second)), (3.0, 0.0));
}

/// An undo that also changes the selection keeps its result and Redo: what was being typed is dropped.
#[test]
fn an_undo_while_typing_is_not_edited_over() {
    let (mut h, first, _) = two_lines();
    h.key_press(Key::Enter);
    h.run_steps(3);
    type_into(&mut h, "Start X", "7");
    h.state_mut().run("undo", json!({})).unwrap();
    h.state_mut().run("select", json!({ "handles": [] })).unwrap();
    h.run_steps(3);
    assert_eq!(start_x(&h, &first), 0.0);
    h.state_mut().run("redo", json!({})).unwrap();
    assert_eq!(start_x(&h, &first), 3.0);
}

/// A field that has the keyboard, with nothing typed in it, shows what an undo put back and leaves it so.
#[test]
fn a_field_nothing_is_typed_in_follows_an_undo() {
    let (mut h, first, second) = two_lines();
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get(by().role(Role::TextInput).label("Start X").predicate(|node| !node.is_hidden())).focus();
    h.run_steps(2);
    h.state_mut().run("undo", json!({})).unwrap();
    h.state_mut().run("select", json!({ "handles": [first] })).unwrap();
    h.run_steps(3);
    h.state_mut().run("select", json!({ "handles": [second] })).unwrap();
    h.run_steps(3);
    assert_eq!(start_x(&h, &first), 0.0);
    h.state_mut().run("redo", json!({})).unwrap();
    assert_eq!(start_x(&h, &first), 3.0);
}

/// Typed text stays through a script setting the same value and an undo of that.
#[test]
fn typed_text_outlives_a_drawing_that_agrees_with_it_for_a_while() {
    let (mut h, first, second) = two_lines();
    // As the field shows 3, so that the drawing's value reads the same.
    type_into(&mut h, "Start X", "3.0000");
    h.state_mut().run("properties.set", json!({ "handles": [first], "start": [3.0, 0.0] })).unwrap();
    h.run_steps(3);
    assert_eq!(start_x(&h, &first), 3.0);
    h.state_mut().run("undo", json!({})).unwrap();
    h.state_mut().run("select", json!({ "handles": [first] })).unwrap();
    h.run_steps(3);
    assert_eq!(start_x(&h, &first), 0.0);
    h.state_mut().run("select", json!({ "handles": [second] })).unwrap();
    h.run_steps(3);
    assert_eq!(start_x(&h, &first), 3.0);
}

#[test]
fn a_current_property_typed_with_nothing_selected_is_set_when_an_object_is_picked() {
    let mut h = window(|app| {
        line(app, 0.0);
        line(app, 6.0);
        Vec::new()
    });
    type_into(&mut h, "Linetype scale", "3");
    click(&mut h, Vec2::new(4.0, 6.0));
    assert_eq!(h.state().session.selection().len(), 1);
    assert_eq!(h.state().session.doc().unwrap().header.f64("CELTSCALE", 1.0), 3.0);
}

#[test]
fn an_attribute_value_and_text_contents_are_applied_too() {
    let (mut text, mut door) = (String::new(), String::new());
    let mut h = window(|app| {
        let tag = app.run("attdef", json!({ "tag": "NO", "default": "1", "at": [0, 1] })).unwrap()["handle"].clone();
        app.run("block", json!({ "name": "Door", "base": [0, 0], "handles": [tag] })).unwrap();
        door = app.run("insert", json!({ "name": "Door", "at": [0, 0] })).unwrap()["handle"].as_str().unwrap().to_string();
        text = app.run("text", json!({ "at": [0, 3], "text": "Old", "height": 1 })).unwrap()["handle"].as_str().unwrap().to_string();
        line(app, 6.0);
        vec![door.clone()]
    });
    type_into(&mut h, "NO", "12");
    click(&mut h, Vec2::new(4.0, 6.0));
    let at = Handle(u64::from_str_radix(&door, 16).unwrap());
    assert_eq!(cadcraft_engine::attributes(h.state().session.doc().unwrap(), at)[0].value, "12");

    h.state_mut().run("select", json!({ "handles": [text] })).unwrap();
    h.run_steps(3);
    type_into(&mut h, "Contents", "New");
    click(&mut h, Vec2::new(4.0, 6.0));
    let EntityKind::Text(t) = kind(&h, &text) else { panic!("no text") };
    assert_eq!(t.value, "New");
}

#[test]
fn a_transparency_typed_in_its_menu_reaches_only_the_first() {
    let (mut first, mut second) = (String::new(), String::new());
    let mut h = window(|app| {
        (first, second) = (line(app, 0.0), line(app, 6.0));
        vec![first.clone()]
    });
    // The last of the General rows that say ByLayer.
    h.query_all_by_label("ByLayer").last().unwrap().click();
    h.run_steps(3);
    h.get_by_role(Role::SpinButton).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text("40".into()));
    h.run_steps(2);
    // The window goes to the back, and the press that brings it to the front again picks.
    let pos = h.state().canvas.xf.unwrap().to_screen(Vec2::new(4.0, 6.0));
    h.input_mut().focused = false;
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    h.input_mut().focused = true;
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(3);
    }
    let transparency = |handle: &str| {
        let handle = Handle(u64::from_str_radix(handle, 16).unwrap());
        h.state().session.doc().unwrap().entity(handle).unwrap().common.transparency.name()
    };
    assert_eq!((transparency(&first), transparency(&second)), ("40".to_string(), "ByLayer".to_string()));
}

#[test]
fn esc_drops_what_was_typed() {
    let (mut h, first, _) = two_lines();
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().session.selection().is_empty());
    assert_eq!(start_x(&h, &first), 0.0);
}

#[test]
fn typing_a_command_reaches_the_command_line_after_properties_commit_pick_or_toolbar_click() {
    let mut handle = String::new();
    let mut h = window(|app| {
        app.run("layer.new", json!({ "name": "LayerA" })).unwrap();
        handle = line(app, 0.0);
        vec![handle.clone()]
    });
    // 1. After Enter in a Properties text field, typed letters reach the command line.
    type_into(&mut h, "Start X", "3");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(start_x(&h, &handle), 3.0);
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "LINE starts after Properties Enter");
    h.key_press(Key::Escape);
    h.run_steps(3);
    // 2. After picking a layer from the Properties drop-down, typed letters reach the command line.
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Layer").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "LayerA").click();
    h.run_steps(4);
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "LINE starts after Layer pick");
    h.key_press(Key::Escape);
    h.run_steps(3);
    // 3. Clicking a toolbar button while a Properties field has focus returns focus to the drawing.
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    h.get(by().role(Role::TextInput).label("Start X").predicate(|node| !node.is_hidden())).focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Zoom Extents").click();
    h.run_steps(4);
    h.event(Event::Text("CIRCLE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("circle"), "CIRCLE starts after toolbar click");
}

#[test]
fn closing_palette_list_without_pick_returns_focus_and_ignores_wheel() {
    let mut handle = String::new();
    let mut h = window(|app| {
        app.run("layer.new", json!({ "name": "LayerA" })).unwrap();
        app.run("layer.new", json!({ "name": "LayerB" })).unwrap();
        handle = line(app, 0.0);
        vec![handle.clone()]
    });
    let entity_layer = |h: &Harness<'static, CadApp>| {
        let id = Handle(u64::from_str_radix(&handle, 16).unwrap());
        h.state().session.doc().unwrap().entity(id).unwrap().common.layer.clone()
    };
    let wheel_over = |h: &mut Harness<'static, CadApp>, pos: egui::Pos2, dy: f32| {
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(4);
    };

    // 1. Open Layer list in Properties, close with Escape, and scroll wheel over the closed list.
    let layer_rect = h.get_by_role_and_label(Role::ComboBox, "Layer").rect();
    h.get_by_role_and_label(Role::ComboBox, "Layer").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_some(), "Layer list opened");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_none(), "Escape closed Layer list");
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Layer").is_focused(), "focus left Layer after Escape");
    wheel_over(&mut h, layer_rect.center(), -1.0);
    assert_eq!(entity_layer(&h), "0", "wheel down after Escape must not change the object's layer");
    wheel_over(&mut h, layer_rect.center(), 1.0);
    assert_eq!(entity_layer(&h), "0", "wheel up after Escape must not change the object's layer");

    // Focus returned to the drawing: typing a command starts it immediately.
    h.event(Event::Text("LINE".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "LINE starts after closing Layer list with Escape");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // 2. Reaching Layer by keyboard focus (e.g. Tab) without opening it: wheel must not change layer.
    h.state_mut().run("select", json!({ "handles": [handle.clone()] })).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Layer").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Layer").is_focused());
    wheel_over(&mut h, layer_rect.center(), -1.0);
    assert_eq!(entity_layer(&h), "0", "wheel down over focused Layer list must not change the object's layer");
    wheel_over(&mut h, layer_rect.center(), 1.0);
    assert_eq!(entity_layer(&h), "0", "wheel up over focused Layer list must not change the object's layer");
}

#[test]
fn first_letter_after_escape_in_palette_list_reaches_command_line() {
    let mut handle = String::new();
    let mut h = window(|app| {
        app.run("layer.new", json!({ "name": "LayerA" })).unwrap();
        handle = line(app, 0.0);
        vec![handle.clone()]
    });

    // 1. Open Layer list, press Escape, and immediately type 'L' on the very next pass (no idle frames).
    h.get_by_role_and_label(Role::ComboBox, "Layer").click();
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_some(), "Layer list opened");

    h.key_press(Key::Escape);
    h.run_steps(1);
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Layer").is_focused(), "focus returns to drawing on the Escape frame itself");

    h.event(Event::Text("L".into()));
    h.run_steps(1);
    assert_eq!(h.state().cmd.buffer, "L", "first letter immediately after Escape goes to the command line");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_none(), "first letter after Escape must not reopen the palette list");
    assert!(!h.state().session.selection().is_empty(), "Escape closing the list must not deselect the drawing selection");

    // 2. Same when stepping with Down arrow before Escape.
    h.state_mut().cmd.buffer.clear();
    h.get_by_role_and_label(Role::ComboBox, "Layer").click();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(1);
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Layer").is_focused(), "focus returns on the Escape frame after Down");

    h.event(Event::Text("L".into()));
    h.run_steps(1);
    assert_eq!(h.state().cmd.buffer, "L", "first letter immediately after Down+Escape goes to the command line");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "LayerA").is_none(), "Layer list stays closed");
}
