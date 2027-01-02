//! Press-first clicks (#1001): a click on the canvas counts when the primary button goes down, at
//! the spot where it went down, however fast the mouse is moving. Where the pointer goes while the
//! button is held only decides whether the press also becomes a drag:
//!
//! - holding still, or staying within the press tolerance, never makes a drag;
//! - once the pointer leaves the tolerance a timer starts; a button still down [`DRAG_DELAY`]
//!   later is a drag (a selection window the press opened closes where the button comes up);
//! - returning within the selection-window tolerance resets the timer; a button that comes up
//!   there or before the delay was a click (the window waits for the next press);
//! - a button that comes up [`SWEEP_DISTANCE`] or more from the press was a drag however soon: a
//!   fast sweep is over before the timer runs out (#2092).
//!
//! The timer starts on leaving the tolerance, not on the press: pressing, holding still and then
//! moving a short way and letting go quickly is still a click, as in AutoCAD.
//! A click made while the mouse moves fast enough to end [`SWEEP_DISTANCE`] away is a drag.
//!
//! A press on a grip with no command running ([`Press::on_grip`]) is the exception: the grip is
//! clicked when the button comes up within [`TOLERANCE`] of the press, however long it was held
//! (#2813), and a drag from it does nothing.

use cadcraft_engine::PendingWindow;
use egui::{Modifiers, Pos2};

/// How far (points) the pointer may wander from the press before the timer starts.
pub(crate) const TOLERANCE: f32 = 6.0;
/// Extra room to click the first corner of a window without committing it by accident.
const WINDOW_TOLERANCE: f32 = 12.0;
/// How long (seconds) the button must stay down outside the tolerance for the press to be a drag.
pub(crate) const DRAG_DELAY: f64 = 0.25;
/// How far (points) from the press the button may come up for the press to be a drag whatever
/// the time held (#2092). A fast sweep across the drawing is over before [`DRAG_DELAY`] runs out;
/// a click made while the mouse moves drifts less (the moving clicks the tests make that open or
/// close a window end 15 to 45 points from the press), so a release this far away was a drag.
pub(crate) const SWEEP_DISTANCE: f32 = 150.0;
/// How far (points) from the press a click may end and still clear the selection (PICKDESELECT):
/// more than a click made while the mouse moves drifts, less than a window drawn in a hurry.
const CLEAR_DISTANCE: f32 = 50.0;

/// A primary-button press being held.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Press {
    origin: Pos2,
    /// When the pointer went outside the press tolerance (seconds).
    left_at: Option<f64>,
    /// The press opened a selection window (set its first corner).
    pub(crate) opened_window: bool,
    /// The selection window this press opened, so its release cannot complete or clear a
    /// different window opened after the first one was cancelled or replaced.
    window: Option<PendingWindow>,
    /// The press went down on a grip with no command running, with these modifiers: it is a click
    /// on the grip if the button comes up near it ([`Self::grip_click`]).
    on_grip: Option<Modifiers>,
    /// A held Shift+left press, with the modifiers of the press and whether a command was
    /// prompting then: on release it is a Shift click unless it was a drag
    /// ([`Self::shift_press`]).
    shift_click: Option<(Modifiers, bool)>,
}

impl Press {
    pub(crate) fn new(origin: Pos2, opened_window: bool) -> Self {
        Self { origin, left_at: None, opened_window, window: None, on_grip: None, shift_click: None }
    }

    /// For a press that opened a window and came up at `pos` as a click: whether that is a click on
    /// the spot, which may clear the selection (PICKDESELECT).
    pub(crate) fn may_clear(&self, pos: Pos2) -> bool {
        self.opened_window && pos.distance(self.origin) <= CLEAR_DISTANCE
    }

    /// A press on a grip with no command running, acted on when the button comes up.
    pub(crate) fn on_grip(origin: Pos2, modifiers: Modifiers) -> Self {
        Self { origin, left_at: None, opened_window: false, window: None, on_grip: Some(modifiers), shift_click: None }
    }

