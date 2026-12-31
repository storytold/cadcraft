//! Regression tests for Craft UI popovers, context menus, shared field edit menus,
//! narrow plot-style headers, and read-only selectable text.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

const SCREEN: egui::Vec2 = vec2(1600.0, 1000.0);

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en");
        })
        .with_size(SCREEN)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        )
}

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

fn tap(h: &mut Harness<'_, CadApp>, key: Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    steps(h, 2);
}

fn tap_with(h: &mut Harness<'_, CadApp>, key: Key, modifiers: Modifiers) {
    h.input_mut().events.push(Event::ModifiersChanged(modifiers));
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    h.input_mut().events.push(Event::ModifiersChanged(Modifiers::NONE));
    steps(h, 3);
}

fn type_into_cmdline(h: &mut Harness<'_, CadApp>, text: &str) {
    h.input_mut().events.push(Event::Text(text.into()));
    steps(h, 2);
}

fn click_at(h: &mut Harness<'_, CadApp>, pos: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(pos));
    steps(h, 2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        steps(h, 1);
    }
    steps(h, 3);
}

fn first_painted_text_rect(h: &Harness<'_, CadApp>, text: &str) -> Option<egui::Rect> {
    fn find(shape: &egui::Shape, text: &str, out: &mut Option<egui::Rect>) {
        if out.is_some() {
            return;
        }
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => *out = Some(t.visual_bounding_rect()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, out)),
            _ => {}
        }
    }
    let mut found = None;
    for shape in &h.output().shapes {
        find(&shape.shape, text, &mut found);
    }
    found
}

#[test]
fn layer_states_dropdown_enter_restores_focused_state() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "color": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "RedWalls" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "color": 3 })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 5);

    h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    assert!(h.query_by_role_and_label(Role::Button, "RedWalls").is_some(), "dropdown opened");
    tap(&mut h, Key::ArrowDown);
    assert!(h.get_by_role_and_label(Role::Button, "RedWalls").is_focused(), "Down focuses RedWalls");
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);

    let color = h.state().session.doc().unwrap().layer("Walls").unwrap().color;
    assert_eq!(color, cadcraft_color::Color::Index(1), "Enter restores focused layer state");
}

#[test]
fn toolsets_gear_show_all_answers_enter() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.integrated_titlebar = true;
    app.ui.hidden_tools.push("revcloud".into());
    let mut h = harness(app);
    steps(&mut h, 5);

    let show_all_visible =
        |h: &Harness<'_, CadApp>| h.query_by_role_and_label(Role::Button, "Show All").is_some_and(|n| !n.accesskit_node().is_hidden());

    // 1. Pointer-opened gear popover closed by Enter on Show All returns focus to the drawing.
    h.get_by_role_and_label(Role::Button, "Draw options").click();
    steps(&mut h, 4);
    h.get_by_role_and_label(Role::Button, "Show All").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert!(h.state().ui.hidden_tools.is_empty(), "Enter on Show All restores hidden tools");
    assert!(!show_all_visible(&h), "Show All closes gear popover");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Show All in pointer-opened gear popover reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 2. Pointer-opened gear popover closed by Escape returns focus to the drawing.
    h.get_by_role_and_label(Role::Button, "Draw options").click();
    steps(&mut h, 4);
    assert!(show_all_visible(&h), "gear popover reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!show_all_visible(&h), "Escape closed gear popover");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Escape in pointer-opened gear popover reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 3. Pointer-opened gear popover closed by clicking the drawing returns focus to the drawing.
    let drawing_pt = h.state().canvas.rect.expect("canvas rect").center();
    h.get_by_role_and_label(Role::Button, "Draw options").click();
    steps(&mut h, 4);
    assert!(show_all_visible(&h), "gear popover opened before drawing click");
    click_at(&mut h, drawing_pt, PointerButton::Primary);
    assert!(!show_all_visible(&h), "clicking drawing closed gear popover");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after clicking drawing to close gear popover reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 4. Keyboard-opened gear popover keeps focus on the gear button when closed with Escape.
    h.get_by_role_and_label(Role::Button, "Draw options").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert!(show_all_visible(&h), "Enter on focused gear button opens popover");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!show_all_visible(&h), "Escape closes keyboard-opened gear popover");
    assert!(h.get_by_role_and_label(Role::Button, "Draw options").is_focused(), "Escape returns focus to gear button when opened by keyboard");
}

