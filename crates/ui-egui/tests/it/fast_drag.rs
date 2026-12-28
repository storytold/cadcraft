//! A fast press-drag-release is a selection window (#2092): the button goes down on empty space,
//! the pointer sweeps across the drawing in a few frames and the button comes up while it is still
//! moving. The window closes where the button comes up, although the sweep is over well before the
//! drag delay; a short twitch during a click stays a click, and click-move-click makes a window.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_imperial(), "Fast drag", None);
    session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    session.settings.osmode = 0;
    session.execute("line", &json!({"points": [[20, 50], [40, 50]]})).unwrap();
    session.execute("line", &json!({"points": [[80, 30], [80, 70]]})).unwrap();
    let mut app = CadApp::new(session, Services::default());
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
    h.run_steps(5);
    h
}

fn screen(h: &Harness<'_, CadApp>, p: Vec2) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(p)
}

fn button(h: &mut Harness<'_, CadApp>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
}

/// Press at `down`, sweep to `up` in `frames` frames (60 a second), let go at `up` while still
/// moving, in the frame after the last move.
fn sweep(h: &mut Harness<'_, CadApp>, down: Vec2, up: Vec2, frames: usize) {
    let (d, u) = (screen(h, down), screen(h, up));
    button(h, d, true);
    h.run_steps(1);
    for i in 1..=frames {
        h.event(Event::PointerMoved(d + (u - d) * (i as f32 / frames as f32)));
        h.run_steps(1);
    }
    button(h, u, false);
    h.run_steps(2);
}

fn selected(h: &Harness<'_, CadApp>) -> usize {
    h.state().session.selection().len()
}

/// A window across the vertical line, dragged in 5 frames (about 0.08 s): the window closes where
/// the button comes up and takes the line.
#[test]
fn a_fast_press_drag_release_closes_the_window() {
    let mut h = harness();
    sweep(&mut h, Vec2::new(70.0, 20.0), Vec2::new(90.0, 80.0), 5);
    assert!(h.state().session.pending_window.is_none(), "the window is still waiting for a second click");
    assert_eq!(selected(&h), 1, "the vertical line is in the window");
}

/// The same drag over a single frame: press, one jump, release.
#[test]
fn a_one_frame_press_drag_release_closes_the_window() {
    let mut h = harness();
    sweep(&mut h, Vec2::new(70.0, 20.0), Vec2::new(90.0, 80.0), 1);
    assert!(h.state().session.pending_window.is_none(), "the window is still waiting for a second click");
    assert_eq!(selected(&h), 1, "the vertical line is in the window");
}

/// A click made while the mouse moves drifts a few points while the button is down: it stays a
/// click (#1001) and opens a window that waits for its second corner.
#[test]
fn a_short_twitch_during_a_click_stays_a_click() {
    let mut h = harness();
    // About 20 x 40 points in 4 frames.
    sweep(&mut h, Vec2::new(70.0, 20.0), Vec2::new(72.0, 24.0), 4);
    assert!(h.state().session.pending_window.is_some(), "the click opened a window");
    assert_eq!(selected(&h), 0);
}

/// Click, move fast, click: both corners count where the button went down and the window takes the
/// line (#1001, #2092).
#[test]
fn click_move_click_still_makes_a_window() {
    let mut h = harness();
    sweep(&mut h, Vec2::new(70.0, 20.0), Vec2::new(71.0, 21.0), 2);
    assert!(h.state().session.pending_window.is_some(), "the first click opened a window");
    // The pointer crosses the drawing in two frames with the button up, then the second click.
    let (from, to) = (screen(&h, Vec2::new(71.0, 21.0)), screen(&h, Vec2::new(90.0, 80.0)));
    for i in 1..=2 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 2.0)));
        h.run_steps(1);
    }
    sweep(&mut h, Vec2::new(90.0, 80.0), Vec2::new(91.0, 81.0), 2);
    assert!(h.state().session.pending_window.is_none(), "the second click closed it");
    assert_eq!(selected(&h), 1, "the vertical line is in the window");
}
