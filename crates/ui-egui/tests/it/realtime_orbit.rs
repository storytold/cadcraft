//! Typed 3DORBIT: a left-button drag turns the view, and selects nothing.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

#[test]
fn a_drag_in_realtime_orbit_turns_the_view() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("line", json!({ "points": [[0, 0], [100, 50]] })).unwrap();
    app.session.execute("view.set", &json!({ "center": [50, 25], "height": 120 })).unwrap();
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h.state_mut().session.cmdline("3dorbit").unwrap();
    h.run_steps(2);
    assert!(h.state().session.realtime_orbit_active());
    let from = h.state().canvas.xf.unwrap().rect.center() + vec2(-200.0, 150.0);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=20 {
        h.event(Event::PointerMoved(from + vec2(6.0, -4.0) * i as f32));
        h.run_steps(1);
    }
    let to = from + vec2(120.0, -80.0);
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let v = h.state().session.state().unwrap().view();
    assert!(!v.is_plan(), "the drag turned the view: {:?}", v.dir);
    assert!(h.state().session.selection().is_empty() && h.state().session.pending_window.is_none());
    assert!(h.state().session.realtime_orbit_active(), "still orbiting until Enter");
}