#[test]
fn region_shortcut_menu_answers_arrow_and_enter() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("ui.sample", json!({})).unwrap();
    app.ui.show_layer_list = true;
    let mut h = harness(app);
    steps(&mut h, 6);

    // 1. Right-click layer -> ArrowDown + Enter on Set Current -> typing reaches command line.
    h.get_by_role_and_label(Role::Button, "Center").click_secondary();
    steps(&mut h, 4);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_some(), "layer shortcut menu opened");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::Enter);
    steps(&mut h, 4);
    assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", "0"), "Center", "Enter activates Set Current in region shortcut menu");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Set Current in layer menu reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 2. Right-click layer -> Escape -> typing reaches command line.
    h.get_by_role_and_label(Role::Button, "Center").click_secondary();
    steps(&mut h, 4);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_some(), "layer shortcut menu reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_none(), "Escape closes layer shortcut menu");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Escape in layer menu reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 3. Right-click layer -> click on drawing -> typing reaches command line.
    let drawing_pt = h.state().canvas.rect.expect("canvas rect").center();
    h.get_by_role_and_label(Role::Button, "Center").click_secondary();
    steps(&mut h, 4);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_some(), "layer shortcut menu opened before drawing click");
    click_at(&mut h, drawing_pt, PointerButton::Primary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_none(), "clicking drawing closes layer shortcut menu");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after clicking drawing to close layer menu reaches command line");
}

#[test]
fn show_menu_bar_context_menu_answers_enter() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.set_native_menus(false);
    app.run("ui.toggle.menubar", json!({ "on": false })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 4);

    let at = egui::pos2(1350.0, 17.0);
    click_at(&mut h, at, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Show Menu Bar").is_some(), "Show Menu Bar menu opened");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert!(h.state().ui.in_window_menu, "Enter on Show Menu Bar restores the menu bar");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Show Menu Bar reaches command line");
}

