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
//! gone on end, at the finger), right before them, and the browser's own pointer events for the
//! touch (`pointerdown`, `pointerup`), each delivered alone in a frame of its own, plus any mouse
//! events the browser emulates after the touch. [`NativeGate`] decides which browser events reach
//! the backend at all: the browser's pointer events for touches, a stylus's touch events (a stylus
//! points where it is, through its own pointer events), and emulated mouse events right after a
//! touch, do not. [`TouchMouse::filter`] then drops the synthesized pointer events of canvas touch
//! sequences and appends its own pointer events at the crosshair instead; every other pointer event
//! is a real mouse's or pen's.
//!
//! The native backend ([`TouchMouse::native`]) makes only the first two streams, and its pointer
//! events follow their touch event instead of preceding it. They are at the touch, but the release of
//! a lift is where the pointer was before it. Only the first finger has them, and once that has lifted
//! whichever finger moves or lifts next. On X11 winit also moves the cursor to the first finger right
//! before each of its touch events; that move is dropped.
//! Any other pointer event there is a real mouse's, and the crosshair follows it over the canvas.
//!
//! What a tap does waits for the double-tap window, so a mouse, a pen, a key or a touch on a control
//! that comes meanwhile would act before it. Each makes the tap act first, and comes after it
//! ([`TouchMouse::pass`]).
//!
//! Touch sequences that start off the canvas, pen contacts ([`TouchMouse::classify`]) and mouse
//! input pass through unchanged.

use std::collections::VecDeque;

use cadcraft_engine::OnScreen;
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
/// Mouse events this soon after a touch event (seconds), with no mouse or pen pointer event in
/// between, are the browser's emulation of it.
pub const COMPAT_TIME: f64 = 1.0;

/// One of the touches a browser touch event changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    /// The touch's id, as [`egui::TouchId`] has it.
    pub id: u64,
    /// Whether it is a stylus, where the browser says (`touchType`).
    pub stylus: Option<bool>,
}

