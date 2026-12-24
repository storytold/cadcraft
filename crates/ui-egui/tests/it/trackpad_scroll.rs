//! What a scroll over the drawing does: a mouse wheel zooms, also one its driver smooths, and
//! fingers on a trackpad pan, or zoom with ⇧ for panning when Options say so.
//!
//! The zoom modifier here is `COMMAND`, not `CTRL`: only macOS names a scroll's source, and on Linux
//! craft-ui turns a Ctrl scroll by points into a pinch, so the scroll itself would not arrive.

use cadcraft_engine::{Session, View};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Modifiers, MouseWheelSource as Source, TouchPhase as Phase, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    let over = h.state().canvas.rect.unwrap().center();
    h.hover_at(over);
    h.run_steps(3);
    h
}

/// One scroll event by points; how the view changed: the zoom (above 1 is in) and the pan.
fn scroll(h: &mut Harness<'_, CadApp>, source: Source, phase: Phase, delta: Vec2, modifiers: Modifiers) -> (f64, (f64, f64)) {
    let view = |h: &Harness<'_, CadApp>| -> View { h.state().session.state().unwrap().view() };
    let before = view(h);
    h.input_mut().events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase, source, modifiers });
    h.step();
    let after = view(h);
    let change = (before.height / after.height, (after.center.x - before.center.x, after.center.y - before.center.y));
    let at = h.ctx.input(|i| i.pointer.hover_pos()).unwrap();
    let shown: Vec<_> = h.ctx.memory(|m| m.layer_ids().filter(|l| m.areas().is_visible(l)).collect());
    // Shown only when the test fails.
    println!(
        "{source:?} {phase:?} {delta:?} {modifiers:?}: zoom and pan {change:?}, egui's zoom {}, pointer {at:?} on {:?}, drawing {:?}, layers {shown:?}, trackpad zooms {}, time {}, pass {}",
        h.ctx.input(|i| i.zoom_delta()),
        h.ctx.layer_id_at(at),
        h.state().canvas.rect,
        h.state().options.trackpad_zooms,
        h.ctx.input(|i| i.time),
        h.ctx.cumulative_pass_nr()
    );
    // The drawing hides the system cursor while it has the pointer. Without it a scroll does
    // nothing, which would pass for one that rightly does not pan.
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::None, "the drawing has the pointer");
    change
}

const STILL: (f64, f64) = (0.0, 0.0);

/// egui zooms with a scroll until it ends, also after Ctrl is let go. The wheel's own zoom must not
/// come on top.
#[test]
fn a_wheel_zooms_once_when_ctrl_is_let_go_during_the_scroll() {
    let mut h = harness();
    let [held, let_go] = [Modifiers::COMMAND, Modifiers::NONE].map(|last| {
        for phase in [Phase::Start, Phase::Move] {
            let (unit, delta) = (egui::MouseWheelUnit::Point, vec2(0.0, 20.0));
            h.input_mut().events.push(egui::Event::MouseWheel { unit, delta, phase, source: Source::Wheel, modifiers: Modifiers::COMMAND });
        }
        scroll(&mut h, Source::Wheel, Phase::Move, vec2(0.0, 20.0), last).0
    });
    assert!(held > 1.0);
    assert!((let_go - held).abs() < 1e-6, "{let_go} and {held}");
}

#[test]
fn a_wheel_that_scrolls_by_points_zooms_and_fingers_pan() {
    let mut h = harness();
    assert!(scroll(&mut h, Source::Wheel, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE).0 > 1.0);
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::NONE);
    let (zoom, pan) = scroll(&mut h, Source::Trackpad, Phase::Move, vec2(20.0, 20.0), Modifiers::NONE);
    assert_eq!(zoom, 1.0);
    assert!(pan.0 < 0.0 && pan.1 > 0.0, "the drawing follows the fingers: {pan:?}");
}

#[test]
fn fingers_zoom_when_options_say_so_and_pan_with_shift() {
    let mut h = harness();
    h.state_mut().run("options", json!({ "trackpadZooms": true })).unwrap();
    let saved = h.state().profile_json();
    h = harness();
    h.state_mut().load_profile(&saved);

    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::NONE);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE).0 > 1.0);
    scroll(&mut h, Source::Trackpad, Phase::End, Vec2::ZERO, Modifiers::NONE);
    let after = scroll(&mut h, Source::Momentum, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE);
    assert_eq!(after, (1.0, STILL), "the zoom stops with the fingers");

    // Shift pans both ways, also after it is let go, until the fingers scroll again.
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::SHIFT);
    for (source, modifiers) in [(Source::Trackpad, Modifiers::SHIFT), (Source::Trackpad, Modifiers::NONE), (Source::Momentum, Modifiers::NONE)] {
        let (zoom, pan) = scroll(&mut h, source, Phase::Move, vec2(20.0, 20.0), modifiers);
        assert_eq!(zoom, 1.0, "{source:?}");
        assert!(pan.0 < 0.0 && pan.1 > 0.0, "{source:?}: {pan:?}");
    }
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::NONE);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE).0 > 1.0);

    // Shift ends with its scroll, also when the next one starts while the drawing is not shown.
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::SHIFT);
    h.state_mut().ui.start_tab = true;
    let (unit, delta) = (egui::MouseWheelUnit::Point, Vec2::ZERO);
    h.input_mut().events.push(egui::Event::MouseWheel { unit, delta, phase: Phase::Start, source: Source::Trackpad, modifiers: Modifiers::NONE });
    h.step();
    h.state_mut().ui.start_tab = false;
    h.run_steps(3);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE).0 > 1.0);

    // Ctrl zooms like a pinch until the fingers lift: no pan with it, also after Ctrl is let go.
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, both);
    for modifiers in [both, Modifiers::SHIFT] {
        let (_, pan) = scroll(&mut h, Source::Trackpad, Phase::Move, vec2(20.0, 20.0), modifiers);
        assert!(pan.0.abs() < 1e-3 && pan.1.abs() < 1e-3, "{modifiers:?}: {pan:?}");
    }

    // Fingers that rest long enough for egui to forget Ctrl go on zooming.
    h.run_steps(8);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::COMMAND).0 >= 1.0);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), Modifiers::COMMAND).0 > 1.0);
    h.run_steps(8);
    assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), Modifiers::NONE).0 > 1.0);

    // Letting go of Ctrl does not stop the zoom without animation effects either.
    h.state_mut().run("options", json!({ "animations": "off" })).unwrap();
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, Modifiers::COMMAND);
    for modifiers in [Modifiers::COMMAND, Modifiers::NONE] {
        assert!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(0.0, 20.0), modifiers).0 > 1.0, "{modifiers:?}");
    }
    // A diagonal Ctrl scroll whose directions cancel out zooms by nothing; it does not pan instead.
    scroll(&mut h, Source::Trackpad, Phase::Start, Vec2::ZERO, both);
    assert_eq!(scroll(&mut h, Source::Trackpad, Phase::Move, vec2(20.0, -20.0), both), (1.0, STILL));
}
