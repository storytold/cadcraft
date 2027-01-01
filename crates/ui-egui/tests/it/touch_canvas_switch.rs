//! The drawing, layout, viewport or block on the canvas changes at any point of a gesture or a mouse
//! click, before the frame's input or after it: what began on the old one does nothing in the new one,
//! and what begins on the new one counts.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::touch::{DOUBLE_TIME, LONG_PRESS_TIME, TAP_TIME};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

const STEP: f64 = 1.0 / 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Drawing,
    Layout,
    EnterViewport,
    LeaveViewport,
    OtherViewport,
    OpenBlock,
    CloseBlock,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    BeforeInput,
    AfterInput,
}

struct Canvas {
    h: Harness<'static, CadApp>,
    now: f64,
    change: Change,
    viewports: [String; 2],
}

impl Canvas {
    fn new(change: Change) -> Self {
        let mut s = Session::empty();
        s.open_drawing(Drawing::new_imperial(), "One", None);
        s.settings.osmode = 0;
        s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
        let line = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [line]})).unwrap();
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        let made = s.execute("mview", &json!({"count": 2, "p1": [0, 0], "p2": [10, 7]})).unwrap();
        let viewports = [0, 1].map(|i| made["viewports"][i].as_str().unwrap().to_string());
        match change {
            Change::Drawing | Change::Layout | Change::OpenBlock | Change::CloseBlock => {
                s.execute("layout.set", &json!({"name": "Model"})).unwrap();
            }
            Change::LeaveViewport | Change::OtherViewport => {
                s.execute("mspace", &json!({"handle": viewports[0]})).unwrap();
            }
            Change::EnterViewport => {}
        }
        if change == Change::CloseBlock {
            s.execute("bedit", &json!({"name": "B"})).unwrap();
        }
        let mut app = CadApp::new(s, Services::default());
        app.canvas.zoom_pending = false;
        let h = Harness::builder()
            .with_context_setup(cadcraft_ui_egui::framework::install_headless)
            .with_size(vec2(1200.0, 800.0))
            .with_step_dt(STEP as f32)
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        let mut c = Self { h, now: 100.0, change, viewports };
        c.wait(0.1);
        // The first touch only brings the crosshair on screen.
        let at = c.at();
        c.frame(finger(1, TouchPhase::Start, at), None);
        c.frame(finger(1, TouchPhase::End, at), None);
        c.frame(Vec::new(), None);
        c
    }

    fn apply(&mut self) {
        let s = &mut self.h.state_mut().session;
        let done = match self.change {
            Change::Drawing => {
                s.open_drawing(Drawing::new_imperial(), "Two", None);
                return;
            }
            Change::Layout => s.execute("layout.set", &json!({"name": "Layout1"})),
            Change::EnterViewport => s.execute("mspace", &json!({"handle": self.viewports[0]})),
            Change::LeaveViewport => s.execute("pspace", &json!({})),
            Change::OtherViewport => s.execute("mspace", &json!({"handle": self.viewports[1]})),
            Change::OpenBlock => s.execute("bedit", &json!({"name": "B"})),
            Change::CloseBlock => s.execute("bclose", &json!({"save": false})),
        };
        done.unwrap();
    }

    fn frame(&mut self, events: Vec<Event>, change: Option<When>) {
        self.now += STEP;
        if change == Some(When::BeforeInput) {
            self.apply();
        }
        let mut raw = egui::RawInput { time: Some(self.now), events, ..Default::default() };
        let ctx = self.h.ctx.clone();
        self.h.state_mut().touch_hook(&ctx, &mut raw);
        if change == Some(When::AfterInput) {
            self.apply();
        }
        self.h.input_mut().events.extend(raw.events);
        self.h.run_steps(1);
    }

    fn wait(&mut self, secs: f64) {
        let until = self.now + secs;
        while self.now < until {
            self.frame(Vec::new(), None);
        }
    }

    fn at(&self) -> Pos2 {
        self.h.state().canvas.rect.unwrap().center() + vec2(-200.0, 120.0)
    }

    fn tap(&mut self) {
        let at = self.at();
        self.frame(finger(1, TouchPhase::Start, at), None);
        self.frame(finger(1, TouchPhase::End, at), None);
        self.wait(DOUBLE_TIME + 3.0 * STEP);
    }

    fn acted(&self) -> bool {
        let s = &self.h.state().session;
        let menu = egui::Popup::is_any_open(&self.h.ctx) || !craft::ui::runtime::overlay::open_popups(&self.h.ctx).is_empty();
        menu || s.pending_window.is_some() || !s.selection().is_empty() || s.running.is_some()
    }

    fn view(&self) -> cadcraft_engine::View {
        self.h.state().session.state().unwrap().view()
    }

    fn any_button(&self) -> bool {
        self.h.ctx.input(|i| i.pointer.button_down(PointerButton::Primary) || i.pointer.button_down(PointerButton::Secondary))
    }
}

