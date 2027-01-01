//! Touches through `CadApp` as the web app delivers them: a tap places a point at the crosshair, a
//! long press right-clicks there, two fingers pan the drawing, and controls in front of the drawing
//! and the Start page get the finger itself.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::touch::{DOUBLE_TIME, LONG_PRESS_TIME, SETTLE_TIME, TAP_TIME, TouchMouse};
use cadcraft_ui_egui::viewcube::Layout;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

const STEP: f64 = 1.0 / 60.0;
/// Well past any time that tells a held right-click from a quick one.
const HELD: f64 = 1.0;

struct Touches {
    h: Harness<'static, CadApp>,
    now: f64,
    /// Whether events pass through the virtual mouse, as on the web.
    hooked: bool,
}

impl Touches {
    fn new(hooked: bool) -> Self {
        let mut session = Session::empty();
        session.open_drawing(Drawing::new_imperial(), "Touch input", None);
        session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
        session.settings.osmode = 0;
        session.settings.snapmode = false;
        session.settings.orthomode = false;
        let mut app = CadApp::new(session, Services::default());
        app.canvas.zoom_pending = false;
        let mut h = Harness::builder()
            .with_context_setup(cadcraft_ui_egui::framework::install_headless)
            .with_size(vec2(1600.0, 1000.0))
            .with_step_dt(STEP as f32)
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(5);
        Self { h, now: 100.0, hooked }
    }

    /// One frame carrying `events`, after the hook the web app installs when `hooked`.
    fn frame(&mut self, events: Vec<Event>) {
        self.now += STEP;
        let mut raw = egui::RawInput { time: Some(self.now), events, ..Default::default() };
        if self.hooked {
            let ctx = self.h.ctx.clone();
            self.h.state_mut().touch_hook(&ctx, &mut raw);
        }
        // Not `Harness::event`, which gives every event a frame of its own.
        self.h.input_mut().events.extend(raw.events);
        self.h.run_steps(1);
    }

    /// One frame, in which a command that runs after the hook puts the next drawing on screen.
    fn frame_that_switches(&mut self) {
        self.now += STEP;
        let mut raw = egui::RawInput { time: Some(self.now), ..Default::default() };
        let ctx = self.h.ctx.clone();
        self.h.state_mut().touch_hook(&ctx, &mut raw);
        self.h.state_mut().run("document.next", json!({})).unwrap();
        self.h.input_mut().events.extend(raw.events);
        self.h.run_steps(1);
    }

    fn wait(&mut self, secs: f64) {
        let until = self.now + secs;
        while self.now < until {
            self.frame(Vec::new());
        }
    }

    fn tap(&mut self, at: Pos2) {
        self.frame(vec![touch(1, TouchPhase::Start, at)]);
        self.frame(vec![touch(1, TouchPhase::End, at)]);
        self.wait(DOUBLE_TIME + 3.0 * STEP);
    }

    /// A tap with the pointer events the web backend makes from it, so whatever the virtual mouse
    /// leaves alone is pressed where the finger is.
    fn web_tap(&mut self, at: Pos2) {
        self.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
        self.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
        self.wait(DOUBLE_TIME + 3.0 * STEP);
    }

    /// A finger held still at `at` until `extra` seconds after it becomes a long press.
    fn long_press(&mut self, at: Pos2, extra: f64) {
        self.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
        self.wait(LONG_PRESS_TIME + extra);
        self.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
        self.wait(0.5);
    }

    fn menu_open(&self) -> bool {
        egui::Popup::is_any_open(&self.h.ctx) || !craft::ui::runtime::overlay::open_popups(&self.h.ctx).is_empty()
    }

    fn view(&self) -> cadcraft_engine::View {
        self.h.state().session.state().unwrap().view()
    }

    fn running(&self) -> Option<String> {
        self.h.state().session.running.as_ref().map(|r| r.id.clone())
    }

    fn crosshair(&self) -> Pos2 {
        self.h.state().touch.crosshair().expect("a canvas touch shows the crosshair")
    }

    fn canvas_point(&self, at: Pos2) -> Vec2 {
        self.h.state().canvas.xf.unwrap().to_world(at)
    }

    fn screen_of(&self, p: Vec2) -> Pos2 {
        self.h.state().canvas.xf.unwrap().to_screen(p)
    }

    fn set_twist(&mut self, twist: f64) {
        let st = self.h.state_mut().session.state_mut().unwrap();
        let view = st.view();
        st.set_view_quiet(cadcraft_engine::View { twist, ..view });
        self.h.run_steps(2);
    }

    /// Two fingers land around `at`, and move together by `by` over several frames.
    fn two_finger_pan(&mut self, at: Pos2, by: egui::Vec2) {
        let (a, b) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0));
        // A native backend also makes the first finger a left press there.
        let press = Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        let native = if self.hooked { Vec::new() } else { vec![Event::PointerMoved(a), press] };
        self.frame([vec![touch(1, TouchPhase::Start, a)], native].concat());
        self.frame(vec![touch(2, TouchPhase::Start, b)]);
        self.wait(SETTLE_TIME);
        for i in 1..=4 {
            let d = by * (i as f32 / 4.0);
            self.frame(vec![touch(1, TouchPhase::Move, a + d), touch(2, TouchPhase::Move, b + d)]);
        }
        self.frame(vec![touch(1, TouchPhase::End, a + by), touch(2, TouchPhase::End, b + by)]);
        self.h.run_steps(2);
    }
}