    /// A Shift+left press, held until the button comes up: a drag (the Shift+drag Zoom Window, or
    /// one that did not become it) drops it, and otherwise the release is a Shift click at the
    /// press point with the modifiers of the press.
    pub(crate) fn shift_click(origin: Pos2, modifiers: Modifiers, prompting: bool) -> Self {
        Self { origin, left_at: None, opened_window: false, window: None, on_grip: None, shift_click: Some((modifiers, prompting)) }
    }

    /// Where the primary button went down.
    pub(crate) fn origin(&self) -> Pos2 {
        self.origin
    }

    /// The modifiers of a held Shift press and whether a command was prompting when it went down,
    /// when it is one.
    pub(crate) fn shift_press(&self) -> Option<(Modifiers, bool)> {
        self.shift_click
    }

    /// For a press on a grip ([`Self::on_grip`]) whose button came up at `pos`: `Some` (where it
    /// went down, the modifiers then) when that is a click on the grip, within [`TOLERANCE`] of the
    /// press however long the button was held; `None` for a drag from it or a press elsewhere.
    pub(crate) fn grip_click(&self, pos: Pos2) -> Option<(Pos2, Modifiers)> {
        let modifiers = self.on_grip?;
        (pos.distance(self.origin) <= TOLERANCE).then_some((self.origin, modifiers))
    }

    /// Whether the press went down on a grip ([`Self::on_grip`]).
    pub(crate) fn is_on_grip(&self) -> bool {
        self.on_grip.is_some()
    }

    /// Remember the selection window this press opened.
    pub(crate) fn remember_window(&mut self, window: PendingWindow) {
        self.window = Some(window);
    }

    /// The window this press opened has been cancelled: its release must not complete or clear
    /// a window opened since.
    pub(crate) fn retire_window(&mut self) {
        self.opened_window = false;
        self.window = None;
    }

    /// Whether `current` is still the selection window this press opened.
    pub(crate) fn owns_window(&self, current: Option<PendingWindow>) -> bool {
        self.opened_window && self.window.is_some() && self.window == current
    }

    /// The pointer is at `pos` at time `now`.
    pub(crate) fn moved(&mut self, pos: Pos2, now: f64) {
        let tolerance = if self.opened_window { WINDOW_TOLERANCE } else { TOLERANCE };
        if pos.distance(self.origin) > tolerance {
            self.left_at.get_or_insert(now);
        } else if self.opened_window {
            self.left_at = None;
        }
    }

    /// Whether the button coming up at `pos` at time `now` ends a drag rather than a click: the
    /// pointer has been outside the tolerance for [`DRAG_DELAY`], or it is [`SWEEP_DISTANCE`] or
    /// more from the press.
    pub(crate) fn released_as_drag(&mut self, pos: Pos2, now: f64) -> bool {
        self.moved(pos, now);
        self.left_at.is_some_and(|t| now - t >= DRAG_DELAY) || pos.distance(self.origin) >= SWEEP_DISTANCE
    }
}

/// A primary-button event of the frame, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Down(Pos2, Modifiers),
    Move(Pos2),
    Up(Pos2),
}