/// A browser event on the canvas, as [`NativeGate`] sorts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomEvent<'a> {
    /// `touchstart` (`start`), `touchmove`, `touchend`, `touchcancel`, with the touches it changed.
    Touch { start: bool, contacts: &'a [Contact] },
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
/// are stopped. A stylus reaches it as pointer events only: touch events of nothing but styluses
/// are stopped, and [`Self::is_pen`] tells the styluses in the others.
#[derive(Clone, Debug, Default)]
pub struct NativeGate {
    /// When the last touch event was, if the mouse events that follow may be its emulation.
    last_touch: Option<f64>,
    /// The last pointer event for a finger or a pen was a pen's. A browser sends a `touchstart`
    /// right after the pointer event it belongs to, so a touch that starts then is the pen's. This
    /// is for browsers that don't say what a touch is ([`Contact::stylus`] is `None`): there all the
    /// touches one `touchstart` brings are taken for the same, so of a pen and a finger that land in
    /// one event, one is sorted wrong until it lifts.
    pen: bool,
    /// The latest touches that started as a stylus's, kept after they end: the app asks a frame
    /// later.
    pens: Vec<u64>,
}

impl NativeGate {
    /// More than the styluses that can touch between two frames.
    const PENS_KEPT: usize = 32;

    /// Whether the event `e` at time `now` (seconds) reaches the backend.
    pub fn admit(&mut self, e: DomEvent<'_>, now: f64) -> bool {
        match e {
            DomEvent::Pen => {
                self.pen = true;
                // The browser sends a mouse event it did not emulate after its pointer event.
                self.last_touch = None;
                true
            }
            DomEvent::Touch { start, contacts } => {
                if start {
                    contacts.iter().for_each(|c| self.start(*c));
                }
                let finger = contacts.iter().any(|c| !self.is_pen(c.id));
                if finger {
                    self.last_touch = Some(now);
                }
                finger
            }
            DomEvent::Pointer { touch: true } => {
                self.pen = false;
                self.last_touch = Some(now);
                false
            }
            DomEvent::Pointer { touch: false } => {
                self.last_touch = None;
                true
            }
            DomEvent::Mouse => self.last_touch.is_none_or(|t| now - t > COMPAT_TIME),
        }
    }

    fn start(&mut self, c: Contact) {
        self.pens.retain(|p| *p != c.id);
        if c.stylus.unwrap_or(self.pen) {
            if self.pens.len() >= Self::PENS_KEPT {
                self.pens.remove(0);
            }
            self.pens.push(c.id);
        }
    }

    /// Whether the touch with this id is a stylus's.
    pub fn is_pen(&self, id: u64) -> bool {
        self.pens.contains(&id)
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

/// What two fingers did to the view: zoomed about `from`, then moved by `pan` (points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// Where the midpoint of the fingers was.
    pub from: Pos2,
    pub pan: Vec2,
    pub zoom: f32,
}

/// A finger down.
#[derive(Clone, Copy, Debug)]
struct Finger {
    id: TouchId,
    /// Where it landed.
    start: Pos2,
    at: Pos2,
}

/// An event waiting for its frame.
#[derive(Clone, Debug)]
struct Queued {
    event: Event,
    /// The virtual mouse's own, for the drawing it was made on; otherwise the backend's.
    ours: bool,
}

/// A pen the backend reports as touches.
#[derive(Clone, Copy, Debug)]
struct Pen {
    id: TouchId,
    /// Touching, rather than hovering.
    down: bool,
    /// Lifted in the frame being filtered, with no hover after that: forgotten at its end.
    lifted: bool,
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
    /// When a held right-click ends. It is released where the crosshair is by then: if a real mouse
    /// has moved the crosshair away meanwhile, egui sees a drag, not a click.
    right_until: Option<f64>,
    /// The time of the frame being filtered.
    now: f64,
    /// The last sequence was a foreground control's: the pointer goes back to the crosshair.
    away: bool,
    /// A touch closed the open menu.
    dismissed: bool,
    /// Native backend: where the pointer events that may follow a touch are, and whether they pass.
    echo: Option<(Pos2, bool)>,
    /// The touch the backend makes pointer events of (`None`: of any), and where it last put the pointer.
    primary: Option<TouchId>,
    backend_pointer: Option<Pos2>,
    mode: Mode,
    /// The fingers down.
    fingers: Vec<Finger>,
    /// The window lost focus with those fingers down, so they may never be reported to lift.
    lost: bool,
    /// The pens touching or hovering, and those that hovered and left range, which nothing reports
    /// ([`Self::classify`]).
    pens: Vec<Pen>,
    /// The drawing and space on screen, and whether they changed since the last frame.
    drawing: Option<OnScreen>,
    switched: bool,
    /// The last frame filtered got a button event of the virtual mouse's own.
    clicked: bool,
    seq: Option<Seq>,
    /// What the fingers of a gesture did that the view has not followed yet: they may be a tap.
    motion: Option<Motion>,
    /// What the view is to follow in the frame being filtered.
    motions: Vec<Motion>,
    /// When the last tap lifted.
    last_tap: Option<f64>,
    /// A tap's click waiting out the double-tap window: when it fires.
    pending: Option<f64>,
    out: VecDeque<Queued>,
    /// The virtual mouse's button egui has seen go down and not up.
    held: Option<PointerButton>,
    modifiers: Modifiers,
    /// The touch event being filtered ended a canvas sequence.
    ended_on_canvas: bool,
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
            primary: None,
            backend_pointer: None,
            mode: Mode::Idle,
            fingers: Vec::new(),
            lost: false,
            pens: Vec::new(),
            drawing: None,
            switched: false,
            clicked: false,
            seq: None,
            motion: None,
            motions: Vec::new(),
            last_tap: None,
            pending: None,
            out: VecDeque::new(),
            held: None,
            modifiers: Modifiers::default(),
            ended_on_canvas: false,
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

    /// Whether the touch in progress points where it is: fingers that started off the canvas, which
    /// belong to whatever they landed on (a panel, a menu) and never navigate the drawing, or a pen
    /// with no finger down before it.
    pub fn passing(&self) -> bool {
        self.mode == Mode::Pass || (self.mode == Mode::Idle && self.pens.iter().any(|p| p.down))
    }

    /// Whether two or more fingers on the canvas are making a gesture (pinch, two-finger pan).
    pub fn gesturing(&self) -> bool {
        self.mode == Mode::Canvas && self.seq.is_some_and(|s| s.class == Class::Gesture)
    }

    /// Whether the fingers of [`Self::gesturing`] move the view: not while they may still be a
    /// two-finger tap.
    pub fn navigating(&self) -> bool {
        self.gesturing() && self.seq.is_some_and(|s| !s.may_tap(self.now))
    }

    /// What the fingers of gestures did since the last call that the view has not followed yet, oldest
    /// first. While two fingers may still be a tap ([`Self::navigating`]) it is held back; a tap's is
    /// dropped.
    pub fn take_motions(&mut self) -> Vec<Motion> {
        std::mem::take(&mut self.motions)
    }

    /// Whether any finger is down, on the canvas or off it.
    pub fn touching(&self) -> bool {
        self.mode != Mode::Idle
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
    /// window, a touch that may become a hold or a long press, two fingers whose motion waits until
    /// they are no tap ([`Self::navigating`]), or queued pointer events).
    pub fn busy(&self) -> bool {
        let holding = |s: Seq| s.class == Class::Open && (s.double || (!s.silent && s.moved <= SLOP));
        let waiting = self.gesturing() && !self.navigating();
        waiting || self.pending.is_some() || self.right_until.is_some() || !self.out.is_empty() || self.seq.is_some_and(holding)
    }

    /// Put the pointer back on the crosshair after a touch on a foreground control, so the
    /// crosshair stays on screen. Call it before [`Self::filter`] on frames with no menu open: a
    /// pointer moving over an open menu would change what it shows.
    pub fn restore_pointer(&mut self) {
        if self.mode == Mode::Idle && !self.passing() && std::mem::take(&mut self.away) {
            self.show();
        }
    }

    /// Say which drawing and space is on screen, before [`Self::filter`]: what a gesture on one has
    /// still to do is not done to the next.
    pub fn set_drawing(&mut self, drawing: Option<OnScreen>) {
        self.switched |= self.drawing != drawing;
        self.drawing = drawing;
    }

    /// Whether this frame has a button event of the virtual mouse's own, made for another drawing or
    /// space than `shown`: a command of the same frame changed what is on screen after
    /// [`Self::filter`] ran.
    pub fn clicked_on_another(&self, shown: Option<&OnScreen>) -> bool {
        self.clicked && self.drawing.as_ref() != shown
    }

    /// Whether the touches in progress are on `shown`, which a command may have changed since
    /// [`Self::filter`].
    pub fn is_on(&self, shown: Option<&OnScreen>) -> bool {
        self.drawing.as_ref() == shown
    }

    /// Note which touches in `events` are a pen's, before [`Self::filter`]. A pen is asked about from
    /// its first event on, hovering included, and stays one until it lifts, as `is_pen` may no longer
    /// know it (`None`) by the frame that brings its touch. A touch `is_pen` never knew is a finger's.
    ///
    /// Nothing reports that a hovering pen has left without touching, so it stays in the list, and
    /// Windows promises an id to one pointer only for as long as that pointer is in range. A touch
    /// that starts with an id in the list is therefore asked about again: it is a finger if `is_pen`
    /// says so, and the pen if `is_pen` gives no answer. So a finger that got such an id and has no
    /// answer is taken for the pen and presses where it is.
    pub fn classify(&mut self, events: &[Event], is_pen: &dyn Fn(u64) -> Option<bool>) {
        const PENS_KEPT: usize = 8;
        for e in events {
            let Event::Touch { id, phase: TouchPhase::Start | TouchPhase::Move, .. } = e else { continue };
            let start = matches!(e, Event::Touch { phase: TouchPhase::Start, .. });
            // The gate knows a web touch however late it is asked, so there its answer always stands.
            if start && (self.backend == Backend::Web || is_pen(id.0) == Some(false)) {
                self.pens.retain(|p| p.id != *id);
            }
            let finger = !start && self.fingers.iter().any(|f| f.id == *id);
            if !finger && !self.is_pen(*id) && is_pen(id.0) == Some(true) {
                // The oldest has most likely left range, which nothing reports.
                if self.pens.len() >= PENS_KEPT {
                    self.pens.remove(0);
                }
                self.pens.push(Pen { id: *id, down: false, lifted: false });
            }
        }
    }

    fn is_pen(&self, id: TouchId) -> bool {
        self.pens.iter().any(|p| p.id == id)
    }

    fn enqueue(&mut self, event: Event, ours: bool) {
        self.out.push_back(Queued { event, ours });
    }

    /// Queue an event of the virtual mouse's own.
    fn queue(&mut self, event: Event) {
        self.enqueue(event, true);
    }

    /// Move egui's pointer to the crosshair, if there is one.
    fn show(&mut self) {
        if let Some(c) = self.crosshair {
            self.pointer = Pointer::Touch;
            self.queue(Event::PointerMoved(c));
        }
    }

    /// Drop all the virtual mouse has still to do; the fingers on the canvas do nothing more. A button
    /// egui has seen go down comes up now, and the pointer is gone; true if there was one. Egui may
    /// count that as a click of the canvas, which drops it: the press was on another drawing
    /// ([`crate::canvas`]'s `ownership`).
    fn abandon(&mut self, events: &mut Vec<Event>) -> bool {
        self.pending = None;
        self.right_until = None;
        self.last_tap = None;
        self.motion = None;
        if let Some(seq) = self.seq.as_mut() {
            seq.class = Class::Done;
        }
        let queued = self.out.len();
        self.out.retain(|q| !q.ours);
        let held = self.held.take();
        if let (Some(button), Some(pos)) = (held, self.crosshair) {
            events.push(Event::PointerButton { pos, button, pressed: false, modifiers: self.modifiers });
            events.push(Event::PointerGone);
        }
        // Egui's pointer may not be on the crosshair any more.
        self.away |= self.pointer == Pointer::Touch && (held.is_some() || self.out.len() < queued);
        held.is_some()
    }

    /// No drawing is on screen: drop the crosshair and everything that would act at it. The next
    /// drawing's first touch shows it again.
    fn leave(&mut self, events: &mut Vec<Event>) {
        let gone = self.abandon(events);
        self.away = false;
        self.crosshair = None;
        if std::mem::take(&mut self.pointer) == Pointer::Touch && !gone && !self.passing() {
            events.push(Event::PointerGone);
        }
    }

    /// The window lost focus: the touches down may never be reported to lift. They do nothing more,
    /// and the next touch is a new sequence.
    fn lose_contacts(&mut self) {
        self.pens.iter_mut().for_each(|p| p.down = false);
        self.lost = !self.fingers.is_empty();
        if let Some(seq) = self.seq.as_mut() {
            let was = std::mem::replace(&mut seq.class, Class::Done);
            self.last_tap = None;
            self.motion = None;
            if let Class::Press(b) = was {
                self.button(b, false);
            }
        }
    }

    /// Rewrite one frame's `events` at time `now` (seconds). `target` says what a touch starting
    /// at a point lands on; `canvas` bounds the crosshair, and is `None` while no drawing is on
    /// screen.
    pub fn filter(&mut self, events: &mut Vec<Event>, now: f64, canvas: Option<Rect>, target: &dyn Fn(Pos2) -> Target) {
        self.now = now;
        self.clicked = false;
        self.motions.clear();
        let input = std::mem::take(events);
        let switched = std::mem::take(&mut self.switched);
        if canvas.is_none() {
            self.leave(events);
        } else if switched {
            self.abandon(events);
        }
        // Web backend: pointer events that a touch event right after them may have made.
        let mut held: Vec<Event> = Vec::new();
        let mut input = input.into_iter().peekable();
        while let Some(e) = input.next() {
            if is_synthesized_pointer(&e) {
                match self.backend {
                    Backend::Web => held.push(e),
                    // X11: the cursor put at the touch that follows, which says it all.
                    Backend::Native if precedes_touch(&e, input.peek()) => self.note_backend_pointer(&e),
                    Backend::Native => match self.echo.filter(|(at, _)| is_echo(&e, *at)) {
                        // Queued, so the pointer is gone a frame after the release: the drawing
                        // reads a click's position from where the pointer is.
                        Some((_, true)) => self.pass_touch(e),
                        Some((_, false)) => {}
                        None => {
                            self.echo = None;
                            self.note_backend_pointer(&e);
                            self.mouse(events, e, target);
                        }
                    },
                }
                continue;
            }
            self.echo = None;
            // What a key does comes after the tap before it.
            if is_typed(&e) {
                held.drain(..).for_each(|e| self.mouse(events, e, target));
                if !matches!(e, Event::Key { pressed: false, .. }) {
                    self.fire_pending();
                    self.last_tap = None;
                }
                self.pass(events, e);
                continue;
            }
            let Event::Touch { id, phase, pos, .. } = e else {
                held.drain(..).for_each(|e| self.mouse(events, e, target));
                match e {
                    // A button the backend never makes of a touch.
                    Event::PointerButton { .. } => {
                        self.mouse(events, e, target);
                        continue;
                    }
                    Event::ModifiersChanged(m) => self.modifiers = m,
                    Event::WindowFocused(false) => {
                        self.lose_contacts();
                        // As egui does: the web backend does not report the keys let go elsewhere.
                        self.modifiers = Modifiers::default();
                    }
                    _ => {}
                }
                events.push(e);
                continue;
            };
            let made = held.split_off(held.len().saturating_sub(made_by_touch(&held, phase)));
            held.drain(..).for_each(|e| self.mouse(events, e, target));
            let primary = self.follow_primary(id, phase, pos);
            if self.is_pen(id) {
                self.pen(id, phase);
                match self.backend {
                    // The browser's pointer events for the pen say all it does, so what the backend
                    // made of its touch is dropped. The backend makes pointer events only at the
                    // first touch down: those not at the pen's position are at a finger, and are left
                    // for the finger's touch event if one follows.
                    Backend::Web if made.iter().any(|e| *e != Event::PointerGone && is_echo(e, pos)) => {}
                    Backend::Web => held = made,
                    Backend::Native => {
                        self.echo = primary.map(|at| (at, true));
                        events.push(e);
                    }
                }
                continue;
            }
            self.touch(id, phase, pos, now, canvas, target);
            let ours = self.mode == Mode::Canvas || self.ended_on_canvas;
            self.ended_on_canvas = false;
            match self.backend {
                Backend::Web if ours => {}
                Backend::Web => made.into_iter().for_each(|e| self.pass_touch(e)),
                Backend::Native => self.echo = primary.map(|at| (at, !ours)),
            }
            events.push(e);
        }
        self.echo = None;
        held.drain(..).for_each(|e| self.mouse(events, e, target));
        self.pens.retain(|p| !p.lifted);
        if self.navigating() {
            self.motions.extend(self.motion.take());
        }
        self.expire(now);
        self.drain(events);
    }

    fn note_backend_pointer(&mut self, e: &Event) {
        match e {
            Event::PointerMoved(p) => self.backend_pointer = Some(*p),
            Event::PointerGone => self.backend_pointer = None,
            _ => {}
        }
    }

    /// The touch event of `id` at `pos`: where the backend's pointer events for it are, if it makes any
    /// (see the module docs).
    fn follow_primary(&mut self, id: TouchId, phase: TouchPhase, pos: Pos2) -> Option<Pos2> {
        let first = self.lost || (self.fingers.is_empty() && !self.pens.iter().any(|p| p.down));
        if phase == TouchPhase::Start && first {
            self.primary = None;
        }
        if self.primary.is_some_and(|primary| primary != id) {
            return None;
        }
        match phase {
            TouchPhase::Start => (self.primary, self.backend_pointer) = (Some(id), Some(pos)),
            TouchPhase::Move => self.backend_pointer = Some(pos),
            TouchPhase::End | TouchPhase::Cancel => {
                self.primary = None;
                return Some(self.backend_pointer.take().unwrap_or(pos));
            }
        }
        Some(pos)
    }

    /// Hand on a pointer event the backend made of a touch that points where it is. All are queued, so
    /// the pointer is gone a frame after a release: egui's readers ask where the pointer is for where
    /// a click was.
    fn pass_touch(&mut self, e: Event) {
        self.enqueue(e, false);
    }

    /// Hand on an event that is not the virtual mouse's own, after whatever is still queued for the
    /// crosshair.
    fn pass(&mut self, events: &mut Vec<Event>, e: Event) {
        if self.out.is_empty() {
            events.push(e);
        } else {
            self.enqueue(e, false);
        }
    }

    /// Hand on a real mouse's pointer event: the crosshair is where the mouse is. A tap still waiting
    /// out its window clicks first, where the crosshair was when the finger lifted.
    fn mouse(&mut self, events: &mut Vec<Event>, e: Event, target: &dyn Fn(Pos2) -> Target) {
        if self.mode == Mode::Idle && e != Event::PointerGone {
            self.fire_pending();
            self.last_tap = None;
        }
        match e {
            _ if self.mode != Mode::Idle => {}
            Event::PointerMoved(p) if target(p) != Target::Foreground => {
                self.crosshair = Some(p);
                self.pointer = Pointer::Mouse;
            }
            Event::PointerMoved(_) | Event::PointerGone => self.pointer = Pointer::Gone,
            _ => {}
        }
        self.pass(events, e);
    }

    /// A pen's touch event. The native backend makes pointer events of it, at the pen: with no
    /// finger down before it, the pen has the pointer until it lifts.
    fn pen(&mut self, id: TouchId, phase: TouchPhase) {
        let native = self.backend == Backend::Native;
        let Some(pen) = self.pens.iter_mut().find(|p| p.id == id) else { return };
        match phase {
            TouchPhase::Start => {
                (pen.down, pen.lifted) = (native, false);
                if native && self.mode == Mode::Idle {
                    self.away = false;
                    self.fire_pending();
                    self.last_tap = None;
                }
            }
            // It hovers on after a lift in the same frame.
            TouchPhase::Move => pen.lifted = false,
            TouchPhase::End | TouchPhase::Cancel => {
                (pen.down, pen.lifted) = (false, true);
                if native && self.mode == Mode::Idle {
                    self.away = self.pointer != Pointer::Gone;
                }
            }
        }
    }

    fn touch(&mut self, id: TouchId, phase: TouchPhase, pos: Pos2, now: f64, canvas: Option<Rect>, target: &dyn Fn(Pos2) -> Target) {
        match phase {
            TouchPhase::Start => {
                if std::mem::take(&mut self.lost) {
                    self.fingers.clear();
                    self.mode = Mode::Idle;
                    self.seq = None;
                }
                if self.fingers.is_empty() {
                    let target = match canvas {
                        // The pointer is at the pen.
                        _ if self.pens.iter().any(|p| p.down) => Target::Foreground,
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
                if !self.fingers.iter().any(|f| f.id == id) {
                    self.fingers.push(Finger { id, start: pos, at: pos });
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
                self.follow(id, pos);
                if self.mode == Mode::Canvas {
                    self.moved(id, pos, now, canvas);
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                self.stray(id, pos);
                if phase == TouchPhase::Cancel {
                    self.stir();
                } else {
                    self.follow(id, pos);
                }
                self.fingers.retain(|f| f.id != id);
                if self.mode == Mode::Canvas && self.seq.is_some_and(|s| s.primary == id) {
                    self.lift(pos, now, phase == TouchPhase::Cancel, canvas);
                }
                if self.fingers.is_empty() {
                    if self.mode == Mode::Canvas {
                        if self.seq.is_some_and(|s| s.two_finger_tap(now)) {
                            self.act_at_once(Gesture::TwoFingerTap);
                        } else if self.gesturing() {
                            self.motions.extend(self.motion.take());
                        }
                        self.motion = None;
                        self.ended_on_canvas = true;
                    } else if self.mode == Mode::Pass {
                        // Its lift takes egui's pointer away.
                        self.away = self.pointer != Pointer::Gone;
                    }
                    self.mode = Mode::Idle;
                    self.seq = None;
                    self.lost = false;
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
        let double = !silent && self.last_tap.is_some_and(|t| now - t <= DOUBLE_TIME);
        if !double {
            self.fire_pending();
            self.last_tap = None;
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
        if self.fingers.iter().any(|f| f.id == id && f.start.distance(pos) > SLOP) {
            self.stir();
        }
    }

    /// The midpoint of the fingers and their mean distance from it.
    fn spread(&self) -> (Pos2, f32) {
        let n = self.fingers.len().max(1) as f32;
        let center = (self.fingers.iter().fold(Vec2::ZERO, |sum, f| sum + f.at.to_vec2()) / n).to_pos2();
        (center, self.fingers.iter().map(|f| f.at.distance(center)).sum::<f32>() / n)
    }

    /// Finger `id` is at `pos`: what that does to the view, when it is one of a gesture's.
    fn follow(&mut self, id: TouchId, pos: Pos2) {
        let (from, before) = self.spread();
        let Some(finger) = self.fingers.iter_mut().find(|f| f.id == id) else { return };
        finger.at = pos;
        if self.fingers.len() < 2 || !self.gesturing() {
            return;
        }
        let (to, after) = self.spread();
        let motion = self.motion.get_or_insert(Motion { from, pan: Vec2::ZERO, zoom: 1.0 });
        motion.pan += to - from;
        // Fingers on one spot have no spread to compare.
        if before > 1.0 && after > 1.0 {
            motion.zoom *= after / before;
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
        if !cancelled && let Some(seq) = self.seq {
            // What a frame just before the lift would have done.
            self.hold_double(now);
            self.moved(seq.primary, pos, now, canvas);
        }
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
                        // Double taps are unbound.
                        self.fire_pending();
                        self.act_at_once(Gesture::Tap);
                    }
                    self.last_tap = None;
                } else if !seq.silent {
                    self.pending = Some(now + DOUBLE_TIME);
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
        self.queue(Event::PointerMoved(c));
    }

    /// End a held right-click.
    fn release_right(&mut self) {
        if self.right_until.take().is_some() {
            self.button(PointerButton::Secondary, false);
        }
    }

    fn button(&mut self, button: PointerButton, pressed: bool) {
        let Some(pos) = self.crosshair else { return };
        self.queue(Event::PointerButton { pos, button, pressed, modifiers: self.modifiers });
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

    /// Recognise a double tap's second touch held past [`TAP_TIME`].
    fn hold_double(&mut self, now: f64) {
        if let Some(mut seq) = self.seq
            && seq.double
            && seq.class == Class::Open
            && now - seq.start_time >= TAP_TIME
        {
            seq.class = self.act_hold();
            self.seq = Some(seq);
        }
    }

    /// Recognise a double tap's second touch held and a finger held still past
    /// [`LONG_PRESS_TIME`]; end a held right-click; fire a waiting tap once its window has passed,
    /// unless a touch that may continue the double tap is still down.
    fn expire(&mut self, now: f64) {
        self.hold_double(now);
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
        while let Some(next) = self.out.front() {
            if matches!(next.event, Event::PointerButton { .. }) {
                if buttons > 0 {
                    break;
                }
                buttons += 1;
            }
            let Some(Queued { event, ours }) = self.out.pop_front() else { break };
            let mut released = false;
            if let Event::PointerButton { pos, button, pressed, .. } = event {
                events.push(Event::PointerMoved(pos));
                released = !pressed;
                if ours {
                    self.clicked = true;
                    self.held = pressed.then_some(button);
                }
            }
            events.push(event);
            if released {
                break;
            }
        }
    }
}

impl Seq {
    /// Whether this touch, all its fingers now lifted, was a two-finger tap.
    fn two_finger_tap(&self, now: f64) -> bool {
        self.class == Class::Gesture && self.may_tap(now)
    }

    /// Whether two fingers lifting now would make a tap.
    fn may_tap(&self, now: f64) -> bool {
        self.still && !self.silent && now - self.start_time < TAP_TIME
    }

    /// Whether this finger, not yet a drag, has been held still long enough for a long press.
    fn long_press(&self, now: f64) -> bool {
        !self.double && !self.silent && self.moved <= SLOP && now - self.start_time >= LONG_PRESS_TIME
    }
}

/// How many of the last pointer `events` the web backend made for the touch event of `phase` right
/// after them: none for the second and later touches of one browser event, nor for a cancelled one,
/// for which it makes no pointer events.
fn made_by_touch(events: &[Event], phase: TouchPhase) -> usize {
    let button = |e: &Event, down: bool| matches!(e, Event::PointerButton { pressed, .. } if *pressed == down);
    match (phase, events) {
        (TouchPhase::Start, [.., e]) if button(e, true) => 1,
        (TouchPhase::Move, [.., Event::PointerMoved(_)]) => 1,
        (TouchPhase::End, [.., e, Event::PointerGone]) if button(e, false) => 2,
        _ => 0,
    }
}

/// Whether `e` is keyboard input, or a clipboard event of a key.
fn is_typed(e: &Event) -> bool {
    matches!(e, Event::Key { .. } | Event::Text(_) | Event::Ime(_) | Event::Copy | Event::Cut | Event::Paste(_))
}

/// Whether `e` puts the pointer where the touch event after it is.
fn precedes_touch(e: &Event, next: Option<&Event>) -> bool {
    matches!((e, next), (Event::PointerMoved(p), Some(Event::Touch { pos, .. })) if p == pos)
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
        /// The backend's `events` for a browser touch event about finger `id`.
        fn touches(&mut self, id: u64, start: bool, events: Vec<Event>) {
            self.dom(DomEvent::Touch { start, contacts: &[Contact { id, stylus: None }] }, events);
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
            self.touches(id, true, vec![button(at, true), Self::touch(id, TouchPhase::Start, pos)]);
        }
        fn mv(&mut self, id: u64, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            if self.primary.is_some_and(|(p, _)| p == id) {
                self.primary = Some((id, pos));
            }
            let at = self.primary_pos(id, pos);
            self.touches(id, false, vec![Event::PointerMoved(at), Self::touch(id, TouchPhase::Move, pos)]);
        }
        fn up(&mut self, id: u64, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            self.dom(DomEvent::Pointer { touch: true }, vec![button(pos, false)]);
            let at = self.primary_pos(id, pos);
            self.touches(id, false, vec![button(at, false), Event::PointerGone, Self::touch(id, TouchPhase::End, pos)]);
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
        /// Every event of any button that reached egui so far: (pressed, pos).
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
        let one_click = vec![(true, CENTRE), (false, CENTRE)];
        assert_eq!(right(&r), one_click);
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
        assert_eq!(right(&r), one_click, "no second right-click");
        assert_eq!(r.buttons(), one_click, "and no other button");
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
        assert_eq!(r.out, vec![Event::PointerGone], "a frame after the release");
        r.m.restore_pointer();
        r.frame(Vec::new());
        assert_eq!(r.out, vec![Event::PointerGone, Event::PointerMoved(CENTRE)]);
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

    /// A lift says where the finger went after its last move, and the release the backend makes of it is
    /// where that move was.
    #[test]
    fn a_native_lift_past_the_last_move_is_no_mouse() {
        let past = Vec2::new(0.5, 0.25);
        let lift = |last: Pos2| {
            let mut ev = native(TouchPhase::End, last);
            ev[0] = Rig::touch(3, TouchPhase::End, last + past);
            ev
        };
        let rest = |m: &mut TouchMouse, t: f64| (0..40).flat_map(|i| native_frame(m, t + 0.016 * f64::from(i), Vec::new())).collect::<Vec<_>>();
        let (at, panel) = (Pos2::new(100.0, 100.0), Pos2::new(50.0, 550.0));
        let mut m = TouchMouse::native();
        native_tap(&mut m, 1.0, at);
        // Two taps are a double click, not two clicks as they lift.
        for t in [3.0, 3.15] {
            native_frame(&mut m, t, native(TouchPhase::Start, at));
            let ev = native_frame(&mut m, t + 0.05, lift(at));
            assert!(!ev.contains(&Event::PointerGone) && !presses(&ev).iter().any(|p| p.1 != CENTRE), "{ev:?}");
            assert!(t > 3.1 || presses(&ev).is_empty(), "the first waits: {ev:?}");
        }
        rest(&mut m, 3.3);
        // A drag leaves the crosshair to click at.
        native_frame(&mut m, 5.0, native(TouchPhase::Start, at));
        native_frame(&mut m, 5.2, native(TouchPhase::Move, at + Vec2::new(50.0, 0.0)));
        native_frame(&mut m, 5.3, lift(at + Vec2::new(50.0, 0.0)));
        let aimed = CENTRE + Vec2::new(50.0, 0.0) + past;
        assert_eq!(m.crosshair(), Some(aimed));
        assert_eq!(presses(&native_tap(&mut m, 6.0, at)), vec![(true, aimed), (false, aimed)]);
        // On a panel the release passes, where the press was.
        let mut ev = native_frame(&mut m, 8.0, native(TouchPhase::Start, panel));
        ev.extend(native_frame(&mut m, 8.1, lift(panel)));
        ev.extend(rest(&mut m, 8.2));
        assert_eq!(presses(&ev), vec![(true, panel), (false, panel)]);
        assert_eq!(ev.last(), Some(&Event::PointerGone));
        // One of two fingers: nothing of it reaches egui.
        let other = at + Vec2::new(90.0, 0.0);
        native_frame(&mut m, 10.0, native(TouchPhase::Start, at));
        native_frame(&mut m, 10.1, vec![Rig::touch(4, TouchPhase::Start, other)]);
        let ev = native_frame(&mut m, 10.5, lift(at));
        assert!(presses(&ev).is_empty() && !ev.contains(&Event::PointerGone), "{ev:?}");
    }

    /// Once the finger that had the pointer events has lifted, egui-winit makes them of any other: its
    /// moves, and a release if it moved.
    #[test]
    fn whichever_native_finger_lifts_first_the_crosshair_stays() {
        let (a, b) = (Pos2::new(300.0, 300.0), Pos2::new(400.0, 300.0));
        for first_lifts_first in [true, false] {
            for moves in [false, true] {
                let mut m = TouchMouse::native();
                native_tap(&mut m, 1.0, a);
                let mut ev = native_frame(&mut m, 3.0, native(TouchPhase::Start, a));
                ev.extend(native_frame(&mut m, 3.02, vec![Rig::touch(4, TouchPhase::Start, b)]));
                if first_lifts_first {
                    ev.extend(native_frame(&mut m, 3.1, native(TouchPhase::End, a)));
                    let to = b + Vec2::new(30.0, 0.0);
                    if moves {
                        ev.extend(native_frame(&mut m, 3.12, vec![Rig::touch(4, TouchPhase::Move, to), Event::PointerMoved(to)]));
                        ev.extend(native_frame(&mut m, 3.14, vec![Rig::touch(4, TouchPhase::End, to), button(to, false), Event::PointerGone]));
                    } else {
                        ev.extend(native_frame(&mut m, 3.14, vec![Rig::touch(4, TouchPhase::End, b), Event::PointerGone]));
                    }
                } else {
                    ev.extend(native_frame(&mut m, 3.1, vec![Rig::touch(4, TouchPhase::End, b)]));
                    let to = if moves { a + Vec2::new(30.0, 0.0) } else { a };
                    ev.extend(native_frame(&mut m, 3.12, native(TouchPhase::Move, to)));
                    ev.extend(native_frame(&mut m, 3.14, native(TouchPhase::End, to)));
                }
                ev.extend((0..40).flat_map(|i| native_frame(&mut m, 3.2 + 0.016 * f64::from(i), Vec::new())).collect::<Vec<_>>());
                let what = format!("the first finger lifts first: {first_lifts_first}, the other moves: {moves}");
                let clicks = if moves { Vec::new() } else { vec![(true, CENTRE), (false, CENTRE)] };
                let buttons: Vec<_> =
                    ev.iter().filter_map(|e| if let Event::PointerButton { pressed, pos, .. } = e { Some((*pressed, *pos)) } else { None }).collect();
                assert_eq!(buttons, clicks, "{what}");
                assert!(!ev.contains(&Event::PointerGone), "{what}");
                assert!(ev.iter().all(|e| !matches!(e, Event::PointerMoved(p) if *p != CENTRE)), "{what}: {ev:?}");
                assert_eq!(presses(&native_tap(&mut m, 5.0, a)), vec![(true, CENTRE), (false, CENTRE)], "{what}: the next tap clicks");
            }
        }
    }

    /// The web backend does not say that Shift came up while the page had no focus.
    #[test]
    fn a_tap_after_the_focus_was_lost_has_no_modifiers() {
        let mut r = Rig::shown();
        r.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
        r.frame(vec![Event::WindowFocused(false)]);
        r.tap(100.0, 100.0);
        r.wait(0.5);
        let of = |e: &Event| if let Event::PointerButton { modifiers, .. } = e { Some(*modifiers) } else { None };
        assert_eq!(r.out.iter().filter_map(of).collect::<Vec<_>>(), [Modifiers::NONE; 2]);
    }

    #[test]
    fn a_double_tap_works_where_the_cursor_is_moved_to_each_touch_before_it() {
        // winit on X11: `CursorMoved` at the first finger, then its `Touch`.
        let x11 = |phase, at| [vec![Event::PointerMoved(at)], native(phase, at)].concat();
        let (at, panel) = (Pos2::new(100.0, 100.0), Pos2::new(50.0, 550.0));
        let mut m = TouchMouse::native();
        native_tap(&mut m, 1.0, at);
        assert_eq!(m.crosshair(), Some(CENTRE));
        let mut ev = Vec::new();
        for (t, phase) in [(3.0, TouchPhase::Start), (3.05, TouchPhase::End), (3.15, TouchPhase::Start)] {
            ev.extend(native_frame(&mut m, t, x11(phase, at)));
        }
        ev.extend(native_frame(&mut m, 3.15 + TAP_TIME, Vec::new()));
        assert!(m.pressing(), "a double tap held");
        ev.extend(native_frame(&mut m, 3.5, x11(TouchPhase::Move, at + Vec2::new(30.0, 0.0))));
        ev.extend(native_frame(&mut m, 3.6, x11(TouchPhase::End, at + Vec2::new(30.0, 0.0))));
        ev.extend(native_frame(&mut m, 3.7, Vec::new()));
        assert_eq!(presses(&ev), vec![(true, CENTRE), (false, CENTRE + Vec2::new(30.0, 0.0))]);
        assert!(!ev.contains(&Event::PointerMoved(at)), "{ev:?}");
        // A touch on a panel still presses there.
        let mut ev = native_frame(&mut m, 5.0, x11(TouchPhase::Start, panel));
        ev.extend(native_frame(&mut m, 5.1, x11(TouchPhase::End, panel)));
        ev.extend(native_frame(&mut m, 5.2, Vec::new()));
        assert!(ev.contains(&Event::PointerMoved(panel)));
        assert_eq!(presses(&ev), vec![(true, panel), (false, panel)]);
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
        let mut ev = native_frame(&mut m, 2.06, real.clone());
        for i in 0..40 {
            ev.extend(native_frame(&mut m, 2.1 + 0.016 * f64::from(i), Vec::new()));
        }
        // The waiting tap, then the mouse's own: no quiet time, as the order tells them apart.
        assert_eq!(presses(&ev), vec![(true, CENTRE), (false, CENTRE), (true, mouse), (false, mouse)]);
        assert_eq!(ev.last(), real.last());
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
    fn a_mouse_during_and_just_after_a_canvas_touch_is_itself() {
        let mut m = TouchMouse::default();
        let mut run = |events: Vec<Event>, t: f64| {
            let mut ev = events;
            m.filter(&mut ev, t, Some(CANVAS), &on_canvas);
            ev
        };
        let p = Pos2::new(600.0, 500.0);
        let at = Pos2::new(200.0, 150.0);
        // In the frame of the touch too, where only the last pointer events are the touch's.
        let ev = run(vec![Event::PointerMoved(at), button(p, true), Rig::touch(1, TouchPhase::Start, p)], 1.0);
        assert!(ev.contains(&Event::PointerMoved(at)) && presses(&ev).is_empty(), "{ev:?}");
        assert_eq!(run(vec![button(at, true)], 1.05), vec![button(at, true)]);
        assert_eq!(run(vec![button(at, false)], 1.06), vec![button(at, false)]);
        let ev = run(vec![button(p, false), Event::PointerGone, Rig::touch(1, TouchPhase::End, p)], 1.1);
        assert!(presses(&ev).is_empty() && !ev.contains(&Event::PointerGone), "{ev:?}");
        let mouse = vec![Event::PointerMoved(at), button(at, true)];
        assert_eq!(run(mouse.clone(), 1.12), mouse);
    }

    #[test]
    fn a_waiting_tap_clicks_where_it_was_made_before_a_mouse_acts() {
        let to = Pos2::new(700.0, 500.0);
        let secondary = |pressed| Event::PointerButton { pos: CENTRE, button: PointerButton::Secondary, pressed, modifiers: Modifiers::default() };
        let click = vec![(true, CENTRE), (false, CENTRE)];
        // The mouse moves away.
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.frame(vec![Event::PointerMoved(to)]);
        r.frame(vec![Event::PointerMoved(to + Vec2::new(1.0, 0.0))]);
        r.wait(0.5);
        assert_eq!(r.buttons(), click);
        assert_eq!(r.m.crosshair(), Some(to + Vec2::new(1.0, 0.0)));
        assert_eq!(r.pointer(), r.m.crosshair(), "egui's pointer ends at the mouse");
        // It moves and clicks, all in one frame.
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.frame(vec![Event::PointerMoved(to), button(to, true), button(to, false)]);
        r.wait(0.5);
        assert_eq!(r.buttons(), [click.clone(), vec![(true, to), (false, to)]].concat());
        // It right-clicks where it is.
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.frame(vec![secondary(true)]);
        r.frame(vec![secondary(false)]);
        r.wait(0.5);
        assert_eq!(r.buttons(), [click.clone(), click.clone()].concat());
        assert_eq!(right(&r), click);
        assert!(matches!(
            r.out.iter().find(|e| matches!(e, Event::PointerButton { .. })),
            Some(Event::PointerButton { button: PointerButton::Primary, .. })
        ));
        // A tap after the mouse is no double tap with the one before it.
        let mut r = Rig::shown();
        r.tap(100.0, 100.0);
        r.frame(vec![Event::PointerMoved(to)]);
        r.t += 0.05;
        r.down(1, 100.0, 100.0);
        r.wait(LONG_PRESS_TIME + 0.1);
        assert_eq!(right(&r), vec![(true, to)], "a long press, not a double tap held: {:?}", r.buttons());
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

    /// A browser touch event about `contacts`.
    fn touched(start: bool, contacts: &[Contact]) -> DomEvent<'_> {
        DomEvent::Touch { start, contacts }
    }

    fn contact(id: u64, stylus: Option<bool>) -> Contact {
        Contact { id, stylus }
    }

    #[test]
    fn gate_stops_finger_pointer_events_and_emulated_mouse_events() {
        let finger = [contact(1, None)];
        let mut g = NativeGate::default();
        assert!(g.admit(DomEvent::Mouse, 1.0), "mouse with no touch");
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.0));
        assert!(!g.admit(DomEvent::Pointer { touch: true }, 2.0));
        assert!(g.admit(touched(true, &finger), 2.0));
        assert!(!g.admit(DomEvent::Mouse, 2.5), "emulated after a touch");
        assert!(g.admit(DomEvent::Mouse, 3.5));
    }

    #[test]
    fn gate_admits_a_real_mouse_right_after_a_touch() {
        let finger = [contact(1, None)];
        for moved in [DomEvent::Pointer { touch: false }, DomEvent::Pen] {
            let mut g = NativeGate::default();
            assert!(g.admit(touched(true, &finger), 2.0) && g.admit(touched(false, &finger), 2.1));
            assert!(!g.admit(DomEvent::Mouse, 2.2), "emulated");
            assert!(g.admit(moved, 2.3));
            assert!(g.admit(DomEvent::Mouse, 2.3), "a browser moves a real pointer before its mouse event");
            assert!(g.admit(touched(false, &finger), 2.4));
            assert!(!g.admit(DomEvent::Mouse, 2.5), "emulated again");
        }
    }

    #[test]
    fn gate_leaves_a_pen_to_its_pointer_events_where_its_touches_look_like_a_fingers() {
        let mut g = NativeGate::default();
        for start in [true, false, false] {
            assert!(g.admit(DomEvent::Pen, 1.0));
            assert!(!g.admit(touched(start, &[contact(0, None)]), 1.0));
        }
        // A finger after the pen is a finger again, with the same id.
        assert!(!g.admit(DomEvent::Pointer { touch: true }, 1.1));
        assert!(g.admit(touched(true, &[contact(0, None)]), 1.1));
        assert!(!g.is_pen(0));
    }

    #[test]
    fn gate_lets_a_finger_lift_when_a_pen_comes_between_its_events() {
        let finger = [contact(1, None)];
        let mut g = NativeGate::default();
        g.admit(DomEvent::Pointer { touch: true }, 1.0);
        assert!(g.admit(touched(true, &finger), 1.0));
        g.admit(DomEvent::Pointer { touch: true }, 1.1);
        g.admit(DomEvent::Pen, 1.1);
        assert!(g.admit(touched(false, &finger), 1.1), "the finger's touchend");
    }

    #[test]
    fn gate_leaves_a_stylus_to_its_pointer_events() {
        let stylus = [contact(5, Some(true))];
        let mut g = NativeGate::default();
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.0), "the pen's pointerdown");
        assert!(!g.admit(touched(true, &stylus), 1.0), "the pen's touchstart");
        assert!(!g.admit(touched(false, &stylus), 1.05), "the pen's touchend");
        assert!(g.admit(DomEvent::Pointer { touch: false }, 1.05), "the pen's pointerup");
        assert!(g.admit(DomEvent::Mouse, 1.1), "a stylus touch is not a finger's, so mouse events still pass");
    }

    #[test]
    fn a_stylus_in_one_touch_event_with_a_finger_is_not_a_finger() {
        let both = [contact(5, Some(true)), contact(6, Some(false))];
        let mut g = NativeGate::default();
        let mut m = TouchMouse::default();
        let (tip, finger) = (Pos2::new(50.0, 50.0), Pos2::new(600.0, 400.0));
        let mut run = |start: bool, phase, made: Vec<Event>, t: f64| {
            assert!(g.admit(touched(start, &both), t));
            let mut ev = [made, vec![Rig::touch(5, phase, tip), Rig::touch(6, phase, finger)]].concat();
            m.classify(&ev, &|id| Some(g.is_pen(id)));
            m.filter(&mut ev, t, Some(CANVAS), &on_canvas);
            (ev, m.gesturing(), m.touching())
        };
        let (ev, gesturing, touching) = run(true, TouchPhase::Start, vec![button(tip, true)], 1.0);
        assert!(touching && !gesturing, "one finger");
        assert!(presses(&ev).is_empty(), "the stylus presses through its own pointer events: {ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, Event::Touch { id: TouchId(5), .. })));
        let (ev, _, touching) = run(false, TouchPhase::End, vec![button(tip, false), Event::PointerGone], 1.1);
        assert!(!touching, "the finger lifted");
        assert!(presses(&ev).is_empty() && !ev.contains(&Event::PointerGone), "{ev:?}");
    }

    #[test]
    fn leaving_the_drawing_drops_every_click_still_queued() {
        // A double tap's four button events take four frames; the Start page comes after `frames`.
        for frames in 0..4 {
            let mut r = Rig::shown();
            r.tap(100.0, 100.0);
            r.t += 0.1;
            let at = Pos2::new(100.0, 100.0);
            r.down(1, at.x, at.y);
            r.frame(vec![button(at, false), Event::PointerGone, Rig::touch(1, TouchPhase::End, at)]);
            for _ in 0..frames {
                r.frame(Vec::new());
            }
            let seen = r.buttons();
            assert_eq!(seen.len(), frames + 1);
            r.out.clear();
            for _ in 0..5 {
                let mut ev = Vec::new();
                r.m.filter(&mut ev, r.t, None, &on_canvas);
                r.out.extend(ev);
            }
            // Only the release of a press already seen, with the pointer gone at once.
            let down = seen.last().is_some_and(|b| b.0);
            assert_eq!(r.buttons(), if down { vec![(false, CENTRE)] } else { Vec::new() }, "after {frames} frames");
            assert_eq!(r.out.last(), Some(&Event::PointerGone));
            assert!(!r.m.busy());
        }
    }

    #[test]
    fn leaving_the_drawing_keeps_what_the_backend_queued() {
        let mut m = TouchMouse::native();
        let at = Pos2::new(100.0, 100.0);
        let mut out = Vec::new();
        let frames = [native(TouchPhase::Start, at), native(TouchPhase::End, at), Vec::new(), Vec::new()];
        for (i, mut ev) in frames.into_iter().enumerate() {
            m.filter(&mut ev, 1.0 + 0.016 * i as f64, None, &on_canvas);
            out.extend(ev);
        }
        assert_eq!(presses(&out), vec![(true, at), (false, at)]);
    }

    #[test]
    fn a_tap_on_one_drawing_never_clicks_in_the_next() {
        let space = |uid| Some(OnScreen { uid, drawing: 0, tab: cadcraft_engine::doc::Space::Model, viewport: None });
        // Still waiting, pressed, or held in a drag when the next drawing shows.
        for (case, wait) in [(0, 0.0), (1, DOUBLE_TIME + 0.1), (2, 0.4)] {
            let mut r = Rig::shown();
            r.m.set_drawing(space(1));
            r.frame(Vec::new());
            r.tap(100.0, 100.0);
            if case == 2 {
                r.t += 0.1;
                r.down(1, 100.0, 100.0);
            }
            let until = r.t + wait;
            while r.t < until && r.buttons().is_empty() {
                r.t += 1.0 / 60.0;
                r.frame(Vec::new());
            }
            assert_eq!(r.clicks(), usize::from(case > 0));
            r.out.clear();
            r.m.set_drawing(space(2));
            r.frame(Vec::new());
            if case > 0 {
                assert_eq!(r.buttons(), vec![(false, CENTRE)]);
                assert_eq!(r.pointer(), None, "the release leaves no pointer behind");
            }
            if case == 2 {
                r.up(1, 100.0, 100.0);
            }
            r.wait(1.0);
            assert_eq!(r.clicks(), 0, "case {case}: {:?}", r.buttons());
            assert_eq!(r.m.crosshair(), Some(CENTRE), "the crosshair stays");
            r.m.restore_pointer();
            r.tap(100.0, 100.0);
            r.wait(0.5);
            assert_eq!(r.clicks(), 1, "a tap on the new drawing clicks there");
        }
    }

    #[test]
    fn a_lift_past_the_last_move_still_moves_the_crosshair() {
        let mut r = Rig::shown();
        r.down(1, 100.0, 100.0);
        r.t += 0.1;
        r.mv(1, 130.0, 100.0);
        r.t += 0.02;
        r.up(1, 145.0, 100.0);
        assert_eq!(r.m.crosshair(), Some(CENTRE + Vec2::new(45.0, 0.0)));
        // With the button held the last motion comes before the release; a cancelled touch has none.
        for cancel in [false, true] {
            let mut r = Rig::shown();
            r.tap(100.0, 100.0);
            r.t += 0.1;
            r.down(1, 100.0, 100.0);
            r.t += 0.1;
            r.mv(1, 130.0, 100.0);
            r.t += 0.02;
            let at = Pos2::new(145.0, 100.0);
            if cancel {
                r.frame(vec![Rig::touch(1, TouchPhase::Cancel, at)]);
            } else {
                r.up(1, at.x, at.y);
            }
            r.wait(0.5);
            let end = CENTRE + Vec2::new(if cancel { 30.0 } else { 45.0 }, 0.0);
            assert_eq!(r.buttons(), vec![(true, CENTRE), (false, end)], "cancelled: {cancel}");
        }
    }

    #[test]
    fn a_double_tap_held_is_a_drag_whether_or_not_a_frame_comes_before_its_lift() {
        for frame in [false, true] {
            let mut r = Rig::shown();
            r.tap(100.0, 100.0);
            r.t += 0.1;
            r.down(1, 100.0, 100.0);
            r.t += 0.3;
            if frame {
                r.frame(Vec::new());
            }
            r.up(1, 105.0, 100.0);
            r.wait(0.5);
            let end = CENTRE + Vec2::new(5.0, 0.0);
            assert_eq!(r.buttons(), vec![(true, CENTRE), (false, end)], "a frame before the lift: {frame}");
        }
    }

    #[test]
    fn a_tap_that_did_not_click_starts_no_double_tap() {
        // It showed the crosshair, or closed a menu.
        for (new, what) in [(true, Target::Canvas), (false, Target::Dismiss)] {
            let at = Pos2::new(700.0, 50.0);
            let first = || {
                let mut r = if new { Rig::new() } else { Rig::shown() };
                web_tap(&mut r.m, r.t, at, Some(CANVAS), what);
                r.t += 0.15;
                r
            };
            let mut r = first();
            r.down(1, at.x, at.y);
            r.wait(LONG_PRESS_TIME + 0.1);
            assert_eq!(right(&r), r.buttons(), "a long press, not a double tap held");
            assert_eq!(right(&r).first(), Some(&(true, CENTRE)));
            let mut r = first();
            r.tap(at.x, at.y);
            r.wait(0.5);
            assert_eq!(r.clicks(), 1, "a quick tap is one click");
        }
    }

    #[test]
    fn a_tap_before_a_dismissal_starts_no_double_tap_after_it() {
        let mut r = Rig::shown();
        let at = Pos2::new(700.0, 50.0);
        r.tap(at.x, at.y);
        r.t += 0.05;
        let ev = web_tap(&mut r.m, r.t, at, Some(CANVAS), Target::Dismiss);
        r.out.extend(ev);
        r.t += 0.1;
        r.down(1, at.x, at.y);
        r.wait(LONG_PRESS_TIME + 0.1);
        // The first tap's click, then a long press rather than a double tap held.
        assert_eq!(r.clicks() - right(&r).iter().filter(|b| b.0).count(), 1, "{:?}", r.buttons());
        assert_eq!(right(&r).first(), Some(&(true, CENTRE)));
    }

    #[test]
    fn two_fingers_navigate_only_once_they_are_no_tap() {
        let mut r = Rig::shown();
        r.down(1, 300.0, 300.0);
        r.down(2, 400.0, 300.0);
        r.t += 0.05;
        r.mv(1, 308.0, 300.0);
        r.mv(2, 408.0, 300.0);
        assert!(r.m.gesturing() && !r.m.navigating(), "still a tap if they lift now");
        assert!(r.m.busy(), "a frame comes when they are no tap any more, also if they rest");
        r.mv(2, 415.0, 300.0);
        assert!(r.m.navigating(), "moved too far");
        r.up(1, 308.0, 300.0);
        r.up(2, 415.0, 300.0);
        r.wait(0.5);
        assert!(r.buttons().is_empty());
        r.down(1, 300.0, 300.0);
        r.down(2, 400.0, 300.0);
        r.wait(TAP_TIME);
        assert!(r.m.navigating(), "down too long");
        assert!(!r.m.busy());
    }

    /// A slow drawing may give no frame between a finger's events: what the fingers did counts, not when
    /// frames came. Lifts are just before each deadline, on it and just after it.
    #[test]
    fn a_gesture_does_the_same_with_and_without_frames_in_between() {
        let at = Pos2::new(100.0, 100.0);
        let around = |t: f64| [t - 0.01, t, t + 0.01];
        let holds: Vec<f64> = [SETTLE_TIME, TAP_TIME, LONG_PRESS_TIME].into_iter().flat_map(around).collect();
        for fingers in [1, 2] {
            for tapped_before in [None, Some(0.05), Some(DOUBLE_TIME - 0.01), Some(DOUBLE_TIME + 0.01)] {
                for moved in [0.0, 6.0, 40.0] {
                    for &held in &holds {
                        let run = |frames: bool| {
                            let mut r = Rig::shown();
                            let pause = |r: &mut Rig, secs: f64| {
                                let until = r.t + secs;
                                while frames && r.t + 0.004 < until {
                                    r.t += 0.004;
                                    r.frame(Vec::new());
                                }
                                r.t = until;
                            };
                            if let Some(gap) = tapped_before {
                                r.tap(at.x, at.y);
                                pause(&mut r, gap);
                            }
                            (0..fingers).for_each(|i| r.down(i, at.x + 90.0 * i as f32, at.y));
                            (0..fingers).for_each(|i| r.mv(i, at.x + 90.0 * i as f32 + moved, at.y));
                            pause(&mut r, held);
                            (0..fingers).for_each(|i| r.up(i, at.x + 90.0 * i as f32 + moved, at.y));
                            let navigated = !r.m.take_motions().is_empty();
                            r.wait(1.0);
                            (r.buttons(), right(&r), r.m.crosshair(), navigated)
                        };
                        assert_eq!(run(true), run(false), "{fingers} fingers held {held}, moved {moved}, a tap {tapped_before:?} before");
                    }
                }
            }
        }
    }

    #[test]
    fn a_touch_after_one_lost_with_the_focus_is_a_new_one() {
        let mut m = TouchMouse::native();
        let (at, panel) = (Pos2::new(100.0, 100.0), Pos2::new(50.0, 550.0));
        native_tap(&mut m, 1.0, at);
        // A double tap held, whose lift never comes.
        native_frame(&mut m, 3.0, native(TouchPhase::Start, at));
        native_frame(&mut m, 3.05, native(TouchPhase::End, at));
        native_frame(&mut m, 3.1, native(TouchPhase::Start, at));
        assert_eq!(presses(&native_frame(&mut m, 3.4, Vec::new())), vec![(true, CENTRE)]);
        let ev = native_frame(&mut m, 3.5, vec![Event::WindowFocused(false)]);
        assert_eq!(presses(&ev), vec![(false, CENTRE)], "the button does not stay down");
        let ev = native_frame(&mut m, 5.0, native_touch(8, TouchPhase::Start, panel, true));
        assert!(m.passing());
        let ev = [ev, native_frame(&mut m, 5.1, Vec::new())].concat();
        assert_eq!(presses(&ev), vec![(true, panel)], "the panel gets its press");
    }

    #[test]
    fn a_touch_that_outlives_the_focus_does_nothing_more() {
        let mut m = TouchMouse::native();
        let at = Pos2::new(100.0, 100.0);
        native_tap(&mut m, 1.0, at);
        native_frame(&mut m, 3.0, native(TouchPhase::Start, at));
        let mut ev = native_frame(&mut m, 3.05, vec![Event::WindowFocused(false)]);
        ev.extend(native_frame(&mut m, 3.1, native(TouchPhase::End, at)));
        for i in 0..40 {
            ev.extend(native_frame(&mut m, 3.2 + 0.016 * f64::from(i), Vec::new()));
        }
        assert!(presses(&ev).is_empty() && !ev.contains(&Event::PointerMoved(at)), "{ev:?}");
        assert!(!m.touching());
    }

    /// The native backend's events for touch `id`: pointer events only for the first one down.
    fn native_touch(id: u64, phase: TouchPhase, at: Pos2, first: bool) -> Vec<Event> {
        let pointer = native(phase, at).into_iter().skip(1).filter(|_| first);
        std::iter::once(Rig::touch(id, phase, at)).chain(pointer).collect()
    }

    /// A frame in which `is_pen` says that touch 9 is a pen's and any other a finger's.
    fn pen_frame(m: &mut TouchMouse, t: f64, events: Vec<Event>) -> Vec<Event> {
        m.classify(&events, &|id| Some(id == 9));
        native_frame(m, t, events)
    }

    #[test]
    fn two_touches_in_one_frame_are_told_apart_by_is_pen() {
        let mut m = TouchMouse::native();
        let (at, tip) = (Pos2::new(100.0, 100.0), Pos2::new(600.0, 400.0));
        native_tap(&mut m, 1.0, at);
        // Touch 3 first: it has the crosshair, and touch 9 is no second finger.
        let both = [native_touch(3, TouchPhase::Start, at, true), native_touch(9, TouchPhase::Start, tip, false)].concat();
        let ev = pen_frame(&mut m, 3.0, both);
        assert!(presses(&ev).is_empty(), "{ev:?}");
        assert!(m.touching() && !m.passing() && !m.gesturing());
        let both = [native_touch(9, TouchPhase::End, tip, false), native_touch(3, TouchPhase::End, at, true)].concat();
        let mut ev = pen_frame(&mut m, 3.1, both);
        for i in 0..40 {
            ev.extend(pen_frame(&mut m, 3.2 + 0.016 * f64::from(i), Vec::new()));
        }
        assert_eq!(presses(&ev), vec![(true, CENTRE), (false, CENTRE)], "touch 3's tap");
        // Touch 9 first: it has the pointer, and touch 3 leaves it there.
        let both = [native_touch(9, TouchPhase::Start, tip, true), native_touch(3, TouchPhase::Start, at, false)].concat();
        let mut ev = pen_frame(&mut m, 5.0, both);
        ev.extend(pen_frame(&mut m, 5.1, native_touch(3, TouchPhase::End, at, false)));
        assert!(!ev.contains(&Event::PointerMoved(CENTRE)), "{ev:?}");
        assert!(m.passing(), "touch 9 is still down");
        ev.extend(pen_frame(&mut m, 5.2, native_touch(9, TouchPhase::End, tip, true)));
        assert_eq!(presses(&ev), vec![(true, tip), (false, tip)]);
        assert!(!m.passing());
    }

    /// The state and the presses after `frames` of touch 9, each with the answer `is_pen` gives in it.
    /// They check the bookkeeping only: which events a pen sends, and when, is up to Windows.
    fn sorted(frames: &[(&[TouchPhase], Option<bool>)]) -> (TouchMouse, Vec<(bool, Pos2)>) {
        let mut m = TouchMouse::native();
        native_tap(&mut m, 1.0, AT);
        let mut ev = Vec::new();
        for (i, (phases, answer)) in frames.iter().enumerate() {
            let events: Vec<Event> = phases.iter().flat_map(|p| native_touch(9, *p, AT, true)).collect();
            m.classify(&events, &|_| *answer);
            ev.extend(native_frame(&mut m, 3.0 + 0.1 * i as f64, events));
        }
        (m, presses(&ev))
    }

    /// Where the touches of [`sorted`] are, away from the crosshair.
    const AT: Pos2 = Pos2::new(100.0, 100.0);
    /// A press where the touch is, not at the crosshair.
    const TAPPED: [(bool, Pos2); 2] = [(true, AT), (false, AT)];

    #[test]
    fn a_touch_once_known_as_a_pens_stays_one_without_an_answer() {
        use TouchPhase::{End, Move, Start};
        let known = (&[Move][..], Some(true));
        let (m, _) = sorted(&[known, (&[Start], None)]);
        assert!(m.passing() && !m.touching());
        let (m, pressed) = sorted(&[known, (&[Start, End], None), (&[], None)]);
        assert_eq!(pressed, TAPPED);
        assert!(m.pens.is_empty() && !m.passing(), "its lift ends what is known of it");
    }

    #[test]
    fn a_touch_known_as_a_pens_that_moves_after_its_lift_stays_known() {
        use TouchPhase::{End, Move, Start};
        let lifted = [(&[Start][..], Some(true)), (&[End, Move], None)];
        let (m, pressed) = sorted(&lifted);
        assert!(m.is_pen(TouchId(9)) && !m.passing(), "known, and up");
        assert_eq!(pressed, TAPPED);
        let (_, pressed) = sorted(&[lifted[0], lifted[1], (&[Start, End], None), (&[], None)]);
        assert_eq!(pressed, [TAPPED, TAPPED].concat());
    }

    #[test]
    fn only_the_latest_pens_are_kept() {
        let mut m = TouchMouse::native();
        for id in 0..20 {
            m.classify(&native_touch(id, TouchPhase::Move, AT, true), &|_| Some(true));
        }
        assert!(m.pens.len() < 20 && m.is_pen(TouchId(19)) && !m.is_pen(TouchId(0)));
    }

    #[test]
    fn an_answer_that_a_new_touch_is_a_fingers_replaces_an_earlier_one() {
        use TouchPhase::{End, Move, Start};
        let (m, _) = sorted(&[(&[Move], Some(true)), (&[Start], Some(false))]);
        assert!(m.touching() && m.pens.is_empty(), "it drives the virtual mouse");
        let (_, pressed) = sorted(&[(&[Move], Some(true)), (&[Start], Some(false)), (&[End], Some(false)), (&[], None)]);
        assert!(pressed.is_empty(), "{pressed:?}");
    }

    #[test]
    fn a_touch_without_an_answer_at_its_start_is_a_fingers_whatever_a_later_answer() {
        use TouchPhase::{Move, Start};
        for frames in [&[(&[Start][..], None)][..], &[(&[Start], None), (&[Move], Some(true))]] {
            let (m, pressed) = sorted(frames);
            assert!(m.touching() && m.pens.is_empty() && pressed.is_empty(), "{frames:?}");
        }
    }

    #[test]
    fn gate_sorts_touches_of_one_event_alike_when_the_browser_does_not_say_what_they_are() {
        let both = [contact(1, None), contact(2, None)];
        let mut g = NativeGate::default();
        g.admit(DomEvent::Pen, 1.0);
        assert!(!g.admit(touched(true, &both), 1.0));
        assert!(g.is_pen(1) && g.is_pen(2));
        let mut g = NativeGate::default();
        g.admit(DomEvent::Pen, 1.0);
        g.admit(DomEvent::Pointer { touch: true }, 1.0);
        assert!(g.admit(touched(true, &both), 1.0));
        assert!(!g.is_pen(1) && !g.is_pen(2));
    }
}
