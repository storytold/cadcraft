//! A virtual mouse for touch screens.
//!
//! A touch on the drawing canvas never points where the finger is: the canvas keeps a crosshair,
//! and touches drive it like a trackpad.
//!
//! - one-finger drag moves the crosshair by the finger's motion, with no button;
//! - the other finger gestures ([`Gesture`]) act at the crosshair. [`bindings`] is the one place
//!   that says which does what: a tap clicks, a double tap double-clicks, a double tap held drags
//!   with the button down, a long press is a held right-click (the menu) and a two-finger tap a
//!   quick one. The app acts on those as on a mouse's, by the right-click options;
//! - two or more fingers pinch and pan (those read the touch events themselves), with no buttons
//!   until every finger has lifted;
//! - the crosshair stays where it is when the finger lifts.
//!
//! To change what a gesture does, edit its line in [`bindings`]; to add a gesture, add a
//! [`Gesture`] and call [`TouchMouse::act`] where it is recognised; to add something for gestures to
//! do, add an [`Action`].
//!
//! Each touch sequence belongs to what its first finger lands on ([`Target`]): a control in the
//! foreground of the drawing (the ViewCube, a menu, a panel) gets the finger itself, as a press
//! where it is; with a menu open, a touch on the drawing closes the menu and does not click. With
//! no drawing on screen (the Start page) there is no virtual mouse at all.
//!
//! The web backend turns a touch into three streams: [`Event::Touch`], pointer events it
//! synthesizes from the touch events in the same callback (press on start, move, release and
//! gone on end, at the finger), and the browser's own pointer events for the touch (`pointerdown`,
//! `pointerup`), each delivered alone in a frame of its own, plus any mouse events the browser
//! emulates after the touch. [`NativeGate`] decides which browser events reach the backend at
//! all: the browser's pointer events for touches, a stylus's touch events (a stylus points where
//! it is, through its own pointer events), and emulated mouse events right after a touch, do
//! not. [`TouchMouse::filter`] then drops the synthesized pointer events of canvas touch
//! sequences, drops lone pointer events that arrive during or just after one, and appends its
//! own pointer events at the crosshair instead.
//!
//! The native backend ([`TouchMouse::native`]) makes only the first two streams, and its pointer
//! events follow their touch event instead of preceding it, at the same position. Any other
//! pointer event there is a real mouse's, and the crosshair follows it over the canvas.
//!
//! Touch sequences that start off the canvas and mouse input pass through unchanged.

use std::collections::VecDeque;

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, TouchId, TouchPhase, Vec2};

/// A finger that moves no further than this (points) can still be a tap.
pub const SLOP: f32 = 10.0;
/// A tap lasts less than this (seconds); the second touch of a double tap held this long
/// presses.
pub const TAP_TIME: f64 = 0.25;
/// A touch starting within this long after a tap (seconds) continues a double tap.
pub const DOUBLE_TIME: f64 = 0.3;
/// A one-finger touch moves nothing before this long (seconds), so a second finger landing a
/// little late still makes a gesture with nothing to undo.
pub const SETTLE_TIME: f64 = 0.08;
/// A finger held still this long (seconds) is a long press.
pub const LONG_PRESS_TIME: f64 = 0.5;
/// Lone pointer events this soon after a canvas touch sequence ends (seconds) belong to it.
pub const QUIET_TIME: f64 = 0.5;
/// Mouse events this soon after a touch event (seconds) are the browser's emulation of it.
pub const COMPAT_TIME: f64 = 1.0;

/// A browser event on the canvas, as [`NativeGate`] sorts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomEvent {
    /// `touchstart`, `touchmove`, `touchend`, `touchcancel`.
    Touch,
    /// A touch event whose changed touches all come from a stylus (`touchType` `"stylus"`).
    StylusTouch,
    /// `pointerdown`, `pointerup`, `pointermove`, `pointercancel`; `touch` when the pointer is a
    /// finger.
    Pointer { touch: bool },
    /// The same events for a pen.
    Pen,
    /// `mousedown`, `mouseup`, `mousemove`, `mouseleave`, `click`.
    Mouse,
}

/// Which browser events on the canvas reach the web backend. Fingers reach it as touch events
/// only: the browser's pointer events for a finger, and mouse events it emulates after a touch,
/// are stopped. A stylus reaches it as pointer events only: its touch events are stopped.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeGate {
    last_touch: Option<f64>,
    /// The last pointer event for a finger or a pen was a pen's. A browser sends each touch event
    /// right after the pointer event it belongs to, so the touch events that follow are the pen's.
    pen: bool,
}

impl NativeGate {
    /// Whether the event `e` at time `now` (seconds) reaches the backend.
    pub fn admit(&mut self, e: DomEvent, now: f64) -> bool {
        match e {
            DomEvent::Pen => {
                self.pen = true;
                true
            }
            DomEvent::Touch if self.pen => false,
            DomEvent::Touch => {
                self.last_touch = Some(now);
                true
            }
            DomEvent::Pointer { touch: true } => {
                self.pen = false;
                self.last_touch = Some(now);
                false
            }
            DomEvent::StylusTouch => false,
            DomEvent::Pointer { touch: false } => true,
            DomEvent::Mouse => self.last_touch.is_none_or(|t| now - t > COMPAT_TIME),
        }
    }
}

/// What a touch lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The drawing: the touch drives the virtual mouse.
    Canvas,
    /// The drawing, while a menu is open: the touch closes the menu ([`TouchMouse::take_dismissed`])
    /// and drives the virtual mouse, but its tap does not click.
    Dismiss,
    /// A control in the foreground, or anything off the canvas: the touch is its own press there.
    Foreground,
}

/// Where the backend puts the pointer events it makes from a touch event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Backend {
    /// Before the touch event.
    #[default]
    Web,
    /// After it, at its position.
    Native,
}

/// Whose position egui's pointer has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pointer {
    /// Nobody's: the crosshair is not on screen.
    #[default]
    Gone,
    Mouse,
    Touch,
}

/// What fingers on the drawing can do, besides moving the crosshair, pinching and panning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// Acts once the double-tap window has passed.
    Tap,
    /// In place of the first tap's action.
    DoubleTap,
    /// The second touch of a double tap held or dragged, in place of the first tap's action.
    DoubleTapHold,
    /// One finger held still for [`LONG_PRESS_TIME`]; acts while the finger is down.
    LongPress,
    /// Two fingers down and up within [`TAP_TIME`], neither moving.
    TwoFingerTap,
}

/// What a [`Gesture`] does at the crosshair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A quick click. A quick right-click is Enter, or what the right-click options say.
    Click(PointerButton),
    /// Two quick clicks.
    DoubleClick(PointerButton),
    /// The button stays down, moving with the finger, until the finger lifts.
    Drag(PointerButton),
    /// A right-click held for [`TouchMouse::right_hold`], however long the finger stays: the one
    /// that opens the shortcut menu.
    HeldRightClick,
}