#[test]
fn blocks_palette_context_menu_answers_arrow_and_enter() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [2, 0]] })).unwrap();
    let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    app.run("block", json!({ "name": "Door", "base": [0, 0], "handles": handles, "keep": "delete" })).unwrap();
    for panel in ["layers", "properties"] {
        app.run("ui.dock", json!({ "operation": "close", "panel": panel })).unwrap();
    }
    app.cmdline("BLOCKSPALETTE");
    app.ui.in_window_menu = false;
    let mut h = harness(app);
    steps(&mut h, 6);

    // 1. Right-click Door -> ArrowDown + Enter on Insert -> type 5,5 arrives in cmd.buffer.
    let door = h.get_by_role_and_label(Role::Button, "Door").rect().center();
    click_at(&mut h, door, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_some(), "Blocks palette context menu opened");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    let prompt = h.state().session.prompt_text();
    assert!(prompt.starts_with("INSERT Specify insertion point"), "Enter on Insert starts INSERT (got {prompt:?})");
    type_into_cmdline(&mut h, "5,5");
    assert_eq!(h.state().cmd.buffer, "5,5", "typing coordinates after Blocks palette Insert reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);

    // 2. Right-click Door -> pointer click on Insert -> type 5,5 arrives in cmd.buffer.
    click_at(&mut h, door, PointerButton::Secondary);
    let insert_pos = h.get_by_role_and_label(Role::MenuItem, "Insert").rect().center();
    click_at(&mut h, insert_pos, PointerButton::Primary);
    assert!(h.state().session.prompt_text().starts_with("INSERT Specify insertion point"), "clicking Insert starts INSERT");
    type_into_cmdline(&mut h, "5,5");
    assert_eq!(h.state().cmd.buffer, "5,5", "typing after pointer-clicking Insert reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);

    // 3. Right-click Door -> Escape -> typing reaches command line.
    click_at(&mut h, door, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_some(), "Blocks palette context menu reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_none(), "Escape closes Blocks palette context menu");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Escape in Blocks palette menu reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 4. Right-click Door -> click on drawing -> typing reaches command line.
    let drawing_pt = h.state().canvas.rect.expect("canvas rect").center();
    click_at(&mut h, door, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_some(), "Blocks palette context menu opened before drawing click");
    click_at(&mut h, drawing_pt, PointerButton::Primary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_none(), "clicking drawing closes Blocks palette context menu");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after clicking drawing to close Blocks palette menu reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 5. Keyboard-opened menu (Shift+F10 on focused Door) still returns focus to Door on Escape.
    h.get_by_role_and_label(Role::Button, "Door").focus();
    steps(&mut h, 2);
    tap_with(&mut h, Key::F10, Modifiers::SHIFT);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_some(), "Shift+F10 on focused Door opens its context menu");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Insert").is_none(), "Escape closes keyboard-opened Blocks palette menu");
    assert!(h.get_by_role_and_label(Role::Button, "Door").is_focused(), "Escape returns focus to Door when opened by keyboard");
}

#[test]
fn grip_context_menu_answers_enter_and_escape() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = false;
    app.options.time_sensitive_right_click = false;
    let r = app.run("pline", json!({ "points": [[0, 0], [10, 0], [10, 10]] })).unwrap();
    let handle = r["handle"].as_str().unwrap().to_string();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 5);
    h.state_mut().session.execute("view.set", &json!({ "center": [5, 5], "height": 20 })).unwrap();
    h.state_mut().canvas.zoom_pending = false;
    steps(&mut h, 3);

    // Click polyline vertex (10, 0) rather than (0, 0) where the UCS origin icon sits.
    let vertex = h.state().canvas.xf.unwrap().to_screen(cadcraft_engine::geom::Vec2::new(10.0, 0.0));
    click_at(&mut h, vertex, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Stretch Vertex").is_some(), "grip menu opened on polyline vertex");
    h.get_by_role_and_label(Role::MenuItem, "Stretch Vertex").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("grip"), "Enter on Stretch Vertex starts grip edit");

    // Cancel grip edit, re-select the polyline, and verify Escape closes the pointer-opened grip menu.
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    steps(&mut h, 2);
    click_at(&mut h, vertex, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Stretch Vertex").is_some(), "grip menu reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Stretch Vertex").is_none(), "Escape closes grip menu");
}

#[test]
fn lpm_linetype_load_menu_click_outside_popup_loads_linetype() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.dialog = Some("layers".into());
    let mut h = harness(app);
    steps(&mut h, 6);

    let lt_pos = first_painted_text_rect(&h, "Continuous").expect("Continuous linetype cell painted").center();
    click_at(&mut h, lt_pos, PointerButton::Primary);
    assert!(h.query_by_role_and_label(Role::Button, "Load...").is_some(), "Linetype popup opened");

    h.get_by_role_and_label(Role::Button, "Load...").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Load all").is_some(), "Enter on Load... opens library menu");
    let load_all = h.get_by_role_and_label(Role::MenuItem, "Load all").rect().center();
    click_at(&mut h, load_all, PointerButton::Primary);
    assert!(h.state().session.doc().unwrap().linetype("DASHED").is_some(), "clicking Load all in Linetype Load... menu loads library linetypes");
}

#[test]
fn lpm_row_context_menu_answers_enter() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.dialog = Some("layers".into());
    let mut h = harness(app);
    steps(&mut h, 6);

    let walls = first_painted_text_rect(&h, "Walls").expect("Walls row").center();
    click_at(&mut h, walls, PointerButton::Secondary);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Set Current").is_some(), "LPM row context menu opened");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert_eq!(
        h.state().session.doc().unwrap().header.str("CLAYER", "0"),
        "Walls",
        "Enter on Set Current in LPM row context menu makes layer current"
    );
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Set Current in LPM row context menu reaches command line");
}