fn press(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch { device_id: TouchDeviceId(0), id: TouchId(id), phase, pos, force: None }
}

#[test]
fn a_tap_at_a_line_prompt_places_the_point_at_the_crosshair() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    assert_eq!(t.h.state().session.running.as_ref().unwrap().id, "line");

    // The first touch only shows the crosshair.
    t.tap(at);
    assert!(t.h.state().session.current_prompt().unwrap().base.is_none(), "showing the crosshair places nothing");

    let crosshair = t.crosshair();
    let expected = t.canvas_point(crosshair);
    t.tap(at);
    let base = t.h.state().session.current_prompt().unwrap().base.expect("the tap placed the first point");
    assert!(base.near(expected, 1e-6), "placed at the crosshair {expected:?}, not at the finger: {base:?}");
    assert!(!base.near(t.canvas_point(at), 1.0), "the finger was elsewhere");
}

#[test]
fn two_fingers_drag_the_drawing_with_them_in_a_twisted_view() {
    for twist in [0.0, std::f64::consts::FRAC_PI_2, 0.5] {
        let mut t = Touches::new(true);
        t.set_twist(twist);
        let at = t.screen_of(Vec2::new(50.0, 50.0));
        let world = t.canvas_point(at);
        let by = vec2(60.0, -25.0);
        t.two_finger_pan(at, by);
        let moved = t.screen_of(world);
        assert!((moved - (at + by)).length() < 1.0, "twist {twist}: the point under the fingers follows them to {:?}, is at {moved:?}", at + by);
        assert_eq!(t.h.state().session.state().unwrap().view().twist, twist, "panning keeps the twist");
    }
}

#[test]
fn without_the_virtual_mouse_two_fingers_do_not_pan() {
    let mut t = Touches::new(false);
    let at = t.screen_of(Vec2::new(50.0, 50.0));
    let before = t.h.state().session.state().unwrap().view().center;
    t.two_finger_pan(at, vec2(60.0, -25.0));
    assert!(t.h.state().session.state().unwrap().view().center.near(before, 1e-9), "the first finger is the backend's left drag there");
}

#[test]
fn a_tap_on_the_viewcube_is_the_cubes_not_the_drawings() {
    let mut t = Touches::new(true);
    t.h.state_mut().session.execute("circle", &json!({"center": [10, 10], "radius": 5})).unwrap();
    t.h.run_steps(2);
    t.web_tap(t.screen_of(Vec2::new(30.0, 70.0)));
    let crosshair = t.crosshair();
    let before = t.view().height;
    t.web_tap(Layout::new(t.h.state().canvas.rect.unwrap()).center);
    assert!((t.view().height - before).abs() > 1.0, "the Top face zooms to the extents");
    assert!(t.h.state().session.pending_window.is_none(), "nothing was clicked in the drawing");
    assert_eq!(t.crosshair(), crosshair);
    assert!(t.h.state().canvas.cursor.is_some(), "the crosshair is still on screen");
    // With a command running, the cube is still the cube.
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    t.web_tap(Layout::new(t.h.state().canvas.rect.unwrap()).home.center());
    assert!(t.h.state().session.current_prompt().unwrap().base.is_none(), "no point placed");
}

#[test]
fn a_long_press_opens_the_right_click_menu_whenever_the_finger_lifts() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    t.web_tap(at);
    assert_eq!(t.running().as_deref(), Some("line"));
    // The command's own menu; a tap on the drawing closes that and places nothing.
    let first = t.h.state().session.current_prompt().unwrap().base;
    for extra in [3.0 * STEP, HELD] {
        t.long_press(at, extra);
        assert!(t.menu_open(), "the command menu");
        t.web_tap(at);
        assert!(!t.menu_open());
        assert_eq!(t.running().as_deref(), Some("line"));
        assert_eq!(t.h.state().session.current_prompt().unwrap().base, first);
    }
    t.h.state_mut().session.cancel();
    t.h.run_steps(2);
    assert_eq!(t.running(), None);

    t.long_press(at, HELD);
    assert!(t.menu_open(), "the shortcut menu stays open after the finger lifts");
    t.web_tap(at);
    assert!(!t.menu_open());
    t.long_press(at, 3.0 * STEP);
    assert!(t.menu_open(), "lifted as soon as it is a long press");
    // A tap on the drawing closes it, and clicks neither the menu nor the drawing.
    t.web_tap(at);
    assert!(!t.menu_open());
    assert!(t.h.state().session.pending_window.is_none());
    assert_eq!(t.running(), None);
    // The next tap is a click again.
    t.web_tap(at);
    assert!(t.h.state().session.pending_window.is_some(), "a click on empty space starts a selection window");
}

#[test]
fn a_two_finger_tap_is_enter_in_a_command() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    let other = at + vec2(80.0, 0.0);
    t.web_tap(at);
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    t.web_tap(at);
    let view = t.view();
    t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
    t.frame(vec![touch(2, TouchPhase::Start, other)]);
    t.frame(vec![touch(2, TouchPhase::End, other)]);
    t.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
    t.wait(0.5);
    assert_eq!(t.running(), None, "Enter ends LINE");
    assert!(!t.menu_open());
    assert_eq!(t.view(), view);
}