fn finger(id: u64, phase: TouchPhase, pos: Pos2) -> Vec<Event> {
    let touch = Event::Touch { device_id: TouchDeviceId(0), id: TouchId(id), phase, pos, force: None };
    let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    match (id, phase) {
        (1, TouchPhase::Start) => vec![press(true), touch],
        (1, TouchPhase::End) => vec![press(false), Event::PointerGone, touch],
        _ => vec![touch],
    }
}

type Script = Vec<Vec<Event>>;

fn rest(script: &mut Script, secs: f64) {
    script.extend(std::iter::repeat_n(Vec::new(), (secs / STEP).ceil() as usize));
}

fn gesture(name: &str, at: Pos2) -> Script {
    use TouchPhase::{End, Move, Start};
    let other = at + vec2(90.0, 0.0);
    let mut s: Script = Vec::new();
    let tap = |s: &mut Script| s.extend([finger(1, Start, at), finger(1, End, at)]);
    let both = |phase, by: Vec2| [finger(1, phase, at + by), finger(2, phase, other + by)].concat();
    match name {
        "tap" => {
            tap(&mut s);
            rest(&mut s, DOUBLE_TIME + 3.0 * STEP);
        }
        "double tap" => {
            tap(&mut s);
            tap(&mut s);
            rest(&mut s, 6.0 * STEP);
        }
        "double tap held" => {
            tap(&mut s);
            s.push(finger(1, Start, at));
            rest(&mut s, TAP_TIME + STEP);
            s.extend([finger(1, Move, at + vec2(60.0, 40.0)), finger(1, End, at + vec2(60.0, 40.0))]);
            rest(&mut s, 3.0 * STEP);
        }
        "long press" => {
            s.push(finger(1, Start, at));
            rest(&mut s, LONG_PRESS_TIME + 0.4);
            s.push(finger(1, End, at));
        }
        "two-finger tap" => {
            s.extend([both(Start, Vec2::ZERO), both(End, Vec2::ZERO)]);
            rest(&mut s, 3.0 * STEP);
        }
        "two-finger drag" => {
            s.extend([both(Start, Vec2::ZERO), both(Move, vec2(8.0, 0.0))]);
            rest(&mut s, TAP_TIME);
            s.extend([both(Move, vec2(40.0, 0.0)), both(End, vec2(40.0, 0.0))]);
        }
        _ => unreachable!("{name}"),
    }
    s
}

/// The frames of `script` that bring input, or a button event of the virtual mouse; none after the
/// last release, when the gesture has done what it does.
fn telling_frames(change: Change, script: &Script) -> Vec<usize> {
    let mut c = Canvas::new(change);
    let (mut frames, mut released) = (Vec::new(), None);
    for (i, events) in script.iter().enumerate() {
        c.frame(events.clone(), None);
        if !events.is_empty() || c.h.ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
            frames.push(i);
        }
        if c.h.ctx.input(|i| i.pointer.any_released()) {
            released = Some(i);
        }
    }
    frames.retain(|i| released.is_none_or(|last| *i <= last));
    frames
}