/// What each gesture does; `None` is nothing.
pub fn bindings(gesture: Gesture) -> Option<Action> {
    match gesture {
        Gesture::Tap => Some(Action::Click(PointerButton::Primary)),
        Gesture::DoubleTap => Some(Action::DoubleClick(PointerButton::Primary)),
        Gesture::DoubleTapHold => Some(Action::Drag(PointerButton::Primary)),
        Gesture::LongPress => Some(Action::HeldRightClick),
        Gesture::TwoFingerTap => Some(Action::Click(PointerButton::Secondary)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Not yet a drag: may still be a tap or become a gesture.
    Open,
    /// One finger moving the crosshair.
    Drag,
    /// One finger dragging with a button held ([`Action::Drag`]).
    Press(PointerButton),
    /// Its gesture has acted: ignored until it lifts.
    Done,
    /// Two or more fingers: ignored until every finger lifts.
    Gesture,
}

#[derive(Clone, Copy, Debug)]
struct Seq {
    primary: TouchId,
    start_time: f64,
    start: Pos2,
    last: Pos2,
    moved: f32,
    class: Class,
    /// Began within [`DOUBLE_TIME`] of the previous tap.
    double: bool,
    /// This touch showed the crosshair or closed a menu, so it does not click.
    silent: bool,
    /// Two fingers at most, none of which has moved or been cancelled: may be a two-finger tap.
    still: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    Canvas,
    Pass,
}

/// The virtual-mouse state machine (see the module docs). Holds no egui context.
#[derive(Debug)]
pub struct TouchMouse {
    backend: Backend,
    crosshair: Option<Pos2>,
    pointer: Pointer,
    /// What each gesture does.
    pub bindings: fn(Gesture) -> Option<Action>,
    /// How long [`Action::HeldRightClick`] holds the button (seconds): longer than the time that
    /// tells a held right-click from a quick one.
    pub right_hold: f64,
    /// When a held right-click ends.
    right_until: Option<f64>,
    /// The time of the frame being filtered.
    now: f64,
    /// The last sequence was a foreground control's: the pointer goes back to the crosshair.
    away: bool,
    /// A touch closed the open menu.
    dismissed: bool,
    /// Native backend: the touch whose pointer events may follow, and whether they pass.
    echo: Option<(Pos2, bool)>,
    mode: Mode,
    /// The fingers down, and where each landed.
    fingers: Vec<(TouchId, Pos2)>,
    seq: Option<Seq>,
    /// When the last tap lifted.
    last_tap: Option<f64>,
    /// A tap's click waiting out the double-tap window: when it fires.
    pending: Option<f64>,
    out: VecDeque<Event>,
    modifiers: Modifiers,
    /// The touch event being filtered ended a canvas sequence.
    ended_on_canvas: bool,
    /// Lone pointer events before this time belong to the canvas sequence that just ended.
    quiet_until: f64,
}

impl Default for TouchMouse {
    fn default() -> Self {
        Self {
            backend: Backend::Web,
            crosshair: None,
            pointer: Pointer::Gone,
            bindings,
            right_hold: 0.3,
            right_until: None,
            now: f64::NEG_INFINITY,
            away: false,
            dismissed: false,
            echo: None,
            mode: Mode::Idle,
            fingers: Vec::new(),
            seq: None,
            last_tap: None,
            pending: None,
            out: VecDeque::new(),
            modifiers: Modifiers::default(),
            ended_on_canvas: false,
            quiet_until: f64::NEG_INFINITY,
        }
    }
}

fn is_synthesized_pointer(e: &Event) -> bool {
    matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { button: PointerButton::Primary, .. })
}

impl TouchMouse {
    /// For the native backend, whose pointer events for a touch follow the touch event.
    pub fn native() -> Self {
        Self { backend: Backend::Native, ..Self::default() }
    }

    /// The crosshair the virtual mouse points at, once a canvas touch has shown it.
    pub fn crosshair(&self) -> Option<Pos2> {
        self.crosshair
    }

    /// Whether the touch sequence in progress started off the canvas, so its fingers belong to
    /// whatever they landed on (a panel, a menu) and never navigate the drawing.
    pub fn passing(&self) -> bool {
        self.mode == Mode::Pass
    }

    /// Whether two or more fingers on the canvas are making a gesture (pinch, two-finger pan).
    pub fn gesturing(&self) -> bool {
        self.mode == Mode::Canvas && self.seq.is_some_and(|s| s.class == Class::Gesture)
    }

    /// Whether a button is held at the crosshair ([`Action::Drag`]).
    pub fn pressing(&self) -> bool {
        self.seq.is_some_and(|s| matches!(s.class, Class::Press(_)))
    }

    /// Whether a touch closed the open menu since the last call.
    pub fn take_dismissed(&mut self) -> bool {
        std::mem::take(&mut self.dismissed)
    }

    /// Whether frames must keep coming without input (a click waiting out the double-tap
    /// window, a touch that may become a hold or a long press, or queued pointer events).
    pub fn busy(&self) -> bool {
        let holding = |s: Seq| s.class == Class::Open && (s.double || (!s.silent && s.moved <= SLOP));
        self.pending.is_some() || self.right_until.is_some() || !self.out.is_empty() || self.seq.is_some_and(holding)
    }

    /// Put the pointer back on the crosshair after a touch on a foreground control, so the
    /// crosshair stays on screen. Call it before [`Self::filter`] on frames with no menu open: a
    /// pointer moving over an open menu would change what it shows.
    pub fn restore_pointer(&mut self) {
        if self.mode == Mode::Idle && std::mem::take(&mut self.away) {
            self.show();
        }
    }

    /// Move egui's pointer to the crosshair, if there is one.
    fn show(&mut self) {
        if let Some(c) = self.crosshair {
            self.pointer = Pointer::Touch;
            self.out.push_back(Event::PointerMoved(c));
        }
    }

    /// No drawing is on screen: drop the crosshair and everything that would act at it. The next
    /// drawing's first touch shows it again.
    fn leave(&mut self) {
        self.pending = None;
        self.release_right();
        self.gesture();
        self.last_tap = None;
        self.away = false;
        self.crosshair = None;
        if std::mem::take(&mut self.pointer) == Pointer::Touch {
            self.out.push_back(Event::PointerGone);
        }
    }

    /// Rewrite one frame's `events` at time `now` (seconds). `target` says what a touch starting
    /// at a point lands on; `canvas` bounds the crosshair, and is `None` while no drawing is on
    /// screen.
    pub fn filter(&mut self, events: &mut Vec<Event>, now: f64, canvas: Option<Rect>, target: &dyn Fn(Pos2) -> Target) {
        self.now = now;
        if canvas.is_none() && self.mode != Mode::Pass {
            self.leave();
        }
        let input = std::mem::take(events);
        // Web backend: pointer events whose touch event, if any, is still to come.
        let mut held: Vec<Event> = Vec::new();
        for e in input {
            if let Event::ModifiersChanged(m) = e {
                self.modifiers = m;
            }
            if is_synthesized_pointer(&e) {
                match self.backend {
                    Backend::Web => held.push(e),
                    Backend::Native => match self.echo.filter(|(at, _)| is_echo(&e, *at)) {
                        // Queued, so the pointer is gone a frame after the release: the drawing
                        // reads a click's position from where the pointer is.
                        Some((_, true)) => self.out.push_back(e),
                        Some((_, false)) => {}
                        None => {
                            self.echo = None;
                            self.mouse(&e, target);
                            events.push(e);
                        }
                    },
                }
                continue;
            }
            self.echo = None;
            if let Event::Touch { id, phase, pos, .. } = e {
                self.touch(id, phase, pos, now, canvas, target);
                let ours = self.mode == Mode::Canvas || self.ended_on_canvas;
                self.ended_on_canvas = false;
                match self.backend {
                    Backend::Web if ours => held.clear(),
                    Backend::Web => held.drain(..).for_each(|e| self.pass(events, e)),
                    Backend::Native => self.echo = Some((pos, !ours)),
                }
            }
            events.push(e);
        }
        self.echo = None;
        // Pointer events with no touch after them: during or just after a canvas sequence they
        // are the browser's own events for its fingers.
        if self.mode != Mode::Canvas && now >= self.quiet_until {
            for e in held {
                self.mouse(&e, target);
                events.push(e);
            }
        }
        self.expire(now);
        self.drain(events);
    }

    /// Hand on a pointer event of a foreground control's touch, after whatever is still queued
    /// for the crosshair.
    fn pass(&mut self, events: &mut Vec<Event>, e: Event) {
        if self.out.is_empty() {
            events.push(e);
        } else {
            self.out.push_back(e);
        }
    }

    /// A real mouse's pointer event: the crosshair is where the mouse is.
    fn mouse(&mut self, e: &Event, target: &dyn Fn(Pos2) -> Target) {
        if self.mode != Mode::Idle {
            return;
        }
        match e {
            Event::PointerMoved(p) if target(*p) != Target::Foreground => {
                self.crosshair = Some(*p);
                self.pointer = Pointer::Mouse;
            }
            Event::PointerMoved(_) | Event::PointerGone => self.pointer = Pointer::Gone,
            _ => {}
        }
    }

    fn touch(&mut self, id: TouchId, phase: TouchPhase, pos: Pos2, now: f64, canvas: Option<Rect>, target: &dyn Fn(Pos2) -> Target) {
        match phase {
            TouchPhase::Start => {
                if self.fingers.is_empty() {
                    let target = match canvas {
                        // Nothing else happens until a held right-click ends.
                        Some(_) if self.right_until.is_some() => Target::Canvas,
                        Some(_) => target(pos),
                        None => Target::Foreground,
                    };
                    if target == Target::Foreground {
                        self.mode = Mode::Pass;
                        // A tap still waiting out its window clicks before this press.
                        self.fire_pending();
                        self.last_tap = None;
                    } else {
                        self.mode = Mode::Canvas;
                        self.dismissed |= target == Target::Dismiss;
                        self.begin(id, pos, now, canvas, target == Target::Dismiss);
                    }
                }
                if !self.fingers.iter().any(|f| f.0 == id) {
                    self.fingers.push((id, pos));
                }
                if self.fingers.len() > 2 {
                    self.stir();
                }
                if self.mode == Mode::Canvas && self.fingers.len() > 1 {
                    self.gesture();
                }
            }
            TouchPhase::Move => {
                self.stray(id, pos);
                if self.mode == Mode::Canvas {
                    self.moved(id, pos, now, canvas);
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                self.stray(id, pos);
                if phase == TouchPhase::Cancel {
                    self.stir();
                }
                self.fingers.retain(|f| f.0 != id);
                if self.mode == Mode::Canvas && self.seq.is_some_and(|s| s.primary == id) {
                    self.lift(pos, now, phase == TouchPhase::Cancel, canvas);
                }
                if self.fingers.is_empty() {
                    if self.mode == Mode::Canvas {
                        if self.seq.is_some_and(|s| s.two_finger_tap(now)) {
                            self.act_at_once(Gesture::TwoFingerTap);
                        }
                        self.ended_on_canvas = true;
                        self.quiet_until = now + QUIET_TIME;
                    } else if self.mode == Mode::Pass {
                        // Its lift takes egui's pointer away.
                        self.away = self.pointer != Pointer::Gone;
                    }
                    self.mode = Mode::Idle;
                    self.seq = None;
                }
            }
        }
    }

    fn begin(&mut self, id: TouchId, pos: Pos2, now: f64, canvas: Option<Rect>, dismiss: bool) {
        let silent = dismiss || self.pointer == Pointer::Gone;
        self.away = false;
        // The canvas may have shrunk since the crosshair was placed (an on-screen keyboard).
        let cross = match (self.crosshair, canvas) {
            (Some(c), r) => clamp(c, r),
            (None, Some(r)) if r.is_positive() => r.center(),
            (None, _) => pos,
        };
        self.crosshair = Some(cross);
        self.show();
        let double = self.last_tap.is_some_and(|t| now - t <= DOUBLE_TIME);
        if !double {
            self.fire_pending();
        }
        let class = if self.right_until.is_some() { Class::Done } else { Class::Open };
        self.seq = Some(Seq { primary: id, start_time: now, start: pos, last: pos, moved: 0.0, class, double, silent, still: true });
    }

    /// This touch is no two-finger tap.
    fn stir(&mut self) {
        if let Some(seq) = self.seq.as_mut() {
            seq.still = false;
        }
    }

    /// Finger `id` is at `pos`: no two-finger tap if that is away from where it landed.
    fn stray(&mut self, id: TouchId, pos: Pos2) {
        if self.fingers.iter().any(|f| f.0 == id && f.1.distance(pos) > SLOP) {
            self.stir();
        }
    }

    fn gesture(&mut self) {
        let Some(seq) = self.seq.as_mut() else { return };
        let was = seq.class;
        if was == Class::Done {
            return;
        }
        seq.class = Class::Gesture;
        match was {
            // A double tap's first click still stands.
            Class::Open => self.fire_pending(),
            Class::Press(b) => self.button(b, false),
            Class::Drag | Class::Done | Class::Gesture => {}
        }
        self.last_tap = None;
    }

    fn moved(&mut self, id: TouchId, pos: Pos2, now: f64, canvas: Option<Rect>) {
        let Some(mut seq) = self.seq else { return };
        if seq.primary != id || matches!(seq.class, Class::Gesture | Class::Done) {
            return;
        }
        seq.moved = seq.moved.max(seq.start.distance(pos));
        let delta = match seq.class {
            Class::Open if seq.moved > SLOP && now - seq.start_time >= SETTLE_TIME => {
                if seq.double {
                    seq.class = self.act_hold();
                } else {
                    seq.class = Class::Drag;
                }
                if seq.class == Class::Done { Vec2::ZERO } else { pos - seq.start }
            }
            Class::Open | Class::Done | Class::Gesture => Vec2::ZERO,
            Class::Drag | Class::Press(_) => pos - seq.last,
        };
        if seq.class != Class::Open {
            seq.last = pos;
        }
        self.seq = Some(seq);
        if delta != Vec2::ZERO {
            self.nudge(delta, canvas);
        }
    }

    fn lift(&mut self, pos: Pos2, now: f64, cancelled: bool, canvas: Option<Rect>) {
        let Some(seq) = self.seq else { return };
        match seq.class {
            Class::Gesture | Class::Done => {}
            Class::Press(b) => {
                self.button(b, false);
                self.last_tap = None;
            }
            Class::Drag => self.last_tap = None,
            Class::Open => {
                let moved = seq.moved.max(seq.start.distance(pos));
                let tap = !cancelled && moved <= SLOP && now - seq.start_time < TAP_TIME;
                if !(tap && seq.double) {
                    self.fire_pending();
                }
                if !tap {
                    // Held long enough, but no frame came in between.
                    if !cancelled && (Seq { moved, ..seq }).long_press(now) {
                        self.act_at_once(Gesture::LongPress);
                    }
                    // A one-finger drag that lifts before it settled still moves the crosshair.
                    if !cancelled && !seq.double && moved > SLOP {
                        self.nudge(pos - seq.start, canvas);
                    }
                    self.last_tap = None;
                } else if seq.double {
                    if self.pending.is_some() && (self.bindings)(Gesture::DoubleTap).is_some() {
                        self.pending = None;
                        self.act_at_once(Gesture::DoubleTap);
                    } else {
                        // Double taps are unbound, or the first only showed the crosshair.
                        self.fire_pending();
                        self.act_at_once(Gesture::Tap);
                    }
                    self.last_tap = None;
                } else {
                    if !seq.silent {
                        self.pending = Some(now + DOUBLE_TIME);
                    }
                    self.last_tap = Some(now);
                }
            }
        }
    }

    /// Do what `gesture` is bound to; the touch's class from here on.
    fn act(&mut self, gesture: Gesture) -> Class {
        match (self.bindings)(gesture) {
            None => {}
            Some(Action::Click(b)) => self.click(b),
            Some(Action::DoubleClick(b)) => {
                self.click(b);
                self.click(b);
            }
            Some(Action::Drag(b)) => {
                self.button(b, true);
                return Class::Press(b);
            }
            Some(Action::HeldRightClick) => {
                if self.right_until.is_none() {
                    self.button(PointerButton::Secondary, true);
                }
                self.right_until = Some(self.now + self.right_hold);
            }
        }
        Class::Done
    }

    /// [`Self::act`] for a gesture whose fingers have lifted.
    fn act_at_once(&mut self, gesture: Gesture) {
        if let Class::Press(b) = self.act(gesture) {
            self.button(b, false);
        }
    }

    /// Do [`Gesture::DoubleTapHold`] in place of the first tap's waiting action; unbound, it leaves
    /// the first tap its own.
    fn act_hold(&mut self) -> Class {
        if (self.bindings)(Gesture::DoubleTapHold).is_some() {
            self.pending = None;
        } else {
            self.fire_pending();
        }
        self.act(Gesture::DoubleTapHold)
    }

    fn nudge(&mut self, delta: Vec2, canvas: Option<Rect>) {
        let Some(c) = self.crosshair else { return };
        let c = clamp(c + delta, canvas);
        self.crosshair = Some(c);
        self.out.push_back(Event::PointerMoved(c));
    }

    /// End a held right-click.
    fn release_right(&mut self) {
        if self.right_until.take().is_some() {
            self.button(PointerButton::Secondary, false);
        }
    }

    fn button(&mut self, button: PointerButton, pressed: bool) {
        let Some(pos) = self.crosshair else { return };
        self.out.push_back(Event::PointerButton { pos, button, pressed, modifiers: self.modifiers });
    }

    fn click(&mut self, button: PointerButton) {
        self.button(button, true);
        self.button(button, false);
    }

    fn fire_pending(&mut self) {
        if self.pending.take().is_some() {
            self.act_at_once(Gesture::Tap);
        }
    }

    /// Recognise a double tap's second touch held past [`TAP_TIME`] and a finger held still past
    /// [`LONG_PRESS_TIME`]; end a held right-click; fire a waiting tap once its window has passed, unless a touch that may continue the double tap is still down.
    fn expire(&mut self, now: f64) {
        if let Some(mut seq) = self.seq
            && seq.double
            && seq.class == Class::Open
            && now - seq.start_time >= TAP_TIME
        {
            seq.class = self.act_hold();
            self.seq = Some(seq);
        }
        if let Some(mut seq) = self.seq
            && seq.class == Class::Open
            && seq.long_press(now)
        {
            seq.class = self.act(Gesture::LongPress);
            self.seq = Some(seq);
        }
        if self.right_until.is_some_and(|t| now >= t) {
            self.release_right();
        }
        let deciding = self.seq.is_some_and(|s| s.double && s.class == Class::Open);
        if !deciding && self.pending.is_some_and(|t| now >= t) {
            self.fire_pending();
        }
    }

    /// Move queued events into this frame: at most one button event per frame, so a press and
    /// its release always reach egui in separate frames. A release ends the frame, which reads the
    /// click's position from where the pointer is at its end.
    fn drain(&mut self, events: &mut Vec<Event>) {
        let mut buttons = 0;
        while let Some(e) = self.out.front() {
            if matches!(e, Event::PointerButton { .. }) {
                if buttons > 0 {
                    break;
                }
                buttons += 1;
            }
            let Some(e) = self.out.pop_front() else { break };
            if let Event::PointerButton { pos, .. } = e {
                events.push(Event::PointerMoved(pos));
            }
            let released = matches!(e, Event::PointerButton { pressed: false, .. });
            events.push(e);
            if released {
                break;
            }
        }
    }
}

impl Seq {
    /// Whether this touch, all its fingers now lifted, was a two-finger tap.
    fn two_finger_tap(&self, now: f64) -> bool {
        self.class == Class::Gesture && self.still && !self.silent && now - self.start_time < TAP_TIME
    }

    /// Whether this finger, not yet a drag, has been held still long enough for a long press.
    fn long_press(&self, now: f64) -> bool {
        !self.double && !self.silent && self.moved <= SLOP && now - self.start_time >= LONG_PRESS_TIME
    }
}

/// Whether `e` can be a pointer event the native backend made for a touch at `at`.
fn is_echo(e: &Event, at: Pos2) -> bool {
    match e {
        Event::PointerMoved(p) | Event::PointerButton { pos: p, .. } => *p == at,
        Event::PointerGone => true,
        _ => false,
    }
}

fn clamp(p: Pos2, canvas: Option<Rect>) -> Pos2 {
    match canvas {
        Some(r) if r.is_positive() => p.clamp(r.min, r.max),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(800.0, 600.0) };
    const CENTRE: Pos2 = Pos2::new(400.0, 300.0);

    fn on_canvas(p: Pos2) -> Target {
        if CANVAS.contains(p) { Target::Canvas } else { Target::Foreground }
    }

    /// A panel covers the canvas below y = 500.
    fn above_panel(p: Pos2) -> Target {
        if p.y < 500.0 { Target::Canvas } else { Target::Foreground }
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() }
    }

    /// Drives a [`TouchMouse`] with every event the browser and the web backend produce for a
    /// touch: the browser's own pointer events (each run as a frame of its own), the touch events
    /// with the pointer events the backend synthesizes from them, and the mouse events the
    /// browser emulates after a lift, all through a [`NativeGate`] unless `gated` is off.
    struct Rig {
        m: TouchMouse,
        gate: NativeGate,
        gated: bool,
        canvas: Rect,
        t: f64,
        out: Vec<Event>,
        /// The backend's primary touch: its id and last position.
        primary: Option<(u64, Pos2)>,
        down: Vec<u64>,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                m: TouchMouse::default(),
                gate: NativeGate::default(),
                gated: true,
                canvas: CANVAS,
                t: 10.0,
                out: Vec::new(),
                primary: None,
                down: Vec::new(),
            }
        }
        fn frame(&mut self, mut events: Vec<Event>) {
            self.m.filter(&mut events, self.t, Some(self.canvas), &on_canvas);
            self.out.extend(events);
        }
        /// A browser event: when admitted, the backend's events for it.
        fn dom(&mut self, kind: DomEvent, events: Vec<Event>) {
            if !self.gated || self.gate.admit(kind, self.t) {
                self.frame(events);
            }
        }
        fn wait(&mut self, secs: f64) {
            // Frames keep coming at 60 Hz.
            let end = self.t + secs;
            while self.t < end {
                self.t += 1.0 / 60.0;
                self.frame(Vec::new());
            }
        }
        fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
            Event::Touch { device_id: egui::TouchDeviceId(0), id: TouchId(id), phase, pos, force: None }
        }
        fn primary_pos(&self, id: u64, pos: Pos2) -> Pos2 {
            match self.primary {
                Some((p, at)) if p != id => at,
                _ => pos,
            }
        }
        fn down(&mut self, id: u64, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            self.dom(DomEvent::Pointer { touch: true }, vec![button(pos, true)]);
            if self.primary.is_none() {
                self.primary = Some((id, pos));
            }
            self.down.push(id);
            let at = self.primary_pos(id, pos);
            self.dom(DomEvent::Touch, vec![button(at, true), Self::touch(id, TouchPhase::Start, pos)]);
        }
        fn mv(&mut self, id: u64, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            if self.primary.is_some_and(|(p, _)| p == id) {
                self.primary = Some((id, pos));
            }
            let at = self.primary_pos(id, pos);
            self.dom(DomEvent::Touch, vec![Event::PointerMoved(at), Self::touch(id, TouchPhase::Move, pos)]);
        }
        fn up(&mut self, id: u64, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            self.dom(DomEvent::Pointer { touch: true }, vec![button(pos, false)]);
            let at = self.primary_pos(id, pos);
            self.dom(DomEvent::Touch, vec![button(at, false), Event::PointerGone, Self::touch(id, TouchPhase::End, pos)]);
            if self.primary.is_some_and(|(p, _)| p == id) {
                self.primary = None;
            }
            self.down.retain(|d| *d != id);
            if self.down.is_empty() {
                // The emulated mouse events after the last finger lifts.
                self.t += 0.01;
                self.dom(DomEvent::Mouse, vec![Event::PointerMoved(pos)]);
                self.dom(DomEvent::Mouse, vec![]);
                self.dom(DomEvent::Mouse, vec![]);
            }
        }
        fn tap(&mut self, x: f32, y: f32) {
            self.down(1, x, y);
            self.t += 0.1;
            self.up(1, x, y);
        }
        fn drag(&mut self, from: Pos2, by: Vec2) {
            self.down(1, from.x, from.y);
            for i in 1..=10 {
                self.t += 0.02;
                let p = from + by * (i as f32 / 10.0);
                self.mv(1, p.x, p.y);
            }
            self.t += 0.02;
            self.up(1, from.x + by.x, from.y + by.y);
        }
        /// Every button event that reached egui so far: (pressed, pos).
        fn buttons(&self) -> Vec<(bool, Pos2)> {
            self.out
                .iter()
                .filter_map(|e| match e {
                    Event::PointerButton { pressed, pos, .. } => Some((*pressed, *pos)),
                    _ => None,
                })
                .collect()
        }
        fn clicks(&self) -> usize {
            self.buttons().iter().filter(|(p, _)| *p).count()
        }
        /// Every position egui's pointer was put at (moves and buttons both move it).
        fn pointer_positions(&self) -> Vec<Pos2> {
            self.out
                .iter()
                .filter_map(|e| match e {
                    Event::PointerMoved(p) | Event::PointerButton { pos: p, .. } => Some(*p),
                    _ => None,
                })
                .collect()
        }
        /// Where egui's pointer is now, or `None` if it was told the pointer is gone.
        fn pointer(&self) -> Option<Pos2> {
            self.out.iter().rev().find_map(|e| match e {
                Event::PointerMoved(p) | Event::PointerButton { pos: p, .. } => Some(Some(*p)),
                Event::PointerGone => Some(None),
                _ => None,
            })?
        }
        /// A rig whose crosshair is shown at the canvas centre.
        fn shown() -> Self {
            let mut r = Self::new();
            r.tap(100.0, 100.0);
            r.wait(0.5);
            r.out.clear();
            r
        }
    }

    #[test]
    fn first_touch_shows_crosshair_at_the_canvas_centre_without_clicking() {
        let mut r = Rig::new();
        r.tap(100.0, 100.0);
        r.wait(0.5);
        assert_eq!(r.clicks(), 0);
        assert_eq!(r.m.crosshair(), Some(CENTRE));
        assert_eq!(r.pointer(), Some(CENTRE), "the crosshair stays drawn after a lift");
    }

    #[test]
    fn one_finger_drag_moves_crosshair_relatively_without_buttons() {
        let mut r = Rig::shown();
        r.drag(Pos2::new(600.0, 500.0), Vec2::new(50.0, -30.0));
        r.wait(0.5);
        assert!(r.buttons().is_empty(), "{:?}", r.buttons());
        assert_eq!(r.m.crosshair(), Some(Pos2::new(450.0, 270.0)));
    }

    #[test]
    fn a_quick_drag_lifting_before_it_settles_still_moves_the_crosshair() {
        let mut r = Rig::shown();
        r.down(1, 600.0, 500.0);
        r.t += 0.02;
        r.mv(1, 630.0, 480.0);
        r.t += 0.02;
        r.up(1, 640.0, 470.0);
        r.wait(0.5);
        let end = CENTRE + Vec2::new(40.0, -30.0);
        assert!(r.buttons().is_empty(), "{:?}", r.buttons());
        assert_eq!(r.m.crosshair(), Some(end));
        assert_eq!(r.pointer(), Some(end));
    }

    #[test]
    fn a_touch_starting_off_the_canvas_passes_until_every_finger_lifts() {
        let mut m = TouchMouse::default();
        let panel = Pos2::new(50.0, 550.0);
        let canvas = Pos2::new(300.0, 300.0);
        let mut ev = vec![Rig::touch(1, TouchPhase::Start, panel)];
        m.filter(&mut ev, 1.0, Some(CANVAS), &above_panel);
        assert!(m.passing());
        let mut ev = vec![Rig::touch(2, TouchPhase::Start, canvas), Rig::touch(1, TouchPhase::Move, canvas)];
        m.filter(&mut ev, 1.05, Some(CANVAS), &above_panel);
        assert!(m.passing(), "a second finger on the canvas does not take the gesture over");
        let mut ev = vec![Rig::touch(1, TouchPhase::End, canvas), Rig::touch(2, TouchPhase::End, canvas)];
        m.filter(&mut ev, 1.1, Some(CANVAS), &above_panel);
        assert!(!m.passing());
        let mut ev = vec![Rig::touch(3, TouchPhase::Start, canvas)];
        m.filter(&mut ev, 1.2, Some(CANVAS), &above_panel);
        assert!(!m.passing(), "a canvas touch is the canvas's own");
    }

    #[test]
    fn a_drag_never_reaches_egui_as_a_press_at_the_finger() {
        let mut r = Rig::shown();
        r.drag(Pos2::new(600.0, 500.0), Vec2::new(50.0, -30.0));
        r.wait(0.5);
        let finger = |p: &Pos2| p.distance(Pos2::new(600.0, 500.0)) < 60.0;
        assert!(!r.pointer_positions().iter().any(finger), "egui's pointer went to the finger: {:?}", r.pointer_positions());
        assert!(r.buttons().is_empty());
    }

    #[test]
    fn crosshair_stays_where_dragged_not_where_the_finger_lifts() {
        let mut r = Rig::shown();
        r.drag(Pos2::new(600.0, 500.0), Vec2::new(-200.0, 50.0));
        r.wait(0.5);
        let c = Pos2::new(200.0, 350.0);
        assert_eq!(r.m.crosshair(), Some(c));
        assert_eq!(r.pointer(), Some(c), "egui's pointer ends on the crosshair, not the lift point (400, 550)");
    }

    #[test]
    fn the_ungated_backend_stream_presses_at_the_finger() {
        // Why the gate exists: the browser's own pointer events for a touch arrive alone, in frames
        // of their own, before the touch events that would identify them.
        let mut r = Rig::shown();
        r.gated = false;
        r.drag(Pos2::new(600.0, 500.0), Vec2::new(-200.0, 50.0));
        assert_eq!(r.buttons().first(), Some(&(true, Pos2::new(600.0, 500.0))));
    }

    #[test]
    fn crosshair_never_moves_to_a_tap() {
        let mut r = Rig::shown();
        r.tap(700.0, 50.0);
        r.wait(0.5);
        assert_eq!(r.m.crosshair(), Some(CENTRE));
        assert!(r.pointer_positions().iter().all(|p| *p == CENTRE), "{:?}", r.pointer_positions());
    }

    #[test]
    fn a_tap_anywhere_clicks_at_the_crosshair_after_the_window() {
        let mut r = Rig::shown();
        r.tap(700.0, 50.0);
        assert_eq!(r.clicks(), 0, "deferred by the double-tap window");
        assert!(r.m.busy());
        r.wait(0.4);
        assert_eq!(r.buttons(), vec![(true, CENTRE), (false, CENTRE)]);
        assert!(!r.m.busy());
    }

    #[test]
    fn a_tap_after_the_canvas_shrinks_clicks_inside_it() {
        let mut r = Rig::shown();
        r.canvas = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(800.0, 200.0) };
        r.tap(100.0, 100.0);
        r.wait(0.4);
        let inside = Pos2::new(400.0, 200.0);
        assert_eq!(r.m.crosshair(), Some(inside));
        assert_eq!(r.buttons(), vec![(true, inside), (false, inside)]);
        assert!(r.pointer_positions().iter().all(|p| r.canvas.contains(*p)), "{:?}", r.pointer_positions());
    }

    /// Every secondary-button event that reached egui: (pressed, pos).
    fn right(r: &Rig) -> Vec<(bool, Pos2)> {
        r.out
            .iter()
            .filter_map(|e| match e {
                Event::PointerButton { button: PointerButton::Secondary, pressed, pos, .. } => Some((*pressed, *pos)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_long_press_right_clicks_at_the_crosshair_while_the_finger_is_down() {
        let mut r = Rig::shown();
        r.down(1, 700.0, 50.0);
        r.wait(LONG_PRESS_TIME - 0.05);
        assert!(r.buttons().is_empty() && r.m.busy(), "still deciding");
        r.wait(0.1);
        assert_eq!(right(&r), vec![(true, CENTRE)], "the button is down");
        assert!(r.m.busy());
        r.wait(r.m.right_hold);
        assert_eq!(right(&r), vec![(true, CENTRE), (false, CENTRE)]);
        assert!(!r.m.busy());
        // The rest of the touch does nothing.
        r.mv(1, 740.0, 90.0);
        r.up(1, 740.0, 90.0);
        r.wait(0.5);
        assert_eq!(r.buttons().len(), 2, "only the right click: {:?}", r.buttons());
        assert_eq!(r.m.crosshair(), Some(CENTRE));
        assert_eq!(r.pointer(), Some(CENTRE));
    }

    #[test]
    fn a_long_press_is_held_as_long_whenever_the_finger_lifts() {
        let mut r = Rig::shown();
        r.down(1, 700.0, 50.0);
        r.wait(LONG_PRESS_TIME + 0.05);
        assert_eq!(right(&r), vec![(true, CENTRE)]);
        r.up(1, 700.0, 50.0);
        // Nor does another touch cut it short, or do anything of its own.
        r.down(1, 600.0, 50.0);
        r.down(2, 500.0, 50.0);
        r.wait(0.1);
        assert_eq!(right(&r), vec![(true, CENTRE)], "still down");
        assert!(!r.m.gesturing());
        r.up(2, 500.0, 50.0);
        r.up(1, 600.0, 50.0);
        r.wait(1.0);
        assert_eq!(right(&r), vec![(true, CENTRE), (false, CENTRE)]);
        assert_eq!(r.buttons().len(), 2);
    }

    fn two_finger_tap(r: &mut Rig, held: f64, move_by: f32) {
        r.down(1, 300.0, 300.0);
        r.t += 0.02;
        r.down(2, 400.0, 300.0);
        r.t += held;
        r.mv(2, 400.0 + move_by, 300.0);
        r.up(1, 300.0, 300.0);
        r.t += 0.02;
        r.up(2, 400.0 + move_by, 300.0);
        r.wait(0.5);
    }

    #[test]
    fn a_two_finger_tap_is_a_quick_right_click_and_a_pinch_is_not() {
        let mut r = Rig::shown();
        two_finger_tap(&mut r, 0.1, 0.0);
        assert_eq!(right(&r), vec![(true, CENTRE), (false, CENTRE)]);
        assert_eq!(r.m.crosshair(), Some(CENTRE));
        // Held, moving or with a third finger, it is a pinch or a pan.
        two_finger_tap(&mut r, 0.4, 0.0);
        two_finger_tap(&mut r, 0.1, 30.0);
        r.down(1, 300.0, 300.0);
        r.down(2, 400.0, 300.0);
        r.down(3, 500.0, 300.0);
        for (id, x) in [(1, 300.0), (2, 400.0), (3, 500.0)] {
            r.up(id, x, 300.0);
        }
        r.wait(0.5);
        assert_eq!(r.buttons().len(), 2, "{:?}", r.buttons());
    }

    #[test]
    fn rebinding_a_gesture_is_all_it_takes_to_change_what_it_does() {
        // The menu on a two-finger tap, a quick right-click on a long press.
        let swapped = |g| match g {
            Gesture::TwoFingerTap => Some(Action::HeldRightClick),
            Gesture::LongPress => Some(Action::Click(PointerButton::Secondary)),
            g => bindings(g),
        };
        let mut r = Rig::shown();
        r.m.bindings = swapped;
        two_finger_tap(&mut r, 0.1, 0.0);
        assert_eq!(right(&r), vec![(true, CENTRE), (false, CENTRE)]);
        r.down(1, 700.0, 50.0);
        r.wait(LONG_PRESS_TIME + 0.1);
        assert_eq!(right(&r).len(), 4, "pressed and released with the finger still down");
        r.up(1, 700.0, 50.0);
        // With no double-tap gestures, two taps are two taps.
        let mut r = Rig::shown();
        r.m.bindings = |g| if g == Gesture::Tap { bindings(g) } else { None };
        r.tap(100.0, 100.0);
        r.t += 0.05;
        r.tap(100.0, 100.0);
        r.wait(0.5);
        assert_eq!(r.clicks(), 2);
        r.down(1, 700.0, 50.0);
        r.wait(1.0);
        r.up(1, 700.0, 50.0);
        assert_eq!(r.clicks(), 2, "an unbound long press does nothing");
    }

    #[test]
    fn a_long_press_with_no_frame_before_its_lift_still_right_clicks() {
        let mut r = Rig::shown();
        r.down(1, 700.0, 50.0);
        r.t += LONG_PRESS_TIME + 0.1;
        r.up(1, 702.0, 50.0);
        r.wait(0.1 + r.m.right_hold);
        assert_eq!(right(&r), vec![(true, CENTRE), (false, CENTRE)]);
    }

    #[test]
    fn a_drag_a_gesture_and_the_touch_that_shows_the_crosshair_never_right_click() {
        let mut r = Rig::shown();
        r.down(1, 300.0, 300.0);
        r.t += 0.1;
        r.mv(1, 340.0, 300.0);
        r.wait(1.0);
        r.up(1, 340.0, 300.0);
        r.down(1, 300.0, 300.0);
        r.down(2, 400.0, 300.0);
        r.wait(1.0);
        r.up(2, 400.0, 300.0);
        r.up(1, 300.0, 300.0);
        r.wait(0.5);
        assert!(r.buttons().is_empty(), "{:?}", r.buttons());
        let mut r = Rig::new();
        r.down(1, 300.0, 300.0);
        r.wait(1.0);
        r.up(1, 300.0, 300.0);
        r.wait(0.5);
        assert!(r.buttons().is_empty(), "the crosshair was not on screen to aim with");
    }

    /// A tap at `at`, as the web backend delivers it, with everything on screen being `what`.
    fn web_tap(m: &mut TouchMouse, t: f64, at: Pos2, canvas: Option<Rect>, what: Target) -> Vec<Event> {
        let mut all = Vec::new();
        let start = vec![button(at, true), Rig::touch(7, TouchPhase::Start, at)];
        let end = vec![button(at, false), Event::PointerGone, Rig::touch(7, TouchPhase::End, at)];
        for (mut ev, t) in [(start, t), (end, t + 0.05)] {
            m.filter(&mut ev, t, canvas, &|_| what);
            all.extend(ev);
        }
        all
    }

    fn presses(events: &[Event]) -> Vec<(bool, Pos2)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::PointerButton { pressed, pos, .. } => Some((*pressed, *pos)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_touch_on_the_drawing_with_a_menu_open_closes_it_without_clicking() {
        let mut r = Rig::shown();
        let at = Pos2::new(700.0, 50.0);
        let ev = web_tap(&mut r.m, r.t, at, Some(CANVAS), Target::Dismiss);
        assert!(r.m.take_dismissed() && !r.m.take_dismissed());
        r.t += 0.1;
        r.wait(0.5);
        assert!(presses(&ev).is_empty() && r.buttons().is_empty());
        assert_eq!(r.m.crosshair(), Some(CENTRE));
    }

    #[test]
    fn a_tap_on_a_foreground_control_is_its_own_and_the_crosshair_comes_back_after_it() {
        let mut r = Rig::shown();
        let at = Pos2::new(700.0, 50.0);
        let ev = web_tap(&mut r.m, r.t, at, Some(CANVAS), Target::Foreground);
        assert_eq!(presses(&ev), vec![(true, at), (false, at)]);
        assert!(!ev.contains(&Event::PointerMoved(CENTRE)));
        r.t += 0.1;
        // A menu it opened is left alone; the pointer returns once the menu has closed.
        r.frame(Vec::new());
        assert!(r.out.is_empty());
        r.m.restore_pointer();
        r.frame(Vec::new());
        assert_eq!(r.out, vec![Event::PointerMoved(CENTRE)]);
    }

    #[test]
    fn a_waiting_click_lands_before_a_foreground_press_not_inside_it() {
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.t += 0.1;
        let at = Pos2::new(700.0, 50.0);
        let mut frames = vec![web_tap(&mut r.m, r.t, at, Some(CANVAS), Target::Foreground)];
        r.t += 0.1;
        for _ in 0..5 {
            let mut ev = Vec::new();
            r.m.filter(&mut ev, r.t, Some(CANVAS), &on_canvas);
            frames.push(ev);
        }
        assert_eq!(presses(&frames.concat()), vec![(true, CENTRE), (false, CENTRE), (true, at), (false, at)]);
        let click = frames.iter().flatten().position(|e| matches!(e, Event::PointerButton { pressed: false, .. }));
        assert!(click.is_some());
        assert!(!r.m.busy());
    }

    #[test]
    fn with_no_drawing_on_screen_touches_pass_and_nothing_acts_at_the_old_crosshair() {
        let mut r = Rig::shown();
        // A click is waiting when the Start page replaces the drawing.
        r.tap(100.0, 100.0);
        r.out.clear();
        let mut ev = Vec::new();
        r.m.filter(&mut ev, r.t, None, &on_canvas);
        assert_eq!(ev, vec![Event::PointerGone], "no invisible pointer hovers the page");
        assert_eq!(r.m.crosshair(), None);
        assert!(!r.m.busy());
        let at = Pos2::new(120.0, 160.0);
        let ev = web_tap(&mut r.m, r.t + 0.1, at, None, Target::Canvas);
        assert_eq!(presses(&ev), vec![(true, at), (false, at)], "the button under the finger");
        // Back in a drawing, the first touch only shows the crosshair.
        r.t += 1.0;
        r.tap(100.0, 100.0);
        r.wait(0.5);
        assert_eq!(r.clicks(), 0);
        assert_eq!(r.m.crosshair(), Some(CENTRE));
    }

    /// The native backend's events for one touch event.
    fn native(phase: TouchPhase, at: Pos2) -> Vec<Event> {
        let touch = Rig::touch(3, phase, at);
        match phase {
            TouchPhase::Start => vec![touch, Event::PointerMoved(at), button(at, true)],
            TouchPhase::Move => vec![touch, Event::PointerMoved(at)],
            TouchPhase::End => vec![touch, button(at, false), Event::PointerGone],
            TouchPhase::Cancel => vec![touch, Event::PointerGone],
        }
    }

    fn native_frame(m: &mut TouchMouse, t: f64, mut events: Vec<Event>) -> Vec<Event> {
        m.filter(&mut events, t, Some(CANVAS), &above_panel);
        events
    }

    fn native_tap(m: &mut TouchMouse, t: f64, at: Pos2) -> Vec<Event> {
        let mut out = native_frame(m, t, native(TouchPhase::Start, at));
        out.extend(native_frame(m, t + 0.05, native(TouchPhase::End, at)));
        for i in 0..40 {
            out.extend(native_frame(m, t + 0.1 + 0.016 * f64::from(i), Vec::new()));
        }
        out
    }

    #[test]
    fn native_touches_click_at_the_crosshair_never_at_the_finger() {
        let mut m = TouchMouse::native();
        let at = Pos2::new(100.0, 100.0);
        assert!(presses(&native_tap(&mut m, 1.0, at)).is_empty(), "the first touch shows the crosshair");
        let ev = native_tap(&mut m, 3.0, at);
        assert_eq!(presses(&ev), vec![(true, CENTRE), (false, CENTRE)]);
        assert!(!ev.contains(&Event::PointerMoved(at)) && !ev.contains(&Event::PointerGone), "{ev:?}");
        // A drag moves the crosshair with no button.
        let mut ev = native_frame(&mut m, 5.0, native(TouchPhase::Start, at));
        let end = at + Vec2::new(50.0, 20.0);
        ev.extend(native_frame(&mut m, 5.2, native(TouchPhase::Move, end)));
        ev.extend(native_frame(&mut m, 5.3, native(TouchPhase::End, end)));
        assert!(presses(&ev).is_empty());
        assert_eq!(m.crosshair(), Some(CENTRE + Vec2::new(50.0, 20.0)));
    }

    #[test]
    fn native_panel_taps_pass_even_right_after_a_canvas_touch_in_the_same_frame() {
        let mut m = TouchMouse::native();
        let (at, panel) = (Pos2::new(100.0, 100.0), Pos2::new(50.0, 550.0));
        native_frame(&mut m, 1.0, native(TouchPhase::Start, at));
        let both = [native(TouchPhase::End, at), native(TouchPhase::Start, panel)].concat();
        let mut ev = native_frame(&mut m, 1.05, both);
        ev.extend(native_frame(&mut m, 1.1, native(TouchPhase::End, panel)));
        for i in 0..4 {
            ev.extend(native_frame(&mut m, 1.2 + f64::from(i) * 0.016, Vec::new()));
        }
        assert_eq!(presses(&ev), vec![(true, panel), (false, panel)]);
    }

    #[test]
    fn a_native_mouse_passes_at_any_time_and_the_crosshair_starts_from_it() {
        let mut m = TouchMouse::native();
        let at = Pos2::new(100.0, 100.0);
        native_tap(&mut m, 1.0, at);
        let mouse = Pos2::new(250.0, 250.0);
        let real = vec![Event::PointerMoved(mouse), button(mouse, true), button(mouse, false)];
        native_frame(&mut m, 2.0, native(TouchPhase::Start, at));
        native_frame(&mut m, 2.05, [native(TouchPhase::End, at)].concat());
        assert_eq!(native_frame(&mut m, 2.06, real.clone()), real, "no quiet time: the order tells them apart");
        for i in 0..40 {
            native_frame(&mut m, 2.1 + 0.016 * f64::from(i), Vec::new());
        }
        assert_eq!(native_frame(&mut m, 3.0, vec![Event::PointerMoved(mouse)]), vec![Event::PointerMoved(mouse)]);
        assert_eq!(presses(&native_tap(&mut m, 4.0, at)), vec![(true, mouse), (false, mouse)]);
        // With the mouse off the drawing there is no crosshair to aim with: show it first.
        native_frame(&mut m, 6.0, vec![Event::PointerMoved(Pos2::new(50.0, 550.0))]);
        assert!(presses(&native_tap(&mut m, 7.0, at)).is_empty());
    }

    #[test]
    fn press_and_release_reach_egui_in_separate_frames() {
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.t += 0.4;
        let mut frames = Vec::new();
        for _ in 0..3 {
            let mut ev = Vec::new();
            r.m.filter(&mut ev, r.t, Some(CANVAS), &on_canvas);
            frames.push(ev.iter().filter(|e| matches!(e, Event::PointerButton { .. })).count());
        }
        assert_eq!(frames, vec![1, 1, 0]);
    }

    #[test]
    fn crosshair_stays_on_the_canvas() {
        let mut r = Rig::shown();
        r.drag(Pos2::new(700.0, 400.0), Vec2::new(-700.0, 0.0));
        assert_eq!(r.m.crosshair(), Some(Pos2::new(0.0, 300.0)));
    }

    #[test]
    fn double_tap_and_hold_drags_with_the_button_held_and_releases_at_the_crosshair() {
        let mut r = Rig::shown();
        r.tap(600.0, 500.0);
        r.t += 0.1;
        r.drag(Pos2::new(650.0, 450.0), Vec2::new(100.0, 50.0));
        r.wait(0.5);
        let end = CENTRE + Vec2::new(100.0, 50.0);
        assert_eq!(r.buttons(), vec![(true, CENTRE), (false, end)], "the drag replaces the first tap's click");
        assert_eq!(r.m.crosshair(), Some(end));
        assert_eq!(r.pointer(), Some(end));
        // The press comes before any drag motion.
        let press = r.out.iter().position(|e| matches!(e, Event::PointerButton { pressed: true, .. }));
        let moved = r.out.iter().position(|e| matches!(e, Event::PointerMoved(p) if p.x > CENTRE.x));
        assert!(press < moved);
    }

    #[test]
    fn double_tap_and_hold_presses_before_the_finger_moves() {
        let mut r = Rig::shown();
        r.tap(600.0, 500.0);
        r.t += 0.1;
        r.down(1, 600.0, 500.0);
        r.wait(0.4);
        assert_eq!(r.buttons(), vec![(true, CENTRE)]);
        r.mv(1, 640.0, 500.0);
        r.t += 0.02;
        r.mv(1, 660.0, 500.0);
        r.up(1, 660.0, 500.0);
        r.wait(0.5);
        let end = CENTRE + Vec2::new(60.0, 0.0);
        assert_eq!(r.buttons(), vec![(true, CENTRE), (false, end)]);
        assert_eq!(r.pointer(), Some(end));
    }

    #[test]
    fn double_tap_double_clicks_at_the_crosshair() {
        let mut r = Rig::shown();
        r.tap(600.0, 500.0);
        r.t += 0.1;
        r.tap(100.0, 50.0);
        r.wait(0.5);
        assert_eq!(r.buttons(), vec![(true, CENTRE), (false, CENTRE), (true, CENTRE), (false, CENTRE)]);
    }

    #[test]
    fn pinch_with_a_late_second_finger_and_staggered_lifts_never_clicks() {
        let mut r = Rig::shown();
        r.down(1, 300.0, 300.0);
        r.t += 0.05;
        r.mv(1, 306.0, 300.0);
        r.down(2, 500.0, 300.0);
        for i in 1..=10 {
            r.t += 0.02;
            r.mv(1, 306.0 - 10.0 * i as f32, 300.0);
            r.mv(2, 500.0 + 10.0 * i as f32, 300.0);
        }
        r.t += 0.05;
        r.up(1, 206.0, 300.0);
        r.t += 0.15;
        r.mv(2, 590.0, 300.0);
        r.up(2, 600.0, 300.0);
        r.wait(0.5);
        assert!(r.buttons().is_empty());
        assert_eq!(r.m.crosshair(), Some(CENTRE), "a gesture leaves the crosshair alone");
        assert_eq!(r.pointer(), Some(CENTRE));
        let touches = r.out.iter().filter(|e| matches!(e, Event::Touch { .. })).count();
        assert_eq!(touches, 26, "every touch event still reaches egui for pinch and pan");
    }

    #[test]
    fn last_finger_tapping_up_after_a_gesture_does_not_click() {
        let mut r = Rig::shown();
        r.down(1, 100.0, 100.0);
        r.down(2, 200.0, 100.0);
        r.t += TAP_TIME;
        r.up(2, 200.0, 100.0);
        r.t += 0.05;
        r.up(1, 100.0, 100.0);
        r.wait(0.5);
        assert!(r.buttons().is_empty());
    }

    #[test]
    fn tap_click_pan_drag_tap_click_is_exactly_two_clicks() {
        // DIMLINEAR: click, pan elsewhere with two fingers, drag the crosshair, click again.
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.t += 0.15;
        r.down(1, 110.0, 110.0);
        r.down(2, 300.0, 110.0);
        for i in 1..=10 {
            r.t += 0.02;
            r.mv(1, 110.0 + 20.0 * i as f32, 110.0);
            r.mv(2, 300.0 + 20.0 * i as f32, 110.0);
        }
        r.up(1, 310.0, 110.0);
        r.up(2, 500.0, 110.0);
        r.wait(0.5);
        r.drag(Pos2::new(500.0, 400.0), Vec2::new(-150.0, 80.0));
        r.wait(0.5);
        r.tap(505.0, 400.0);
        r.wait(0.5);
        let b = r.buttons();
        assert_eq!(r.clicks(), 2, "{b:?}");
        assert_eq!(b.first().map(|x| x.1), Some(CENTRE));
        assert_eq!(b.last().map(|x| x.1), Some(Pos2::new(250.0, 380.0)));
    }

    #[test]
    fn lone_pointer_events_during_and_just_after_a_canvas_touch_are_dropped() {
        let mut m = TouchMouse::default();
        let mut run = |events: Vec<Event>, t: f64| {
            let mut ev = events;
            m.filter(&mut ev, t, Some(CANVAS), &on_canvas);
            ev
        };
        let p = Pos2::new(600.0, 500.0);
        run(vec![button(p, true), Rig::touch(1, TouchPhase::Start, p)], 1.0);
        assert!(run(vec![button(p, true)], 1.05).iter().all(|e| !matches!(e, Event::PointerButton { .. })));
        run(vec![button(p, false), Event::PointerGone, Rig::touch(1, TouchPhase::End, p)], 1.1);
        let late = run(vec![button(p, false), Event::PointerMoved(p)], 1.2);
        assert!(late.is_empty(), "{late:?}");
        let mouse = vec![Event::PointerMoved(Pos2::new(5.0, 5.0))];
        assert_eq!(run(mouse.clone(), 2.0), mouse, "mouse input after the quiet time passes");
    }

    #[test]
    fn a_menu_tap_right_after_a_canvas_touch_passes_through() {
        let mut m = TouchMouse::default();
        let p = Pos2::new(100.0, 100.0);
        let mut ev = vec![button(p, true), Rig::touch(1, TouchPhase::Start, p)];
        m.filter(&mut ev, 1.0, Some(CANVAS), &above_panel);
        let mut ev = vec![button(p, false), Event::PointerGone, Rig::touch(1, TouchPhase::End, p)];
        m.filter(&mut ev, 1.05, Some(CANVAS), &above_panel);
        let menu = Pos2::new(50.0, 550.0);
        let press = button(menu, true);
        let mut ev = vec![press.clone(), Rig::touch(2, TouchPhase::Start, menu)];
        m.filter(&mut ev, 1.1, Some(CANVAS), &above_panel);
        assert!(ev.contains(&press));
    }

    #[test]
    fn touches_off_the_canvas_and_mouse_input_pass_through() {
        let mut m = TouchMouse::default();
        let pos = Pos2::new(50.0, 550.0);
        let press = button(pos, true);
        let mut ev = vec![press.clone(), Rig::touch(1, TouchPhase::Start, pos)];
        m.filter(&mut ev, 1.0, Some(CANVAS), &above_panel);
        assert!(ev.contains(&press));
        let mut mouse = vec![Event::PointerMoved(Pos2::new(10.0, 10.0)), press.clone(), Event::PointerGone];
        let before = mouse.clone();
        let mut m = TouchMouse::default();
        m.filter(&mut mouse, 1.0, Some(CANVAS), &above_panel);
        assert_eq!(mouse, before);
    }

    #[test]
    fn gate_stops_finger_pointer_events_and_emulated_mouse_events() {
        let mut g = NativeGate::default();
        assert!(g.admit(DomEvent::Mouse, 1.0), "mouse with no touch");
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.0));
        assert!(!g.admit(DomEvent::Pointer { touch: true }, 2.0));
        assert!(g.admit(DomEvent::Touch, 2.0));
        assert!(!g.admit(DomEvent::Mouse, 2.5), "emulated after a touch");
        assert!(g.admit(DomEvent::Pointer { touch: false }, 2.5), "a real mouse's pointer events pass");
        assert!(g.admit(DomEvent::Mouse, 3.5));
    }

    #[test]
    fn gate_leaves_a_pen_to_its_pointer_events_where_its_touches_look_like_a_fingers() {
        let mut g = NativeGate::default();
        for _ in ["down", "move", "up"] {
            assert!(g.admit(DomEvent::Pen, 1.0));
            assert!(!g.admit(DomEvent::Touch, 1.0));
        }
        // A finger after the pen is a finger again.
        assert!(!g.admit(DomEvent::Pointer { touch: true }, 1.1));
        assert!(g.admit(DomEvent::Touch, 1.1));
    }

    #[test]
    fn gate_leaves_a_stylus_to_its_pointer_events() {
        let mut g = NativeGate::default();
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.0), "the pen's pointerdown");
        assert!(!g.admit(DomEvent::StylusTouch, 1.0), "the pen's touchstart");
        assert!(!g.admit(DomEvent::StylusTouch, 1.05), "the pen's touchend");
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.05), "the pen's pointerup");
        assert!(g.admit(DomEvent::Mouse, 1.1), "a stylus touch is not a finger's, so mouse events still pass");
    }
}