#[test]
fn a_double_tap_held_still_holds_the_button_and_opens_no_menu() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
    t.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
    t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
    t.wait(1.5);
    assert!(t.h.state().touch.pressing());
    assert!(!t.menu_open());
}

#[test]
fn the_start_page_takes_taps_where_the_finger_is() {
    let mut t = Touches::new(true);
    let canvas = t.h.state().canvas.rect.unwrap();
    t.web_tap(canvas.center());
    t.h.state_mut().ui.start_tab = true;
    t.wait(3.0 * STEP);
    assert_eq!(t.h.state().touch.crosshair(), None);
    assert_eq!(t.h.ctx.pointer_hover_pos(), None, "no invisible pointer");
    let docs = t.h.state().session.docs.len();
    // A tap on the page's bare part, a drag and a long press do nothing.
    t.web_tap(canvas.center() + vec2(200.0, 200.0));
    t.long_press(canvas.center() + vec2(200.0, 200.0), HELD);
    assert!(t.h.state().ui.start_tab && t.h.state().session.docs.len() == docs);
    // The page's "New" button, the second in its left column.
    let page = t.h.state().canvas.rect.unwrap();
    let new = (0..60).map(|i| Pos2::new(60.0, page.top() + 100.0 + 5.0 * i as f32)).find(|p| {
        t.frame(vec![Event::PointerMoved(*p)]);
        t.h.ctx.viewport(|v| v.hits.click.is_some_and(|w| w.rect.width() == 220.0))
    });
    let new = new.expect("the Start page has buttons") + vec2(0.0, 17.0 + 44.0);
    t.web_tap(new);
    assert!(!t.h.state().ui.start_tab, "New opened a drawing");
    assert_eq!(t.h.state().session.docs.len(), docs + 1);
}

#[test]
fn a_native_touch_drives_the_crosshair_unless_is_pen_says_it_is_a_pens() {
    let mut t = Touches::new(true);
    t.h.state_mut().touch = TouchMouse::native();
    t.h.state_mut().services.is_pen = Some(Box::new(|id| Some(id == 9)));
    let tap = |t: &mut Touches, id: u64, at: Pos2| {
        t.frame(vec![touch(id, TouchPhase::Start, at), Event::PointerMoved(at), press(at, true)]);
        t.frame(vec![touch(id, TouchPhase::End, at), press(at, false), Event::PointerGone]);
        t.wait(DOUBLE_TIME + 3.0 * STEP);
    };
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    tap(&mut t, 1, at);
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    let crosshair = t.canvas_point(t.crosshair());
    tap(&mut t, 1, at);
    let base = t.h.state().session.current_prompt().unwrap().base.expect("a finger taps at the crosshair");
    assert!(base.near(crosshair, 1e-6), "{base:?}");
    tap(&mut t, 9, at);
    let base = t.h.state().session.current_prompt().unwrap().base.unwrap();
    assert!(base.near(t.canvas_point(at), 1e-6), "a pen's touch places the point where it is: {base:?}");
}

#[test]
fn a_small_two_finger_tap_is_enter_and_leaves_the_view_alone() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    let other = at + vec2(80.0, 0.0);
    t.web_tap(at);
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    t.web_tap(at);
    let view = t.view();
    let by = vec2(8.0, 0.0);
    t.frame(vec![touch(1, TouchPhase::Start, at), touch(2, TouchPhase::Start, other)]);
    t.frame(vec![touch(1, TouchPhase::Move, at + by), touch(2, TouchPhase::Move, other + by)]);
    t.frame(vec![touch(1, TouchPhase::Move, at + by), touch(2, TouchPhase::Move, other + by * 0.5)]);
    assert_eq!(t.view(), view, "fingers that may still tap move nothing");
    t.frame(vec![touch(1, TouchPhase::End, at + by), touch(2, TouchPhase::End, other + by * 0.5)]);
    t.wait(0.5);
    assert_eq!(t.running(), None, "Enter ends LINE");
    assert_eq!(t.view(), view);
}

#[test]
fn a_slow_two_finger_pan_loses_none_of_its_motion() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(50.0, 50.0));
    // With the crosshair on screen, two fingers may be a tap.
    t.tap(at);
    let world = t.canvas_point(at);
    let (a, b) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0));
    t.frame(vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b)]);
    for i in 1..=10 {
        let d = vec2(3.0 * i as f32, 0.0);
        t.frame(vec![touch(1, TouchPhase::Move, a + d), touch(2, TouchPhase::Move, b + d)]);
    }
    let moved = t.screen_of(world);
    assert!((moved - (at + vec2(30.0, 0.0))).length() < 1.0, "{at:?} to {moved:?}");
}