/// The primary-button presses, pointer moves and releases among a frame's events, in order. A slow
/// frame can hold several clicks; each press is its own step (#815).
pub(crate) fn steps(events: &[egui::Event]) -> Vec<Step> {
    events
        .iter()
        .filter_map(|e| match *e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers } => Some(Step::Down(pos, modifiers)),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(Step::Up(pos)),
            egui::Event::PointerMoved(pos) => Some(Step::Move(pos)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn staying_within_the_tolerance_is_a_click_however_long_the_button_is_held() {
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(104.0, 103.0), 0.5);
        assert!(!p.released_as_drag(pos2(105.0, 100.0), 5.0));
    }

    #[test]
    fn letting_go_soon_after_leaving_the_tolerance_is_a_click() {
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(115.0, 100.0), 1.0);
        assert!(!p.released_as_drag(pos2(130.0, 100.0), 1.0 + DRAG_DELAY / 2.0));
    }

    #[test]
    fn holding_still_then_moving_and_letting_go_quickly_is_a_click() {
        // The timer starts when the pointer leaves the tolerance, not when the button goes down.
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(101.0, 100.0), 2.0);
        assert!(!p.released_as_drag(pos2(140.0, 100.0), 2.05));
    }

    #[test]
    fn a_button_still_down_after_the_delay_is_a_drag() {
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(115.0, 100.0), 1.0);
        p.moved(pos2(200.0, 150.0), 1.1);
        assert!(p.released_as_drag(pos2(250.0, 160.0), 1.0 + DRAG_DELAY));
    }

    #[test]
    fn a_fast_sweep_far_from_the_press_is_a_drag_before_the_delay() {
        // 1 frame, and 5 frames: both well under DRAG_DELAY.
        let mut p = Press::new(pos2(100.0, 100.0), true);
        assert!(p.released_as_drag(pos2(100.0 + SWEEP_DISTANCE, 100.0), 1.0));
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(150.0, 150.0), 1.0);
        assert!(p.released_as_drag(pos2(400.0, 300.0), 1.0 + 5.0 / 60.0));
    }

    #[test]
    fn a_release_just_inside_the_sweep_distance_is_still_a_click() {
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.moved(pos2(150.0, 100.0), 1.0);
        assert!(!p.released_as_drag(pos2(100.0 + SWEEP_DISTANCE - 1.0, 100.0), 1.05));
    }

    #[test]
    fn a_press_owns_only_the_window_it_opened() {
        use cadcraft_geom::Vec2;
        let first = PendingWindow { id: 1, corner: Vec2::ZERO, during_command: false };
        let later = PendingWindow { id: 2, corner: Vec2::ZERO, during_command: false };
        let mut p = Press::new(pos2(100.0, 100.0), true);
        p.remember_window(first);
        assert!(p.owns_window(Some(first)), "the press still owns its unchanged window");
        assert!(!p.owns_window(Some(later)), "a later window at the same corner is a different one");
        assert!(!p.owns_window(None), "a cancelled window is not owned");
        p.retire_window();
        assert!(!p.opened_window && !p.owns_window(Some(first)), "a retired press owns nothing");
    }

    #[test]
    fn a_grip_press_is_a_click_where_it_went_down_only_when_let_go_near_it() {
        let p = Press::on_grip(pos2(100.0, 100.0), Modifiers::SHIFT);
        assert!(p.is_on_grip());
        assert_eq!(p.grip_click(pos2(103.0, 104.0)), Some((pos2(100.0, 100.0), Modifiers::SHIFT)));
        assert_eq!(p.grip_click(pos2(120.0, 100.0)), None, "a drag from the grip is no click");
        let elsewhere = Press::new(pos2(100.0, 100.0), false);
        assert!(!elsewhere.is_on_grip());
        assert_eq!(elsewhere.grip_click(pos2(100.0, 100.0)), None);
    }

    #[test]
    fn steps_keep_every_press_of_a_slow_frame_in_order() {
        let at = |x| pos2(x, 10.0);
        let button =
            |x, pressed| egui::Event::PointerButton { pos: at(x), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let events = vec![
            egui::Event::PointerMoved(at(1.0)),
            button(1.0, true),
            button(1.0, false),
            egui::Event::PointerButton { pos: at(2.0), button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
            button(3.0, true),
            button(3.0, false),
        ];
        assert_eq!(
            steps(&events),
            vec![
                Step::Move(at(1.0)),
                Step::Down(at(1.0), Modifiers::NONE),
                Step::Up(at(1.0)),
                Step::Down(at(3.0), Modifiers::NONE),
                Step::Up(at(3.0))
            ]
        );
    }
}
