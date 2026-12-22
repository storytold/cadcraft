//! The desktop wheel over the canvas while a LISP routine owns the drawing (#1917). An unlocked
//! MSPACE viewport keeps the view in its entity, so a wheel zoom there writes the drawing, and
//! that write would join the routine's undo step: the notch must leave the viewport where it is
//! until the routine ends, while the routine keeps running.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
use egui_kittest::Harness;
use serde_json::json;

/// A routine that draws, gives the interface a frame and draws again: it owns the drawing across
/// the frame, which is when the wheel turns.
const YIELDING: &str = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
    (setq i 0) (while (< i 2000000) (setq i (1+ i)))
    (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;

/// A layout with one unlocked viewport, which MSPACE makes active: the view is the drawing's.
fn harness() -> Harness<'static, CadApp> {
    let mut session = Session::new();
    session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = session.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    session.execute("mspace", &json!({ "handle": r["viewports"][0].clone() })).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// The view the active viewport keeps in its entity.
fn viewport_view(h: &Harness<'_, CadApp>) -> (cadcraft_engine::geom::Vec2, f64) {
    let (_, vp) = h.state().session.state().unwrap().active_viewport().expect("an active viewport");
    (vp.view_center, vp.view_height)
}

/// One wheel notch over the middle of the drawing area, in the frame it arrives.
fn notch(h: &mut Harness<'_, CadApp>) {
    let over = h.state().canvas.rect.unwrap().center();
    h.event(Event::PointerMoved(over));
    h.run_steps(1);
    h.event(Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(1);
}

#[test]
fn a_wheel_notch_leaves_the_viewport_alone_while_a_routine_owns_the_drawing() {
    let mut h = harness();
    assert!(h.state().session.view_writes_drawing(), "the viewport is unlocked");
    // The hover is known before the routine starts, so its first frame is the wheel's.
    let over = h.state().canvas.rect.unwrap().center();
    h.event(Event::PointerMoved(over));
    h.run_steps(2);
    let before = viewport_view(&h);
    h.state_mut().session.cmdline(YIELDING).unwrap();
    assert!(h.state().session.lisp_busy(), "the routine gave the interface a frame");
    notch(&mut h);
    assert_eq!(viewport_view(&h), before, "the wheel wrote the viewport under the routine");
    assert!(h.state().session.lisp_busy(), "the wheel stopped or settled the routine");
    // The same notch zooms the viewport once the routine ends.
    for _ in 0..100 {
        if !h.state().session.lisp_running() {
            break;
        }
        h.run_steps(1);
    }
    assert!(!h.state().session.lisp_running(), "the routine ended");
    notch(&mut h);
    assert!(viewport_view(&h).1 < before.1, "the wheel zoomed the viewport once the routine ended");
}