#[test]
fn a_pinch_zooms_about_the_fingers_wherever_the_crosshair_is() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(40.0, 60.0));
    t.tap(at);
    // The crosshair over the ViewCube, a control above the drawing.
    let cube = Layout::new(t.h.state().canvas.rect.unwrap()).center;
    let by = cube - t.crosshair();
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.wait(SETTLE_TIME);
    t.frame(vec![touch(1, TouchPhase::Move, at + by)]);
    t.frame(vec![touch(1, TouchPhase::End, at + by)]);
    t.wait(0.5);
    assert!(t.crosshair().distance(cube) < 1.0);
    let pinch = |t: &mut Touches, off: egui::Vec2| {
        let half = |d: f32| (at + off - vec2(d, 0.0), at + off + vec2(d, 0.0));
        let (a, b) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0));
        t.frame(vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b)]);
        t.wait(SETTLE_TIME);
        let (a, b) = half(50.0);
        t.frame(vec![touch(1, TouchPhase::Move, a), touch(2, TouchPhase::Move, b)]);
        let before = t.view();
        let (a, b) = half(100.0);
        t.frame(vec![touch(1, TouchPhase::Move, a), touch(2, TouchPhase::Move, b)]);
        t.frame(vec![touch(1, TouchPhase::End, a), touch(2, TouchPhase::End, b)]);
        t.wait(0.5);
        (before, t.view())
    };
    let world = t.canvas_point(at);
    let (before, after) = pinch(&mut t, egui::Vec2::ZERO);
    assert!((after.height - before.height / 2.0).abs() < 0.01 * before.height, "{} to {}", before.height, after.height);
    assert!((t.screen_of(world) - at).length() < 1.0, "about the fingers");
    // With the fingers off the drawing it neither pans nor zooms, about the crosshair either.
    let canvas = t.h.state().canvas.rect.unwrap();
    t.frame(vec![Event::PointerMoved(canvas.center())]);
    let (before, after) = pinch(&mut t, vec2(0.0, canvas.bottom() + 20.0 - at.y));
    assert_eq!(before, after);
}

#[test]
fn a_tap_waiting_to_click_does_not_click_in_the_drawing_opened_meanwhile() {
    // The other drawing opens while the tap waits, or with its press already seen.
    for frames in [0, 1] {
        let mut t = Touches::new(true);
        let at = t.screen_of(Vec2::new(30.0, 70.0));
        t.web_tap(at);
        t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
        t.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
        if frames > 0 {
            while !t.h.ctx.input(|i| i.pointer.primary_down()) {
                t.frame(Vec::new());
            }
        }
        t.h.state_mut().session.open_drawing(Drawing::new_imperial(), "Second", None);
        t.wait(0.6);
        assert!(t.h.state().session.pending_window.is_none(), "no selection window was started");
        assert!(!t.h.ctx.input(|i| i.pointer.any_down()));
        // The next tap is the new drawing's own.
        t.web_tap(at);
        assert!(t.h.state().session.pending_window.is_some());
    }
}

#[test]
fn touches_of_a_hidden_window_wait_until_it_shows() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    let ctx = t.h.ctx.clone();
    let tap = vec![press(at, true), touch(1, TouchPhase::Start, at), press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)];
    let mut raw = egui::RawInput { time: Some(t.now), events: tap.clone(), ..Default::default() };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().occluded = Some(true);
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(false);
    // eframe keeps what the hook leaves, and hands it over again in every hidden tick.
    for _ in 0..3 {
        t.h.state_mut().touch_hook(&ctx, &mut raw);
        assert_eq!(raw.events, tap);
    }
    t.frame(raw.events);
    let mut clicks = 0;
    for _ in 0..40 {
        t.frame(Vec::new());
        clicks += usize::from(t.h.ctx.input(|i| i.pointer.primary_pressed()));
    }
    assert_eq!(clicks, 1, "one tap, one click");
}

#[test]
fn a_press_held_when_the_start_page_opens_leaves_no_selection_window() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
    t.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
    while !t.h.ctx.input(|i| i.pointer.primary_down()) {
        t.frame(Vec::new());
    }
    t.h.state_mut().ui.start_tab = true;
    t.wait(0.2);
    t.h.state_mut().ui.start_tab = false;
    t.wait(1.0);
    t.frame(vec![Event::PointerMoved(at)]);
    t.wait(0.2);
    assert!(t.h.state().session.pending_window.is_none());
}

/// A Shift+drag that begins on one drawing is no Zoom Window on the next, also when the drawing
/// changes before the pointer has moved; one that begins on the drawing is.
#[test]
fn a_shift_press_from_another_drawing_never_zooms_this_one() {
    for (another, before_the_drag) in [(true, true), (true, false), (false, true)] {
        let mut t = Touches::new(true);
        let (a, b) = (t.screen_of(Vec2::new(30.0, 30.0)), t.screen_of(Vec2::new(60.0, 60.0)));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
        t.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT), Event::PointerMoved(a), button(a, true)]);
        if !before_the_drag {
            t.frame(vec![Event::PointerMoved(a + vec2(30.0, -30.0))]);
            t.frame(Vec::new());
        }
        if another {
            t.h.state_mut().session.open_drawing(Drawing::new_imperial(), "Another", None);
        }
        t.wait(0.1);
        let view = t.view();
        for i in 1..=4 {
            t.frame(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))]);
        }
        t.frame(vec![button(b, false)]);
        t.wait(0.2);
        let now = t.view();
        let same = now.center.near(view.center, 1e-9) && (now.height - view.height).abs() < 1e-9;
        assert_eq!(same, another, "before the drag: {before_the_drag}");
    }
}

