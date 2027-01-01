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
    // Allow 1 pt for sub-pixel glyph bounding-rect overhang across platform fonts.
    assert!(
        painted.iter().any(|(text, rect, clip)| text == "?"
            && rect.left() >= lt_after.right()
            && rect.right() <= lw_after.left()
            && clip.expand(1.0).contains_rect(*rect)),
        "Linetype '?' help remains visible inside the narrowed column: lt={lt_after:?}, lw={lw_after:?}, painted={painted:?}"
    );
}

#[test]
fn layer_popovers_close_and_deselect_on_first_escape_when_object_selected() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "color": 1 })).unwrap();
    app.run("layerstate.save", json!({ "name": "RedWalls" })).unwrap();
    app.run("layer.set", json!({ "name": "Walls", "color": 3 })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 6);
    h.state_mut().session.execute("view.set", &json!({ "center": [5, 0], "height": 20 })).unwrap();
    h.state_mut().canvas.zoom_pending = false;
    steps(&mut h, 3);

    let select_line = |h: &mut Harness<'_, CadApp>| {
        let pos = h.state().canvas.xf.expect("canvas transform").to_screen(cadcraft_engine::geom::Vec2::new(5.0, 0.0));
        click_at(h, pos, PointerButton::Primary);
        assert_eq!(h.state().session.selection().len(), 1, "clicking line selects it and focuses the drawing");
    };
    let visible_button =
        |h: &Harness<'_, CadApp>, label: &str| h.query_by_role_and_label(Role::Button, label).is_some_and(|n| !n.accesskit_node().is_hidden());

    // 1. Current Layer popover.
    select_line(&mut h);
    let cur_layer = h.get_by_role_and_label(Role::ComboBox, "0").rect().center();
    click_at(&mut h, cur_layer, PointerButton::Primary);
    assert!(visible_button(&h, "Walls"), "Current Layer popover opened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!visible_button(&h, "Walls"), "first Escape closes Current Layer popover");
    assert!(h.state().session.selection().is_empty(), "first Escape also deselects the object");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after closing Current Layer popover reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 2. Layer States popover.
    select_line(&mut h);
    let layer_states = h.get_by_role_and_label(Role::ComboBox, "Unsaved Layer State").rect().center();
    click_at(&mut h, layer_states, PointerButton::Primary);
    assert!(visible_button(&h, "RedWalls"), "Layer States popover opened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!visible_button(&h, "RedWalls"), "first Escape closes Layer States popover");
    assert!(h.state().session.selection().is_empty(), "first Escape also deselects the object");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after closing Layer States popover reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 3. Keyboard-opened Current Layer popover still closes on Escape from opener and from a focused row.
    h.get_by_role_and_label(Role::ComboBox, "0").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    assert!(visible_button(&h, "Walls"), "Enter opens focused Current Layer popover");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!visible_button(&h, "Walls"), "Escape from opener closes Current Layer popover");

    h.get_by_role_and_label(Role::ComboBox, "0").focus();
    steps(&mut h, 2);
    tap(&mut h, Key::Enter);
    assert!(visible_button(&h, "Walls"), "Enter reopens Current Layer popover");
    tap(&mut h, Key::ArrowDown);
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!visible_button(&h, "Walls"), "Escape from focused row closes Current Layer popover");
}