#[test]
fn color_picker_true_color_edit_menu_click_outside_keeps_popover_and_enter_applies() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for panel in ["layers", "properties"] {
        app.run("ui.dock", json!({ "operation": "close", "panel": panel })).unwrap();
    }
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    app.ui.dialog = Some("layers".into());
    let mut h = harness(app);
    steps(&mut h, 6);

    let white = first_painted_text_rect(&h, "White").expect("White color cell").center();
    click_at(&mut h, white, PointerButton::Primary);
    h.get_by_role_and_label(Role::Tab, "True Color").click();
    steps(&mut h, 4);
    assert!(h.query_by_role_and_label(Role::Button, "Apply true color").is_some(), "True Color tab shown");

    let field = h
        .get_all(by().role(Role::TextInput))
        .find(|n| !n.accesskit_node().is_hidden() && n.accesskit_node().label().is_some_and(|l| l.to_ascii_lowercase().contains("hex")))
        .expect("Hex field in True Color picker")
        .rect()
        .center();
    click_at(&mut h, field, PointerButton::Primary);
    h.event(Event::Text("#112233".into()));
    steps(&mut h, 2);
    click_at(&mut h, field, PointerButton::Secondary);
    let select_all = h
        .get_all(by().role(Role::MenuItem).label("Select All"))
        .find(|n| !n.accesskit_node().is_hidden())
        .expect("shared EditMenu opened on ColorPicker field")
        .rect()
        .center();
    click_at(&mut h, select_all, PointerButton::Primary);
    assert!(h.query_by_role_and_label(Role::Button, "Apply true color").is_some(), "clicking Select All in EditMenu must keep Color popover open");

    h.get_by_role_and_label(Role::Button, "Apply true color").focus();
    steps(&mut h, 2);
    assert!(h.get_by_role_and_label(Role::Button, "Apply true color").is_focused(), "Apply true color focused");
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    let col = h.state().session.doc().unwrap().layer("0").unwrap().color;
    assert!(matches!(col, cadcraft_color::Color::True(_)), "Enter on Apply true color applies true color (got {col:?})");
}

#[test]
fn properties_field_edit_menu_retains_draft_and_blocks_background_menu() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let r = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let handle = cadcraft_engine::doc::Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    app.run("select", json!({ "handles": [r["handles"][0].clone()] })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 6);

    let start_x =
        h.get_all(by().role(Role::TextInput).label("Start X")).find(|n| !n.accesskit_node().is_hidden()).expect("visible Start X").rect().center();
    click_at(&mut h, start_x, PointerButton::Primary);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    steps(&mut h, 1);
    h.event(Event::Text("42".into()));
    steps(&mut h, 2);

    click_at(&mut h, start_x, PointerButton::Secondary);
    assert!(h.get_all(by().role(Role::MenuItem).label("Select All")).any(|n| !n.accesskit_node().is_hidden()), "EditMenu opened");
    assert!(
        h.query_by_role_and_label(Role::MenuItem, "Hide Palette").is_none(),
        "right-clicking Start X opens only EditMenu, not the Properties background menu"
    );
    let x_now = match &h.state().session.doc().unwrap().entity(handle).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Line(l) => l.a.x,
        _ => panic!("not line"),
    };
    assert!((x_now - 0.0).abs() < 1e-9, "opening EditMenu on Start X must NOT prematurely commit draft 42 (got {x_now})");
}