/// Two drawings open, the first on screen with a circle at its centre, which is also where a tap
/// clicks; the second has one there too.
fn two_drawings() -> Touches {
    let mut t = Touches::new(true);
    let circle = json!({"center": [50, 50], "radius": 5});
    t.h.state_mut().session.execute("circle", &circle).unwrap();
    t.h.state_mut().session.open_drawing(Drawing::new_imperial(), "Second", None);
    t.h.state_mut().session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    t.h.state_mut().session.execute("circle", &circle).unwrap();
    t.h.run_steps(3);
    t.frame(next_drawing());
    t.h.run_steps(2);
    assert_eq!(t.h.state().session.active, 0);
    t
}

/// Ctrl+Tab.
fn next_drawing() -> Vec<Event> {
    let modifiers = Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), ..Modifiers::NONE };
    let key = |pressed| Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers };
    vec![Event::ModifiersChanged(modifiers), key(true), key(false), Event::ModifiersChanged(Modifiers::NONE)]
}

/// The frame that brings a tap's press or its release also changes the drawing, by a command that
/// runs after the input hook and before the canvas.
#[test]
fn a_tap_whose_frame_changes_the_drawing_does_nothing_in_the_next_one() {
    let cases = [("press", false), ("release", true), ("release on the ViewCube", true), ("press on the UCS pill", false)];
    for (what, release) in cases {
        let (on_cube, on_pill) = (what.ends_with("ViewCube"), what.ends_with("pill"));
        let mut t = two_drawings();
        let at = t.screen_of(Vec2::new(30.0, 70.0));
        t.web_tap(at);
        let cube = Layout::new(t.h.state().canvas.rect.unwrap());
        let to = match (on_cube, on_pill) {
            (true, _) => cube.center,
            (_, true) => cube.pill.center(),
            _ => t.screen_of(Vec2::new(55.0, 50.0)), // the circle's edge
        };
        let by = to - t.crosshair();
        t.frame(vec![touch(1, TouchPhase::Start, at)]);
        t.wait(SETTLE_TIME);
        t.frame(vec![touch(1, TouchPhase::Move, at + by)]);
        t.frame(vec![touch(1, TouchPhase::End, at + by)]);
        t.wait(0.5);
        t.frame(vec![touch(1, TouchPhase::Start, at)]);
        t.frame(vec![touch(1, TouchPhase::End, at)]);
        // The frame in which the tap's window ends, or the one after it.
        let lifted = t.now;
        while t.now + STEP < lifted + DOUBLE_TIME {
            t.frame(Vec::new());
        }
        if release {
            t.frame(Vec::new());
            assert!(t.h.ctx.input(|i| i.pointer.primary_pressed()), "{what}");
        }
        t.frame_that_switches();
        assert!(t.h.ctx.input(|i| if release { i.pointer.primary_released() } else { i.pointer.primary_pressed() }), "{what}: in the same frame");
        assert_eq!(t.h.state().session.active, 1);
        let view = t.view();
        while t.now < lifted + 1.0 {
            assert!(!t.menu_open(), "{what}: no menu");
            t.frame(Vec::new());
        }
        assert!(t.h.state().session.selection().is_empty(), "{what}: nothing was picked");
        assert!(t.h.state().session.pending_window.is_none(), "{what}: no selection window");
        assert_eq!(t.view(), view, "{what}");
        // The next tap is this drawing's own.
        t.web_tap(at);
        if on_cube {
            assert_ne!(t.view(), view, "the ViewCube zooms to the extents");
        } else if on_pill {
            assert!(t.menu_open(), "the coordinate system menu");
        } else {
            assert_eq!(t.h.state().session.selection().len(), 1);
        }
    }
}

#[test]
fn a_mouse_click_whose_frame_changes_the_drawing_still_counts() {
    let mut t = two_drawings();
    let to = t.screen_of(Vec2::new(55.0, 50.0));
    t.frame(vec![Event::PointerMoved(to)]);
    t.frame([next_drawing(), vec![press(to, true), press(to, false)]].concat());
    assert_eq!(t.h.state().session.active, 1);
    t.wait(0.2);
    assert_eq!(t.h.state().session.selection().len(), 1);
}

#[test]
fn two_fingers_that_move_rest_and_lift_lose_none_of_their_motion() {
    // With a frame when they are no tap any more, or none between the motion and the lift: of both
    // at once, or of one while they may still be a tap and then of the other.
    for lift in ["after a frame", "both late", "one late"] {
        let mut t = Touches::new(true);
        let at = t.screen_of(Vec2::new(50.0, 50.0));
        t.tap(at);
        let world = t.canvas_point(at);
        let (a, b, by) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0), vec2(8.0, 0.0));
        t.frame(vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b)]);
        t.frame(vec![touch(1, TouchPhase::Move, a + by), touch(2, TouchPhase::Move, b + by)]);
        let ends = [touch(1, TouchPhase::End, a + by), touch(2, TouchPhase::End, b + by)];
        match lift {
            "after a frame" => {
                // With no input, frames come only as long as they are asked for.
                let mut frames = 0;
                while t.h.state().touch.busy() {
                    t.frame(Vec::new());
                    frames += 1;
                    assert!(frames < 60, "resting fingers do not ask for frames for ever");
                }
                assert!((t.screen_of(world) - (at + by)).length() < 0.5, "before they lift");
                t.frame(ends.to_vec());
            }
            "both late" => {
                t.now += TAP_TIME;
                t.frame(ends.to_vec());
            }
            _ => {
                t.frame(ends[..1].to_vec());
                assert!((t.screen_of(world) - at).length() < 0.5, "still a tap if the other lifts now");
                t.now += TAP_TIME;
                t.frame(ends[1..].to_vec());
            }
        }
        t.wait(0.5);
        let moved = t.screen_of(world);
        assert!((moved - (at + by)).length() < 0.5, "{lift}: {at:?} to {moved:?}");
        assert!(!t.menu_open() && t.running().is_none(), "{lift}: no right-click");
    }
}

