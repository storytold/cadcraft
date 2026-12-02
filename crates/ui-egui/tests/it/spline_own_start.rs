//! The start of the spline being drawn is an Endpoint snap at the pointer: the running snap, a
//! typed one-pick override, and while Tab cycles the snaps (#3407).

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::snap::mode;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

/// The app drawing a spline through three points, the running object snaps `osmode`.
fn drawing_a_spline(osmode: u32) -> Harness<'static, CadApp> {
    let mut session = Session::new();
    session.execute("view.set", &json!({ "center": [5, 0], "height": 30 })).unwrap();
    session.settings.osmode = osmode;
    session.cmdline("spline 0,0 10,0 10,5").unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// Moves the pointer a few pixels off the spline's first point.
fn hover_start(h: &mut Harness<'_, CadApp>) -> Pos2 {
    let pos = h.state().canvas.xf.unwrap().to_screen(Vec2::ZERO) + vec2(3.0, 2.0);
    h.event(Event::PointerMoved(pos));
    h.run_steps(3);
    pos
}

fn snapped(h: &Harness<'_, CadApp>) -> Option<(u32, Vec2)> {
    h.state().canvas.snap.map(|hit| (hit.mode, hit.point))
}

const START: Option<(u32, Vec2)> = Some((mode::END, Vec2::ZERO));

#[test]
fn a_click_at_the_start_lands_on_it() {
    let mut h = drawing_a_spline(mode::END);
    let pos = hover_start(&mut h);
    assert_eq!(snapped(&h), START);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let s = &mut h.state_mut().session;
    s.cmdline("").unwrap();
    let Some(EntityKind::Spline(sp)) = s.doc().unwrap().model.iter().last().map(|e| e.kind.clone()) else { panic!("no spline") };
    assert_eq!((sp.fit.len(), sp.fit.first(), sp.fit.last()), (4, Some(&Vec2::ZERO), Some(&Vec2::ZERO)));
}

#[test]
fn a_typed_override_finds_the_start_and_non_leaves_it() {
    let mut h = drawing_a_spline(0);
    hover_start(&mut h);
    assert_eq!(snapped(&h), None, "no running object snap");
    h.state_mut().session.cmdline("end").unwrap();
    hover_start(&mut h);
    assert_eq!(snapped(&h), START);
    h.state_mut().session.cmdline("non").unwrap();
    hover_start(&mut h);
    assert_eq!(snapped(&h), None);
}

#[test]
fn tab_with_no_other_snap_keeps_the_start() {
    let mut h = drawing_a_spline(mode::END);
    hover_start(&mut h);
    h.state_mut().canvas.snap_tab = true;
    hover_start(&mut h);
    assert_eq!(snapped(&h), START);
}