#[test]
fn page_setup_custom_size_edit_menu_does_not_prematurely_commit() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = false;
    app.run(
        "pagesetup",
        json!({ "layout": "Layout1", "device": "CADCraft PDF", "width": 300.0, "height": 600.0, "landscape": false, "paperUnits": "mm" }),
    )
    .unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    steps(&mut h, 6);

    let before_w = h.state().session.doc().unwrap().layout("Layout1").unwrap().page.width_mm;
    let width_pos = h.get_by_label("Width (mm)").rect().center();
    click_at(&mut h, width_pos, PointerButton::Primary);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    steps(&mut h, 1);
    h.event(Event::Text("500".into()));
    steps(&mut h, 2);

    click_at(&mut h, width_pos, PointerButton::Secondary);
    assert!(h.get_all(by().role(Role::MenuItem).label("Select All")).any(|n| !n.accesskit_node().is_hidden()), "EditMenu opened on Width (mm)");
    let after_w = h.state().session.doc().unwrap().layout("Layout1").unwrap().page.width_mm;
    assert!(
        (after_w - before_w).abs() < 1e-9,
        "opening EditMenu on Page Setup Width must not prematurely commit 500 (before={before_w}, after={after_w})"
    );
}

#[test]
fn mtext_height_edit_menu_escape_keeps_focus_in_height() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("mtext", json!({ "at": [0, 5], "text": "hello", "height": 1 })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 5);
    h.state_mut().session.execute("view.set", &json!({ "center": [2, 4], "height": 20 })).unwrap();
    h.state_mut().canvas.zoom_pending = false;
    steps(&mut h, 3);
    let pos = h.state().canvas.xf.unwrap().to_screen(cadcraft_engine::geom::Vec2::new(0.5, 4.5));
    h.event(Event::PointerMoved(pos));
    steps(&mut h, 2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            steps(&mut h, 1);
        }
    }
    steps(&mut h, 3);
    assert!(h.state().session.editing_mtext().is_some(), "MTEXT editor open");

    let height_pos = h.get_by_role_and_label(Role::SpinButton, "Text height").rect().center();
    click_at(&mut h, height_pos, PointerButton::Primary);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Text height").is_focused(), "Text height focused");
    click_at(&mut h, height_pos, PointerButton::Secondary);
    assert!(h.get_all(by().role(Role::MenuItem).label("Select All")).any(|n| !n.accesskit_node().is_hidden()), "EditMenu opened on Text height");

    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!h.get_all(by().role(Role::MenuItem).label("Select All")).any(|n| !n.accesskit_node().is_hidden()), "Escape closed EditMenu");
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Text height").is_focused(),
        "Escape from Text height EditMenu must return focus to Text height"
    );
}

#[test]
fn selectable_text_copies_without_stealing_cad_shortcuts_or_command_line() {
    use craft::ui::contract::Show as _;

    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let r = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("select", json!({ "handles": [r["handles"][0].clone()] })).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en");
        })
        .with_size(SCREEN)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
                egui::Area::new(egui::Id::unique("audit_selectable_area")).order(egui::Order::Foreground).fixed_pos(egui::pos2(400.0, 200.0)).show(
                    ui.ctx(),
                    |ui| {
                        craft::ui::text::SelectableText::new("Plot styles folder:", "/tmp/plot-styles").mono().show(ui);
                    },
                );
            },
            app,
        );
    steps(&mut h, 6);

    let folder_pos = h
        .get_all(by().value("/tmp/plot-styles"))
        .find(|n| !n.accesskit_node().is_hidden())
        .expect("SelectableText Plot styles folder:")
        .rect()
        .center();
    click_at(&mut h, folder_pos, PointerButton::Primary);

    // Select All + Copy still copy the SelectableText value via Craft's runtime.
    h.input_mut().events.push(Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND });
    h.input_mut().events.push(Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND });
    steps(&mut h, 2);
    h.input_mut().events.push(Event::Copy);
    steps(&mut h, 1);
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("/tmp/plot-styles"), "Cmd/Ctrl+A + Copy copies read-only SelectableText");

    // Delete still deletes selected geometry, and typing still reaches the command line.
    tap(&mut h, Key::Delete);
    steps(&mut h, 3);
    assert!(
        h.state().session.doc().unwrap().model.handles().is_empty(),
        "Delete after clicking read-only SelectableText must still delete selected geometry"
    );
    h.input_mut().events.push(Event::Text("L".into()));
    steps(&mut h, 2);
    assert_eq!(h.state().cmd.buffer, "L", "typing after clicking read-only SelectableText reaches the command line");
}