#[test]
fn two_fingers_take_no_motion_over_from_the_two_before_them() {
    for replaced_in_one_frame in [true, false] {
        let mut t = Touches::new(true);
        let at = t.screen_of(Vec2::new(50.0, 50.0));
        t.tap(at);
        let world = t.canvas_point(at);
        let (a, b, by) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0), vec2(8.0, 0.0));
        let land = |first: u64| vec![touch(first, TouchPhase::Start, a), touch(first + 1, TouchPhase::Start, b)];
        let lift = |first: u64, by| vec![touch(first, TouchPhase::End, a + by), touch(first + 1, TouchPhase::End, b + by)];
        t.frame(land(1));
        t.frame(vec![touch(1, TouchPhase::Move, a + by), touch(2, TouchPhase::Move, b + by)]);
        if replaced_in_one_frame {
            t.frame([lift(1, by), land(3)].concat());
        } else {
            t.frame(lift(1, by));
            t.frame(land(3));
        }
        t.wait(0.5);
        assert!((t.screen_of(world) - at).length() < 0.5, "in one frame: {replaced_in_one_frame}");
        // Their own motion counts.
        t.frame(vec![touch(3, TouchPhase::Move, a - by), touch(4, TouchPhase::Move, b - by)]);
        assert!((t.screen_of(world) - (at - by)).length() < 0.5, "in one frame: {replaced_in_one_frame}");
    }
}

#[test]
fn a_long_press_whose_release_changes_the_drawing_opens_no_menu_in_the_next_one() {
    // How many frames the right button stays down, from a first go without the key.
    let hold = |switch_after: Option<usize>| {
        let mut t = two_drawings();
        let at = t.screen_of(Vec2::new(30.0, 70.0));
        t.web_tap(at);
        t.frame(vec![touch(1, TouchPhase::Start, at)]);
        while !t.h.ctx.input(|i| i.pointer.secondary_down()) {
            t.frame(Vec::new());
        }
        let mut frames = 0;
        while t.h.ctx.input(|i| i.pointer.secondary_down()) {
            t.frame(if switch_after == Some(frames) { next_drawing() } else { Vec::new() });
            frames += 1;
        }
        let active = t.h.state().session.active;
        t.h.run_steps(2);
        (frames, active, t.menu_open())
    };
    let (frames, active, menu) = hold(None);
    assert_eq!((active, menu), (0, true), "the shortcut menu");
    assert_eq!(hold(Some(frames - 1)), (frames, 1, false));
}

#[test]
fn a_pan_whose_frame_changes_the_drawing_leaves_the_next_one_where_it_is() {
    // The fingers move in that frame, or lift in it with their motion still held back.
    for lifts in [false, true] {
        let mut t = two_drawings();
        t.frame(next_drawing());
        let second = t.view();
        t.frame(next_drawing());
        assert_eq!(t.h.state().session.active, 0);
        let (a, b) = (t.screen_of(Vec2::new(40.0, 50.0)), t.screen_of(Vec2::new(60.0, 50.0)));
        // With the crosshair on screen, two fingers may be a tap.
        t.tap(a);
        t.frame(vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b)]);
        let by = vec2(if lifts { 8.0 } else { 60.0 }, 0.0);
        let both = |phase| vec![touch(1, phase, a + by), touch(2, phase, b + by)];
        if lifts {
            t.frame(both(TouchPhase::Move));
            t.now += TAP_TIME;
        } else {
            t.wait(SETTLE_TIME);
        }
        t.frame([next_drawing(), both(if lifts { TouchPhase::End } else { TouchPhase::Move })].concat());
        assert_eq!(t.h.state().session.active, 1);
        t.wait(0.2);
        assert_eq!(t.view(), second, "lifts: {lifts}");
    }
}

#[test]
fn a_tap_beside_a_palette_opened_from_its_icon_picks_and_leaves_it_open() {
    let mut t = Touches::new(true);
    t.h.state_mut().session.execute("circle", &json!({"center": [50, 50], "radius": 5})).unwrap();
    t.h.state_mut().run("ui.dock", json!({"action":{"SetIconic":{"panel":"layers","iconic":true}}})).unwrap();
    t.h.run_steps(4);
    let right = t.h.state().canvas.rect.unwrap().right() - 1.0;
    let icon = t.h.query_all_by_label("Properties").map(|n| n.rect()).find(|r| r.left() >= right).expect("the palette's icon");
    t.web_tap(icon.center());
    let palettes = |t: &Touches| craft::ui::runtime::overlay::open_popups(&t.h.ctx).len();
    assert_eq!(palettes(&t), 1);
    let at = t.screen_of(Vec2::new(20.0, 70.0));
    t.web_tap(at);
    let by = t.screen_of(Vec2::new(55.0, 50.0)) - t.crosshair();
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.wait(SETTLE_TIME);
    t.frame(vec![touch(1, TouchPhase::Move, at + by)]);
    t.frame(vec![touch(1, TouchPhase::End, at + by)]);
    t.wait(0.5);
    t.web_tap(at);
    assert_eq!(t.h.state().session.selection().len(), 1);
    assert_eq!(palettes(&t), 1, "the palette stays open");
}