fn nothing_carries_over(change: Change, name: &str) {
    let at = Canvas::new(change).at();
    let script = gesture(name, at);
    let frames = telling_frames(change, &script);
    for &k in &frames {
        for when in [When::BeforeInput, When::AfterInput] {
            // A touch that begins after the change is the new drawing's.
            let lands = |events: &Vec<Event>| events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Start, .. }));
            let old_until = if when == When::BeforeInput { k } else { k + 1 };
            if script.iter().skip(old_until).any(lands) {
                continue;
            }
            let what = format!("{change:?} {when:?} of frame {k} of a {name}");
            let mut c = Canvas::new(change);
            c.h.state_mut().session.cancel();
            let mut view = None;
            for (i, events) in script.iter().enumerate() {
                c.frame(events.clone(), (i == k).then_some(when));
                if i == k {
                    view = Some(c.view());
                }
            }
            c.wait(0.4);
            assert!(!c.acted(), "{what}");
            assert!(!c.any_button(), "{what}: no button stays down");
            assert_eq!(Some(c.view()), view, "{what}");
            if Some(&k) == frames.last() {
                c.tap();
                assert!(c.acted(), "{what}: the next tap counts");
            }
        }
    }
}

#[test]
fn no_gesture_carries_over_to_another_drawing() {
    for name in ["tap", "double tap", "double tap held", "long press", "two-finger tap", "two-finger drag"] {
        nothing_carries_over(Change::Drawing, name);
    }
}

#[test]
fn a_tap_carries_over_to_no_layout_or_viewport() {
    for change in [Change::Layout, Change::EnterViewport, Change::LeaveViewport, Change::OtherViewport] {
        nothing_carries_over(change, "tap");
    }
}

#[test]
fn a_tap_carries_over_into_or_out_of_no_block() {
    for change in [Change::OpenBlock, Change::CloseBlock] {
        nothing_carries_over(change, "tap");
    }
}

#[test]
fn a_mouse_button_acts_only_where_it_went_down() {
    const HELD: usize = 20;
    for change in [Change::Drawing, Change::EnterViewport, Change::OpenBlock] {
        for button in [PointerButton::Primary, PointerButton::Secondary] {
            for (k, when) in [
                (0, When::BeforeInput),
                (0, When::AfterInput),
                (1, When::BeforeInput),
                (9, When::AfterInput),
                (HELD, When::BeforeInput),
                (HELD, When::AfterInput),
            ] {
                let mut c = Canvas::new(change);
                c.h.state_mut().session.cancel();
                let at = c.at();
                c.frame(vec![Event::PointerMoved(at)], None);
                c.frame(vec![Event::PointerMoved(at)], None);
                for i in 0..=HELD {
                    let event = |pressed| vec![Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }];
                    let events = if i == 0 {
                        event(true)
                    } else if i == HELD {
                        event(false)
                    } else {
                        Vec::new()
                    };
                    c.frame(events, (i == k).then_some(when));
                }
                c.wait(0.1);
                assert_eq!(c.acted(), k == 0, "{change:?} {when:?} of frame {k}, {button:?}");
            }
        }
    }
}

/// Layout mode's window waits for its second corner; that is no corner in another drawing.
#[test]
fn a_layout_mode_window_ends_with_its_drawing() {
    let mut c = Canvas::new(Change::Drawing);
    c.h.state_mut().run("ui.toggle.layoutmode", json!({"on": true})).unwrap();
    c.wait(0.1);
    c.tap();
    assert!(c.h.state().canvas.layout.busy(), "its first corner");
    c.frame(Vec::new(), Some(When::BeforeInput));
    assert!(!c.h.state().canvas.layout.busy());
}