#[test]
fn plot_style_narrow_column_header_elides_and_keeps_help_visible() {
    fn collect_texts(h: &Harness<'_, CadApp>) -> Vec<(String, egui::Rect, egui::Rect)> {
        fn collect(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect(), clip)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, clip, out)),
                _ => {}
            }
        }
        let mut painted = Vec::new();
        for s in &h.output().shapes {
            collect(&s.shape, s.clip_rect, &mut painted);
        }
        painted
    }

    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("stylesmanager", json!({ "action": "new", "name": "narrow.ctb", "where": "drawing" })).unwrap();
    app.ui.dialog = Some("stylesmanager".into());
    let mut h = harness(app);
    steps(&mut h, 6);

    // Measure the initial Linetype header, its '?' help mark, and the next column's button so the
    // narrowed target width adapts to whatever UI font is installed on Linux, macOS, or Windows.
    let lt_btn = h.get_by_role_and_label(Role::Button, "Linetype").rect();
    let lw_btn = h.get_by_role_and_label(Role::Button, "Lineweight").rect();
    let before = collect_texts(&h);
    let help_before = before
        .iter()
        .find(|(text, rect, _)| text == "?" && rect.left() >= lt_btn.right() && rect.right() <= lw_btn.left())
        .map(|(_, rect, _)| *rect)
        .expect("initial Linetype '?' help mark painted");
    let help_room = (help_before.right() - lt_btn.right()).ceil().max(16.0);
    let target_button_w = (lt_btn.width() * 0.6).max(28.0).min(lt_btn.width() - 8.0);

    // Lineweight's button starts COLUMN_GAP (8) + CELL_PADDING (7) = 15 pt right of Linetype's border.
    let drag_start = egui::pos2(lw_btn.left() - 15.0, lt_btn.center().y);
    let drag_end = egui::pos2(lt_btn.left() + target_button_w + help_room + 4.0, lt_btn.center().y);
    assert!(drag_end.x < drag_start.x, "target width narrows Linetype column: start={drag_start:?}, end={drag_end:?}");
    h.event(Event::PointerMoved(drag_start));
    steps(&mut h, 2);
    h.event(Event::PointerButton { pos: drag_start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    steps(&mut h, 2);
    h.event(Event::PointerMoved(drag_end));
    steps(&mut h, 2);
    h.event(Event::PointerButton { pos: drag_end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    steps(&mut h, 4);

    let lt_after = h.get_by_role_and_label(Role::Button, "Linetype").rect();
    let lw_after = h.get_by_role_and_label(Role::Button, "Lineweight").rect();
    assert!(lw_after.left() < lw_btn.left(), "column drag narrowed Linetype: before={lw_btn:?}, after={lw_after:?}");
    assert!(lt_after.width() < lt_btn.width(), "narrowing shrank Linetype button: before={lt_btn:?}, after={lt_after:?}");
    assert!(lt_after.right() < lw_after.left(), "narrowed Linetype button stays clear of Lineweight column");

    let painted = collect_texts(&h);
    assert!(
        painted.iter().any(|(text, rect, _)| text.contains('…') && lt_after.intersects(*rect)),
        "narrowed Linetype header elides with ellipsis: {painted:?}"
    );
    assert!(
        painted
            .iter()
            .any(|(text, rect, clip)| text == "?" && rect.left() >= lt_after.right() && rect.right() <= lw_after.left() && clip.contains_rect(*rect)),
        "Linetype '?' help remains visible inside the narrowed column: lt={lt_after:?}, lw={lw_after:?}, painted={painted:?}"
    );
}