#[test]
fn a_shift_drag_that_begins_in_the_frame_the_drawing_changes_zooms_the_new_one() {
    let mut t = two_drawings();
    let (a, b) = (t.screen_of(Vec2::new(30.0, 30.0)), t.screen_of(Vec2::new(60.0, 60.0)));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
    t.frame(vec![Event::PointerMoved(a)]);
    t.frame([next_drawing(), vec![Event::ModifiersChanged(Modifiers::SHIFT), button(a, true)]].concat());
    assert_eq!(t.h.state().session.active, 1);
    let view = t.view();
    for i in 1..=4 {
        t.frame(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))]);
    }
    t.frame(vec![button(b, false)]);
    t.wait(0.2);
    assert!(t.view().height < view.height, "zoomed to the window");
}

/// A finger on an arm opens the coordinate system menu with the crosshair far away, in a turned view
/// too; between the arms it is the drawing's.
#[test]
fn a_finger_on_the_ucs_icon_opens_its_menu_with_no_hover_before_it() {
    for twist in [0.0, 0.5, std::f64::consts::FRAC_PI_4] {
        let mut t = Touches::new(true);
        t.set_twist(twist);
        t.h.run_steps(2);
        let app = t.h.state();
        let (rect, xf) = (app.canvas.rect.unwrap(), app.canvas.xf.unwrap());
        let place = cadcraft_ui_egui::viewcube::IconPlace::of(app, rect, twist, |p| xf.to_screen(p));
        t.web_tap(t.screen_of(Vec2::new(60.0, 60.0)));
        let crosshair = t.crosshair();
        for arm in [place.x, place.y] {
            for along in [3.0, 30.0, 55.0] {
                t.web_tap(place.origin + arm * along);
                assert!(t.menu_open(), "twist {twist}, {along} along {arm:?}");
                assert!(t.h.state().session.pending_window.is_none());
                assert_eq!(t.crosshair(), crosshair);
                t.web_tap(t.screen_of(Vec2::new(60.0, 60.0)));
                assert!(!t.menu_open(), "a tap on the drawing closes it");
            }
        }
        t.web_tap(place.origin + (place.x + place.y) * 30.0);
        assert!(!t.menu_open());
        assert!(t.h.state().session.pending_window.is_some(), "twist {twist}: between the arms the tap clicks at the crosshair");
    }
}

#[test]
fn a_key_after_a_tap_comes_after_its_click() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    t.h.state_mut().start("line");
    t.h.run_steps(2);
    t.web_tap(at);
    let by = vec2(80.0, 0.0);
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.wait(SETTLE_TIME);
    t.frame(vec![touch(1, TouchPhase::Move, at + by)]);
    t.frame(vec![touch(1, TouchPhase::End, at + by)]);
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.frame(vec![touch(1, TouchPhase::End, at)]);
    let key = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    t.frame(vec![key(true)]);
    t.frame(vec![key(false)]);
    t.wait(0.5);
    assert_eq!(t.running(), None, "Enter ends LINE");
    assert_eq!(t.h.state().session.doc().unwrap().model.iter().count(), 1, "with the point tapped before it");
    assert!(t.h.state().session.pending_window.is_none() && t.h.state().session.selection().is_empty(), "and no click is left over");
}

#[test]
fn a_finger_makes_another_tiled_viewport_current() {
    let mut t = Touches::new(true);
    t.h.state_mut().run("-vports", json!({"option": "2", "arrangement": "vertical"})).unwrap();
    t.h.run_steps(3);
    let before = t.h.state().canvas.rect.unwrap();
    let full = t.h.ctx.content_rect();
    let side = if before.center().x > full.center().x - 100.0 { -1.0 } else { 1.0 };
    t.web_tap(before.center() + vec2(side * before.width(), 0.0));
    let after = t.h.state().canvas.rect.unwrap();
    assert!((after.center().x - before.center().x) * side > 10.0, "{before:?} to {after:?}");
}

#[test]
fn two_fingers_that_move_and_lift_in_one_frame_move_the_view() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(50.0, 50.0));
    t.tap(at);
    let world = t.canvas_point(at);
    let height = t.view().height;
    let (a, b) = (at - vec2(50.0, 0.0), at + vec2(50.0, 0.0));
    // Moved by (40, 20) and twice as far apart.
    let (to_a, to_b) = (at + vec2(-60.0, 20.0), at + vec2(140.0, 20.0));
    t.frame(vec![touch(1, TouchPhase::Start, a), touch(2, TouchPhase::Start, b)]);
    t.frame(vec![
        touch(1, TouchPhase::Move, to_a),
        touch(2, TouchPhase::Move, to_b),
        touch(1, TouchPhase::End, to_a),
        touch(2, TouchPhase::End, to_b),
    ]);
    t.wait(0.3);
    assert!((t.view().height - height / 2.0).abs() < 1e-3 * height, "{height} to {}", t.view().height);
    let now = t.screen_of(world);
    assert!((now - (at + vec2(40.0, 20.0))).length() < 1.0, "the point under the fingers went with them: {now:?}");
    assert!(!t.menu_open());
}

