//! A click on an object selects it, however long the frames around it take (#2813).
//!
//! egui calls a press that lasts longer than `max_click_duration` (0.8 s) a drag, and it times the
//! press by frames. On a large drawing that draws slowly, an ordinary click can come down in one
//! frame and up in the next, more than 0.8 s later. The canvas took that "drag" for a press-and-drag
//! selection window that never left the click, a window of no size, and nothing was selected; when
//! no frame ran while the button was down, egui reported nothing at all.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, Handle, Space};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

/// Seconds each harness step advances egui's clock: two steps between press and release make a
/// press longer than egui's 0.8 s click limit.
const STEP: f32 = 0.5;

/// A drawing with one line from (10, 10) to (30, 10), no object snaps, nothing selected; each frame
/// advances egui's clock by [`STEP`].
fn harness() -> (Harness<'static, CadApp>, Handle) {
    harness_stepping(STEP)
}

/// [`harness`] with each frame advancing egui's clock by `step` seconds.
fn harness_stepping(step: f32) -> (Harness<'static, CadApp>, Handle) {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_imperial(), "Slow clicks", None);
    session.execute("view.set", &json!({"center": [50, 50], "height": 100})).unwrap();
    session.settings.osmode = 0;
    session.execute("line", &json!({"points": [[10, 10], [30, 10]]})).unwrap();
    let line = session.doc().unwrap().space(&Space::Model).unwrap().iter().next().unwrap().handle;
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(step)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    (h, line)
}

fn screen(h: &Harness<'_, CadApp>, p: Vec2) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(p)
}

fn button(h: &mut Harness<'_, CadApp>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
}

/// Press at `down`, let `frames` slow frames pass, release at `up`.
fn slow_click(h: &mut Harness<'_, CadApp>, down: Pos2, up: Pos2, frames: usize) {
    button(h, down, true);
    h.run_steps(frames);
    button(h, up, false);
    h.run_steps(2);
}

#[test]
fn a_click_spanning_slow_frames_selects_the_object() {
    let (mut h, line) = harness();
    let at = screen(&h, Vec2::new(20.0, 10.0));
    slow_click(&mut h, at, at, 2);
    assert_eq!(h.state().session.selection(), vec![line]);
    assert!(h.state().session.pending_window.is_none(), "no window is left open");
}

/// The slowest case: the frame the button went down in took a second, and the next frame already
/// has it up. No frame ran with the button down, so egui reports neither a click nor a drag.
#[test]
fn a_click_across_one_slow_frame_selects_the_object() {
    let (mut h, line) = harness_stepping(1.0);
    let at = screen(&h, Vec2::new(20.0, 10.0));
    slow_click(&mut h, at, at, 1);
    assert_eq!(h.state().session.selection(), vec![line]);
}

/// A slow click on a grip of a selected object makes it hot, as a quick one does.
#[test]
fn a_slow_click_on_a_grip_starts_a_grip_edit() {
    let (mut h, line) = harness();
    h.state_mut().session.set_selection(vec![line]);
    h.run_steps(2);
    let grip = screen(&h, Vec2::new(30.0, 10.0));
    slow_click(&mut h, grip, grip, 2);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("grip"));
}

/// The hand drifts a pixel or two while the button is down: still a click.
#[test]
fn a_slow_click_that_drifts_within_the_click_distance_selects_the_object() {
    let (mut h, line) = harness();
    let at = screen(&h, Vec2::new(20.0, 10.0));
    slow_click(&mut h, at, at + vec2(2.0, 1.0), 2);
    assert_eq!(h.state().session.selection(), vec![line]);
}

/// In empty space a slow click does what a quick one does there: it starts a click-click window.
#[test]
fn a_slow_click_in_empty_space_starts_a_window_as_a_click_does() {
    let (mut h, _) = harness();
    let at = screen(&h, Vec2::new(20.0, 40.0));
    slow_click(&mut h, at, at, 2);
    assert!(h.state().session.selection().is_empty());
    let corner = h.state().session.pending_window.map(|w| w.corner);
    assert!(corner.is_some_and(|c| c.near(Vec2::new(20.0, 40.0), 0.5)), "{corner:?}");
}

/// A real slow-frame drag follows the Lasso checkbox: a straight lasso encloses nothing,
/// while unticking it keeps the original rectangular-window selection.
#[test]
fn a_slow_press_drag_follows_the_lasso_checkbox() {
    for lasso in [true, false] {
        let (mut h, line) = harness();
        super::lasso_options::set_lasso(&mut h, lasso);
        let (from, to) = (screen(&h, Vec2::new(5.0, 15.0)), screen(&h, Vec2::new(35.0, 5.0)));
        button(&mut h, from, true);
        h.run_steps(1);
        h.event(Event::PointerMoved(from + (to - from) / 2.0));
        h.run_steps(2);
        button(&mut h, to, false);
        h.run_steps(2);
        let expected = if lasso { Vec::new() } else { vec![line] };
        assert_eq!(h.state().session.selection(), expected);
        assert!(h.state().session.pending_window.is_none());
    }
}

/// While a command asks for objects, a slow click on one picks it.
#[test]
fn a_slow_click_picks_at_select_objects() {
    let (mut h, line) = harness();
    h.state_mut().start("erase");
    h.run_steps(2);
    let at = screen(&h, Vec2::new(20.0, 10.0));
    slow_click(&mut h, at, at, 2);
    h.state_mut().session.input(cadcraft_engine::Input::Enter).unwrap();
    h.run_steps(2);
    let d = h.state().session.doc().unwrap();
    assert!(d.entity(line).is_none(), "the line was picked and erased");
}

/// At a point prompt, a click across one slow frame places one point. This already worked (a drag
/// that stops at a point prompt counts as a click, #815). The test keeps it so, and shows the click
/// isn't counted twice (CIRCLE would take the second as the radius).
#[test]
fn a_click_across_one_slow_frame_places_a_point() {
    let (mut h, _) = harness_stepping(1.0);
    h.state_mut().start("circle");
    h.run_steps(1);
    let prompt = |h: &Harness<'_, CadApp>| h.state().session.current_prompt().map(|p| p.message).unwrap_or_default();
    let center_prompt = prompt(&h);
    let at = screen(&h, Vec2::new(60.0, 60.0));
    slow_click(&mut h, at, at, 1);
    let next = prompt(&h);
    assert_ne!(next, center_prompt, "the center was taken");
    assert!(next.to_ascii_lowercase().starts_with("specify radius"), "{next}");
}