#[test]
fn command_and_middle_snap_menus_leave_typing_with_command_line() {
    let menu_visible =
        |h: &Harness<'_, CadApp>, label: &str| h.query_by_role_and_label(Role::MenuItem, label).is_some_and(|n| !n.accesskit_node().is_hidden());

    // 1. In-command right-click menu: typing C + Enter closes the LINE triangle instead of activating Cancel.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.options.time_sensitive_right_click = false;
    let mut h = harness(app);
    steps(&mut h, 6);
    h.state_mut().cmdline("LINE 0,0 10,0 10,10");
    steps(&mut h, 3);
    assert_eq!(h.state().session.doc().unwrap().model.len(), 2, "LINE drew two segments");
    let canvas_pt = h.state().canvas.rect.expect("canvas rect").center();
    click_at(&mut h, canvas_pt, PointerButton::Secondary);
    assert!(menu_visible(&h, "Cancel"), "in-command shortcut menu opened");
    type_into_cmdline(&mut h, "C");
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert_eq!(h.state().session.doc().unwrap().model.len(), 3, "C + Enter closed the triangle instead of activating Cancel");
    assert!(!h.state().session.prompting(), "LINE finished after closing");

    // Escape closes the open in-command menu on the first press and cancels LINE.
    h.state_mut().cmdline("LINE 0,0 10,0");
    steps(&mut h, 3);
    click_at(&mut h, canvas_pt, PointerButton::Secondary);
    assert!(menu_visible(&h, "Cancel"), "in-command shortcut menu reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!menu_visible(&h, "Cancel"), "first Escape closes in-command shortcut menu");
    assert!(!h.state().session.prompting(), "first Escape also cancels LINE");

    // 2. Middle-button Object Snap menu (MBUTTONPAN 0): typing C + Enter closes the LINE triangle.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.options.time_sensitive_right_click = false;
    let mut h = harness(app);
    steps(&mut h, 6);
    h.state_mut().cmdline("MBUTTONPAN 0");
    h.state_mut().cmdline("LINE 0,0 10,0 10,10");
    steps(&mut h, 3);
    let canvas_pt = h.state().canvas.rect.expect("canvas rect").center();
    click_at(&mut h, canvas_pt, PointerButton::Middle);
    assert!(menu_visible(&h, "Endpoint"), "middle-button Object Snap menu opened");
    type_into_cmdline(&mut h, "C");
    tap(&mut h, Key::Enter);
    steps(&mut h, 3);
    assert_eq!(h.state().session.doc().unwrap().model.len(), 3, "C + Enter with middle snap menu open closed the triangle");
    assert!(!h.state().session.prompting(), "LINE finished after closing");

    // Escape closes the open middle-button Object Snap menu on the first press and cancels LINE.
    h.state_mut().cmdline("LINE 0,0 10,0");
    steps(&mut h, 3);
    click_at(&mut h, canvas_pt, PointerButton::Middle);
    assert!(menu_visible(&h, "Endpoint"), "middle-button Object Snap menu reopened");
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(!menu_visible(&h, "Endpoint"), "first Escape closes middle-button Object Snap menu");
    assert!(!h.state().session.prompting(), "first Escape also cancels LINE");
}

#[test]
fn wheel_outside_focused_number_field_does_not_step_value() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("stylesmanager", json!({ "action": "new", "name": "wheel.ctb", "where": "drawing" })).unwrap();
    app.ui.dialog = Some("stylesmanager".into());
    let mut h = harness(app);
    steps(&mut h, 6);

    let screening_rect = h.get_by_role_and_label(Role::SpinButton, "Screening Color_1").rect();
    click_at(&mut h, screening_rect.center(), PointerButton::Primary);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Screening Color_1").is_focused(), "Screening Color_1 focused");

    // Move pointer several rows below the focused field and turn the wheel 3 notches.
    let below = egui::pos2(screening_rect.center().x, screening_rect.bottom() + 120.0);
    h.event(Event::PointerMoved(below));
    steps(&mut h, 2);
    for _ in 0..3 {
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        steps(&mut h, 2);
    }

    let table = h.state().session.doc().unwrap().plot_style_tables.iter().find(|t| t.name == "wheel.ctb").expect("wheel.ctb table");
    let color1 = table.styles.iter().find(|s| s.name == "Color_1").expect("Color_1 style");
    assert_eq!(color1.screening, 100, "wheel scrolled outside focused Screening field must not change its value");
}

#[test]
fn edit_text_escape_keeps_typed_text_for_ok() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = false;
    let r = app.run("text", json!({ "at": [0, 0], "text": "A", "height": 1 })).unwrap();
    let hex = r["handle"].as_str().expect("text handle").to_string();
    let handle = cadcraft_engine::doc::Handle::parse_hex(&hex).unwrap();
    app.ui.dialog = Some(format!("textedit:{hex}"));
    let mut h = harness(app);
    steps(&mut h, 6);

    let field_pos = h.get_by_role_and_label(Role::TextInput, "Text").rect().center();
    click_at(&mut h, field_pos, PointerButton::Primary);
    tap_with(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("B".into()));
    steps(&mut h, 2);
    tap(&mut h, Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().ui.dialog.is_some(), "Edit Text dialog stays open after Escape");

    let ok_pos = h.get_by_role_and_label(Role::Button, "OK").rect().center();
    click_at(&mut h, ok_pos, PointerButton::Primary);
    assert!(h.state().ui.dialog.is_none(), "OK closes Edit Text dialog");
    let value = match &h.state().session.doc().unwrap().entity(handle).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Text(t) => t.value.clone(),
        other => panic!("expected Text, got {other:?}"),
    };
    assert_eq!(value, "B", "OK writes text kept after Escape");
}