/// The row is picked when the finger lifts, where the release was: the pointer is not gone yet then.
#[test]
fn a_finger_picks_a_dynamic_input_option() {
    let mut t = Touches::new(true);
    t.h.state_mut().start("line");
    for p in ["10,10", "40,10", "40,40"] {
        t.h.state_mut().cmdline(p);
    }
    t.h.run_steps(2);
    let at = t.screen_of(Vec2::new(50.0, 50.0));
    t.web_tap(at);
    let before = t.h.state().session.doc().unwrap().model.iter().count();
    t.h.state_mut().cmd.options = cadcraft_ui_egui::dyninput::OptionsMenu::open(&["Close".to_string(), "Undo".to_string()]);
    t.wait(0.1);
    let row = t.h.state().cmd.option_rows.iter().find(|(_, name)| name == "Close").expect("the row is shown").0;
    t.web_tap(row.center());
    assert_eq!(t.running(), None, "Close ends LINE");
    assert_eq!(t.h.state().session.doc().unwrap().model.iter().count(), before + 1);
}

#[test]
fn a_button_held_long_at_the_crosshair_opens_no_menu_and_still_pans() {
    let hold = |t: &mut Touches, at: Pos2| {
        t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
        t.frame(vec![press(at, false), Event::PointerGone, touch(1, TouchPhase::End, at)]);
        t.frame(vec![press(at, true), touch(1, TouchPhase::Start, at)]);
        t.wait(1.5);
    };
    // With the crosshair on the ViewCube.
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    let by = Layout::new(t.h.state().canvas.rect.unwrap()).center - t.crosshair();
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.wait(SETTLE_TIME);
    t.frame(vec![touch(1, TouchPhase::Move, at + by)]);
    t.frame(vec![touch(1, TouchPhase::End, at + by)]);
    hold(&mut t, at);
    assert!(t.h.state().touch.pressing() && !t.menu_open());
    // PAN, started after the hold would be a long touch to egui.
    let mut t = Touches::new(true);
    t.web_tap(at);
    t.h.state_mut().start("pan");
    t.h.run_steps(2);
    assert!(t.h.state().session.realtime_pan_active());
    let center = t.view().center;
    hold(&mut t, at);
    for i in 1..=4 {
        t.frame(vec![touch(1, TouchPhase::Move, at + vec2(15.0 * i as f32, 0.0))]);
    }
    assert!((t.view().center.x - center.x).abs() > 1.0, "the drawing follows the finger");
}

#[test]
fn a_double_tap_soon_after_a_tap_is_one_double_click() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(30.0, 70.0));
    t.web_tap(at);
    let mut clicks = Vec::new();
    let mut frame = |t: &mut Touches, events: Vec<Event>| {
        t.frame(events);
        t.h.ctx.input(|i| {
            if i.pointer.any_released() {
                clicks.push(i.pointer.button_double_clicked(PointerButton::Primary));
            }
        });
    };
    let tap = |t: &mut Touches, frame: &mut dyn FnMut(&mut Touches, Vec<Event>)| {
        frame(t, vec![touch(1, TouchPhase::Start, at)]);
        frame(t, vec![touch(1, TouchPhase::End, at)]);
    };
    tap(&mut t, &mut frame);
    let until = t.now + DOUBLE_TIME + STEP;
    while t.now < until {
        frame(&mut t, Vec::new());
    }
    tap(&mut t, &mut frame);
    tap(&mut t, &mut frame);
    for _ in 0..40 {
        frame(&mut t, Vec::new());
    }
    assert_eq!(clicks, [false, false, true]);
}

#[test]
fn a_cancelled_touch_on_a_control_lets_its_button_go_and_clicks_nothing() {
    for native in [false, true] {
        let mut t = Touches::new(true);
        if native {
            t.h.state_mut().touch = TouchMouse::native();
        }
        let at = t.screen_of(Vec2::new(30.0, 70.0));
        t.h.state_mut().session.execute("circle", &json!({"center": [10, 10], "radius": 5})).unwrap();
        t.h.run_steps(2);
        let cube = Layout::new(t.h.state().canvas.rect.unwrap()).center;
        let events = |phase, at| match (native, phase) {
            (false, TouchPhase::Start) => vec![press(at, true), touch(1, phase, at)],
            (false, TouchPhase::Cancel) => vec![touch(1, phase, at)],
            (true, TouchPhase::Start) => vec![touch(1, phase, at), Event::PointerMoved(at), press(at, true)],
            _ => vec![touch(1, phase, at), Event::PointerGone],
        };
        t.web_tap(at);
        let view = t.view();
        t.frame(events(TouchPhase::Start, cube));
        t.frame(Vec::new());
        assert!(t.h.ctx.input(|i| i.pointer.primary_down()), "native: {native}");
        t.frame(events(TouchPhase::Cancel, cube));
        t.wait(0.2);
        assert!(!t.h.ctx.input(|i| i.pointer.any_down()), "native: {native}");
        assert_eq!(t.view(), view, "native: {native}: the ViewCube was not clicked");
    }
}
