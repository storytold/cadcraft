//! The Layers palette's current layer list by keyboard (#3400): Down from the combo goes to the
//! current layer, Up and Down move from layer name to layer name and scroll it into view, and
//! Enter makes the focused layer current. The command line doesn't take the arrows meanwhile.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

const SCREEN: egui::Vec2 = vec2(1600.0, 1000.0);

/// Runs `n` frames as the desktop app does, each through its raw input hook.
fn steps(h: &mut Harness<'_, CadApp>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        let mut raw = std::mem::take(h.input_mut());
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        h.state_mut().before_input(&ctx);
        *h.input_mut() = raw;
        h.run_steps(1);
    }
}

/// Presses and releases `key`, then lets the app take it.
fn tap(h: &mut Harness<'_, CadApp>, key: Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    steps(h, 2);
}

/// The layer whose name has the focus. Properties also shows the current layer's name, so a name
/// can be on two buttons.
fn focused_layer(h: &Harness<'_, CadApp>) -> Option<String> {
    (0..60).map(|i| format!("Many {i:02}")).find(|name| h.query_all_by_role_and_label(Role::Button, name).any(|n| n.is_focused()))
}

#[test]
fn arrow_keys_move_through_the_current_layer_list_and_enter_picks_one() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for i in 0..60 {
        app.run("layer.new", json!({ "name": format!("Many {i:02}") })).unwrap();
    }
    app.run("layer.current", json!({ "name": "Many 05" })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    steps(&mut h, 5);
    h.get_by_role_and_label(Role::ComboBox, "Many 05").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    assert!(h.query_by_role_and_label(Role::Button, "Many 59").is_some(), "Enter on the combo opens the list");

    tap(&mut h, Key::ArrowDown);
    assert_eq!(focused_layer(&h).as_deref(), Some("Many 05"), "Down from the combo goes to the current layer");
    for _ in 0..60 {
        tap(&mut h, Key::ArrowDown);
    }
    assert_eq!(focused_layer(&h).as_deref(), Some("Many 59"), "Down walks the layer names to the last one");
    steps(&mut h, 3);
    let last = h.get_by_role_and_label(Role::Button, "Many 59").rect();
    let combo = h.get_by_role_and_label(Role::ComboBox, "Many 05").rect();
    assert!(
        last.top() > combo.bottom() && last.bottom() < combo.bottom() + 340.0,
        "the last layer is scrolled into the list: {last:?} below {combo:?}"
    );
    tap(&mut h, Key::ArrowUp);
    assert_eq!(focused_layer(&h).as_deref(), Some("Many 58"), "Up goes back one layer");

    tap(&mut h, Key::Enter);
    steps(&mut h, 2);
    assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", ""), "Many 58", "Enter makes the focused layer current");
    assert!(h.state().cmd.buffer.is_empty(), "the command line didn't take the keys: {:?}", h.state().cmd.buffer);
}

#[test]
fn each_row_button_names_its_layer() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    steps(&mut h, 5);
    h.get_by_role_and_label(Role::ComboBox, "0").click();
    steps(&mut h, 3);
    for action in ["On/Off", "Freeze/Thaw", "Lock/Unlock"] {
        for layer in ["0", "Walls"] {
            let name = format!("{action}, {layer}");
            assert!(h.query_by_role_and_label(Role::Button, &name).is_some(), "the list has a button named {name:?}");
        }
    }
}

#[test]
fn escape_closes_layer_name_and_description_inline_editors_with_nothing_typed() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    // Floated wide: docked, the pointer can't reach the Description column without scrolling.
    app.run("layer", serde_json::Value::Null).unwrap();
    app.run("ui.dock", json!({ "operation": "float", "panel": "layerManager", "rect": [20, 60, 1500, 700] })).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(SCREEN)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    // 1. New Layer opens the inline Name editor with focus and nothing typed.
    h.get_by_role_and_label(Role::Button, "New Layer").click();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused(), "inline rename editor has focus");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::TextInput, "Name").is_none(), "Escape closes untouched layer rename box");
    // 2. Double-clicking the description cell opens the inline Description editor with nothing typed.
    let desc = h.get_all_by_role_and_label(Role::Button, "Description").next().unwrap().rect().center();
    h.event(egui::Event::PointerMoved(desc));
    h.run_steps(2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: desc, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::TextInput, "Description").is_focused(), "inline description editor has focus");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::TextInput, "Description").is_none(), "Escape closes untouched layer description box");
}

#[test]
fn closed_properties_layer_list_steps_with_down_arrow_more_than_once() {
    use egui_kittest::kittest::by;

    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Alpha" })).unwrap();
    app.run("layer.new", json!({ "name": "Beta" })).unwrap();
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let handle = cadcraft_engine::doc::Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    app.run("select", json!({ "handles": [line["handles"][0].clone()] })).unwrap();

    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    steps(&mut h, 5);

    let layer_of = |h: &Harness<'_, CadApp>| h.state().session.doc().unwrap().entity(handle).unwrap().common.layer.clone();
    assert_eq!(layer_of(&h), "0");

    h.get(by().role(Role::ComboBox).label("Layer").value("0")).focus();
    steps(&mut h, 2);
    assert!(h.get(by().role(Role::ComboBox).label("Layer").value("0")).is_focused(), "Properties Layer list takes focus");

    tap(&mut h, Key::ArrowDown);
    assert_eq!(layer_of(&h), "Alpha", "first Down arrow steps closed Layer list to Alpha");
    assert!(h.get(by().role(Role::ComboBox).label("Layer").value("Alpha")).is_focused(), "focus stays on closed Layer list after first Down");

    tap(&mut h, Key::ArrowDown);
    assert_eq!(layer_of(&h), "Beta", "second Down arrow steps closed Layer list to Beta");
    assert!(h.get(by().role(Role::ComboBox).label("Layer").value("Beta")).is_focused(), "focus stays on closed Layer list after second Down");
}

#[test]
fn escape_leaves_closed_properties_layer_list_and_returns_typing_to_command_line() {
    use egui_kittest::kittest::by;

    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Alpha" })).unwrap();
    app.run("layer.new", json!({ "name": "Linework" })).unwrap();
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let handle = cadcraft_engine::doc::Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    app.run("select", json!({ "handles": [line["handles"][0].clone()] })).unwrap();

    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(SCREEN).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    steps(&mut h, 5);

    let layer_of = |h: &Harness<'_, CadApp>| h.state().session.doc().unwrap().entity(handle).unwrap().common.layer.clone();
    h.get(by().role(Role::ComboBox).label("Layer").value("0")).focus();
    steps(&mut h, 2);

    tap(&mut h, Key::ArrowDown);
    assert_eq!(layer_of(&h), "Alpha", "Down steps closed Layer list");
    assert!(h.get(by().role(Role::ComboBox).label("Layer").value("Alpha")).is_focused(), "focus stays on closed Layer list across Down");

    tap(&mut h, Key::Escape);
    steps(&mut h, 2);
    assert!(!h.get(by().role(Role::ComboBox).label("Layer").value("Alpha")).is_focused(), "Escape leaves the closed Layer list");

    h.input_mut().events.push(egui::Event::Text("L".into()));
    steps(&mut h, 2);
    assert_eq!(h.state().cmd.buffer, "L", "typing after Escape reaches the command line");
    assert_eq!(layer_of(&h), "Alpha", "typing L does not move the object to layer Linework");

    tap(&mut h, Key::Enter);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "Enter starts LINE");
    assert_eq!(layer_of(&h), "Alpha", "Enter does not change the object's layer");
}