#[test]
fn properties_color_transparency_and_hatch_pattern_return_focus_to_drawing() {
    // 1. Properties Color (color_button_resolved) and Properties Transparency.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line_hex = line["handles"][0].as_str().unwrap().to_string();
    let line_handle = cadcraft_engine::doc::Handle::parse_hex(&line_hex).unwrap();
    app.run("select", json!({ "handles": [line_hex] })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 6);

    // Click the Properties Color swatch button (right of the "Color" label).
    let color_label = h.get_by_role_and_label(Role::Label, "Color").rect();
    click_at(&mut h, egui::pos2(color_label.right() + 40.0, color_label.center().y), PointerButton::Primary);
    let r010 = h.get_by_role_and_label(Role::Button, "Index color: 010").rect();
    click_at(&mut h, r010.center(), PointerButton::Primary);
    assert_eq!(
        h.state().session.doc().unwrap().entity(line_handle).unwrap().common.color,
        cadcraft_color::Color::Index(10),
        "Color popover picked ACI 10"
    );
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Properties Color pick reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // Re-select the line (Escape above cleared selection), then click Properties Transparency ("ByLayer") and pick "ByBlock".
    h.state_mut().run("select", json!({ "handles": [line_handle.hex()] })).unwrap();
    steps(&mut h, 4);
    let tr_label = h.get_by_role_and_label(Role::Label, "Transparency").rect();
    let tr_btn = h
        .get_all(by().role(Role::Button).label("ByLayer"))
        .find(|n| !n.accesskit_node().is_hidden() && (n.rect().center().y - tr_label.center().y).abs() < 12.0)
        .expect("Transparency ByLayer button")
        .rect()
        .center();
    click_at(&mut h, tr_btn, PointerButton::Primary);
    let by_block = h.get_by_role_and_label(Role::Button, "ByBlock").rect().center();
    click_at(&mut h, by_block, PointerButton::Primary);
    assert_eq!(
        h.state().session.doc().unwrap().entity(line_handle).unwrap().common.transparency,
        cadcraft_engine::doc::Transparency::ByBlock,
        "Transparency popover picked ByBlock"
    );
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Properties Transparency pick reaches command line");
    tap(&mut h, Key::Escape);
    steps(&mut h, 2);

    // 2. Properties Hatch Pattern (patterns::picker).
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.run("rectang", json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    let hatch = app.run("hatch", json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap();
    let hatch_hex = hatch["handle"].as_str().unwrap().to_string();
    let hatch_handle = cadcraft_engine::doc::Handle::parse_hex(&hatch_hex).unwrap();
    app.run("select", json!({ "handles": [hatch_hex] })).unwrap();
    let mut h = harness(app);
    steps(&mut h, 6);

    let pattern_btn = h.get_by_role_and_label(Role::Button, "ANSI31").rect().center();
    click_at(&mut h, pattern_btn, PointerButton::Primary);
    let solid = h.get_by_role_and_label(Role::Button, "SOLID").rect().center();
    click_at(&mut h, solid, PointerButton::Primary);
    let picked_pattern = match &h.state().session.doc().unwrap().entity(hatch_handle).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Hatch(hh) => hh.pattern.clone(),
        other => panic!("expected Hatch, got {other:?}"),
    };
    assert_eq!(picked_pattern, "SOLID", "Pattern popover picked SOLID");
    type_into_cmdline(&mut h, "L");
    assert_eq!(h.state().cmd.buffer, "L", "typing after Hatch Pattern pick reaches command line");
}

#[test]
fn middle_click_closes_only_the_pointed_drawing_tab() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("new", json!({})).unwrap();
    app.run("new", json!({})).unwrap();
    app.ui.start_tab = false;
    let [first, second, current] = std::array::from_fn(|i| app.session.docs[i].title.clone());
    let mut h = harness(app);
    steps(&mut h, 5);

    let start = h.get_by_role_and_label(Role::Tab, "Start").rect().center();
    click_at(&mut h, start, PointerButton::Middle);
    assert!(!h.state().ui.start_tab);
    assert_eq!(h.state().session.docs.len(), 3);

    let inactive = h.get_by_role_and_label(Role::Tab, &second).rect().center();
    click_at(&mut h, inactive, PointerButton::Middle);
    let session = &h.state().session;
    assert_eq!(session.docs.len(), 2);
    assert_eq!(session.docs[0].title, first);
    assert_eq!(session.docs[session.active].title, current);

    let active = h.get_by_role_and_label(Role::Tab, &current).rect().center();
    click_at(&mut h, active, PointerButton::Middle);
    assert_eq!(h.state().session.docs.len(), 1);
    assert_eq!(h.state().session.docs[0].title, first);
}

#[test]
fn middle_click_on_close_button_can_cancel_an_unsaved_drawing() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let title = app.session.docs[0].title.clone();
    app.run("new", json!({})).unwrap();
    app.ui.start_tab = false;
    let mut h = harness(app);
    steps(&mut h, 5);
    let tab = h.get_by_role_and_label(Role::Tab, &title).rect().center();
    h.event(Event::PointerMoved(tab));
    steps(&mut h, 2);
    let close = h.get_by_role_and_label(Role::Button, &format!("Close {title}")).rect().center();
    click_at(&mut h, close, PointerButton::Middle);
    assert_eq!(h.state().close_prompt(), Some(title.as_str()));
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    steps(&mut h, 3);
    assert!(h.state().close_prompt().is_none());
    assert_eq!(h.state().session.docs.len(), 2);
    assert!(h.state().session.docs[0].is_dirty());
    assert_eq!(h.state().session.docs[0].title, title);
}
