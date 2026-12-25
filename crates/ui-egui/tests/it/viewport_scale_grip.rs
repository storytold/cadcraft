//! The scale grip at the centre of a selected layout viewport.

use cadcraft_engine::doc::{EntityKind, Handle, Viewport};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Session, View};
use cadcraft_ui_egui::{CadApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

const LAYOUT_CENTER: Vec2 = Vec2::new(100.0, 50.0);

/// A viewport on Layout1 at 1:50 off the model's origin, selected, with room around it.
fn sheet() -> (Harness<'static, CadApp>, Handle) {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = false;
    app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
    let made = app.run("mview", json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let h = Handle::parse_hex(made["viewports"][0].as_str().unwrap()).unwrap();
    app.run("viewport.set", json!({ "handle": h.hex(), "scale": "1:50", "center": [700, 300] })).unwrap();
    app.run("select", json!({ "handles": [h.hex()] })).unwrap();
    assert!(app.session.state_mut().unwrap().set_view(View { center: LAYOUT_CENTER, height: 250.0, twist: 0.0 }));
    app.canvas.zoom_pending = false;
    let mut ui = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_step_dt(1.0 / 60.0)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    ui.run_steps(3);
    (ui, h)
}

fn viewport(ui: &Harness<'static, CadApp>, h: Handle) -> Viewport {
    match &ui.state().session.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        other => panic!("not a viewport: {}", other.type_name()),
    }
}

fn click(ui: &mut Harness<'static, CadApp>, pos: egui::Pos2) {
    ui.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        ui.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        ui.run_steps(2);
    }
}

fn click_grip(ui: &mut Harness<'static, CadApp>) {
    let at = ui.state().canvas.xf.unwrap().to_screen(LAYOUT_CENTER);
    click(ui, at);
}

/// The list opens at the viewport and a choice sets the scale around the same model point, as one
/// Undo step.
#[test]
fn the_grip_sets_a_listed_scale_around_the_same_centre() {
    let (mut ui, h) = sheet();
    let before = viewport(&ui, h);
    assert!(ui.query_by_label("1:100").is_none(), "no list yet");
    click_grip(&mut ui);
    let row = ui.get_by_label("1:100").rect();
    let on_sheet = ui.state().canvas.xf.unwrap().to_world(row.center());
    assert!(on_sheet.dist(LAYOUT_CENTER) < before.width, "the list opens at the viewport: {on_sheet:?}");
    click(&mut ui, row.center());
    let after = viewport(&ui, h);
    assert!((after.scale() - before.scale() / 2.0).abs() < 1e-12, "{}", after.scale());
    assert_eq!(after.view_center, before.view_center);
    assert!(ui.query_by_label("1:100").is_none(), "a choice closes the list");
    assert_eq!(ui.state().session.selection(), [h], "the viewport stays selected");
    ui.state_mut().session.undo().unwrap();
    assert_eq!(viewport(&ui, h).view_height, before.view_height);
}

/// A locked viewport opens no list and says why.
#[test]
fn a_locked_viewport_says_so() {
    let (mut ui, h) = sheet();
    ui.state_mut().run("viewport.set", json!({ "handle": h.hex(), "locked": true })).unwrap();
    ui.run_steps(2);
    let log = ui.state().session.log.len();
    click_grip(&mut ui);
    assert!(ui.query_by_label("1:100").is_none(), "no list to choose from");
    let said = &ui.state().session.log[log..];
    assert!(said.iter().any(|l| l.contains("locked")), "{said:?}");
}

/// The open list goes when its viewport is locked, when a command starts, when the view
/// moves off the grip and with another drawing,
/// where the same handle can be another viewport.
#[test]
fn an_open_list_closes_when_its_grip_goes() {
    let ways: [fn(&mut CadApp, Handle); 4] = [
        |app, h| drop(app.run("viewport.set", json!({ "handle": h.hex(), "locked": true })).unwrap()),
        |app, _| app.start("line"),
        |app, _| assert!(app.session.state_mut().unwrap().set_view(View { center: Vec2::new(900.0, 50.0), height: 250.0, twist: 0.0 })),
        |app, h| {
            app.run("new", json!({})).unwrap();
            app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
            let made = app.run("mview", json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
            assert_eq!(made["viewports"][0], h.hex(), "the same handle in both drawings");
            app.run("select", json!({ "handles": [h.hex()] })).unwrap();
        },
    ];
    for (i, way) in ways.into_iter().enumerate() {
        let (mut ui, h) = sheet();
        click_grip(&mut ui);
        assert!(ui.query_by_label("1:100").is_some(), "the list is open");
        way(ui.state_mut(), h);
        ui.run_steps(2);
        assert!(ui.query_by_label("1:100").is_none(), "way {i}");
    }
}

/// The middle of a viewport is where people double-click to enter it, and the grip is there.
#[test]
fn a_double_click_on_the_grip_enters_the_viewport() {
    let (mut ui, h) = sheet();
    let at = ui.state().canvas.xf.unwrap().to_screen(LAYOUT_CENTER);
    ui.event(egui::Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        ui.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        ui.run_steps(1);
    }
    ui.run_steps(2);
    assert_eq!(ui.state().session.state().unwrap().active_viewport().map(|(active, _)| active), Some(h));
    assert!(ui.query_by_label("1:100").is_none(), "no list is left open");
}
