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
    /// A command of the next frame, which runs after the input hook.
    command: Option<fn(&mut CadApp)>,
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
        Self { h, now: 100.0, hooked, command: None }
    }

    /// One frame carrying `events`, after the hook the web app installs when `hooked`.
    fn frame(&mut self, events: Vec<Event>) {
        self.now += STEP;
        let mut raw = egui::RawInput { time: Some(self.now), events, ..Default::default() };
        if self.hooked {
            let ctx = self.h.ctx.clone();
            self.h.state_mut().touch_hook(&ctx, &mut raw);
        }
        if let Some(run) = self.command.take() {
            run(self.h.state_mut());
        }
        // Not `Harness::event`, which gives every event a frame of its own.
        self.h.input_mut().events.extend(raw.events);
        self.h.run_steps(1);
    }

    /// Move the crosshair to `to`.
    fn aim(&mut self, to: Pos2) {
        let (at, by) = (self.screen_of(Vec2::new(50.0, 50.0)), to - self.crosshair());
        self.frame(vec![touch(1, TouchPhase::Start, at)]);
        self.wait(SETTLE_TIME);
        self.frame(vec![touch(1, TouchPhase::Move, at + by)]);
        self.frame(vec![touch(1, TouchPhase::End, at + by)]);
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
    // The crosshair and its selection window stay, and follow the finger.
    for i in 1..=4 {
        t.frame(vec![touch(1, TouchPhase::Move, at + vec2(15.0, 10.0) * i as f32)]);
        let cursor = t.h.state().canvas.cursor.expect("the crosshair is on the drawing");
        assert!(cursor.near(t.canvas_point(t.crosshair()), 1e-6));
    }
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
fn a_pinch_zooms_about_the_fingers_wherever_the_crosshair_is() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(40.0, 60.0));
    t.tap(at);
    // The crosshair over the ViewCube, a control above the drawing.
    let cube = Layout::new(t.h.state().canvas.rect.unwrap()).center;
    t.aim(cube);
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
fn two_fingers_that_move_rest_and_lift_lose_none_of_their_motion() {
    for frames_come in [true, false] {
        let mut t = Touches::new(true);
        let at = t.screen_of(Vec2::new(50.0, 50.0));
        t.tap(at);
        let world = t.canvas_point(at);
        let by = vec2(8.0, 0.0);
        let both = |phase, by| vec![touch(1, phase, at - vec2(50.0, 0.0) + by), touch(2, phase, at + vec2(50.0, 0.0) + by)];
        t.frame(both(TouchPhase::Start, vec2(0.0, 0.0)));
        t.frame(both(TouchPhase::Move, by));
        // Without input, frames come only while they are asked for.
        while frames_come && t.h.state().touch.busy() {
            t.frame(Vec::new());
        }
        t.now += TAP_TIME;
        t.frame(both(TouchPhase::End, by));
        t.wait(0.5);
        let moved = t.screen_of(world);
        assert!((moved - (at + by)).length() < 0.5, "frames before the lift: {frames_come}: {at:?} to {moved:?}");
        assert!(!t.menu_open());
    }
}

#[test]
fn two_fingers_take_no_motion_over_from_the_two_before_them() {
    let mut t = Touches::new(true);
    let at = t.screen_of(Vec2::new(50.0, 50.0));
    t.tap(at);
    let view = t.view();
    let both = |first, phase, by| vec![touch(first, phase, at - vec2(50.0, 0.0) + by), touch(first + 1, phase, at + vec2(50.0, 0.0) + by)];
    t.frame(both(1, TouchPhase::Start, vec2(0.0, 0.0)));
    t.frame(both(1, TouchPhase::Move, vec2(8.0, 0.0)));
    t.frame([both(1, TouchPhase::End, vec2(8.0, 0.0)), both(3, TouchPhase::Start, vec2(0.0, 0.0))].concat());
    t.wait(0.5);
    assert_eq!(t.view(), view);
}

#[test]
fn a_tap_beside_a_palette_opened_from_its_icon_picks_and_leaves_it_open() {
    let mut t = Touches::new(true);
    t.h.state_mut().run("ui.dock", json!({"action":{"SetIconic":{"panel":"layers","iconic":true}}})).unwrap();
    t.h.run_steps(4);
    let right = t.h.state().canvas.rect.unwrap().right() - 1.0;
    let icon = t.h.query_all_by_label("Properties").map(|n| n.rect()).find(|r| r.left() >= right).expect("the palette's icon");
    t.web_tap(icon.center());
    for _ in 0..2 {
        t.web_tap(t.screen_of(Vec2::new(20.0, 70.0)));
    }
    assert!(t.h.state().session.pending_window.is_some(), "the second tap clicks");
    assert_eq!(craft::ui::runtime::overlay::open_popups(&t.h.ctx).len(), 1, "the palette stays open");
}

#[test]
fn a_finger_on_the_ucs_icon_opens_its_menu_with_no_hover_before_it() {
    for twist in [0.0, 0.5] {
        let mut t = Touches::new(true);
        t.set_twist(twist);
        // A mouse rests on the drawing.
        let drawing = t.screen_of(Vec2::new(70.0, 30.0));
        t.frame(vec![Event::PointerMoved(drawing)]);
        t.h.run_steps(2);
        let app = t.h.state();
        let (rect, xf) = (app.canvas.rect.unwrap(), app.canvas.xf.unwrap());
        let place = cadcraft_ui_egui::viewcube::IconPlace::of(app, rect, twist, |p| xf.to_screen(p));
        for arm in [place.x, place.y] {
            t.web_tap(place.origin + arm * 40.0);
            assert!(t.menu_open() && t.h.state().session.pending_window.is_none(), "twist {twist}, arm {arm:?}");
            t.web_tap(drawing);
            assert!(!t.menu_open(), "a tap on the drawing closes it");
        }
        t.web_tap(place.origin + (place.x + place.y) * 30.0);
        assert!(!t.menu_open() && t.h.state().session.pending_window.is_some(), "twist {twist}: between the arms is the drawing");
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
    t.aim(at);
    t.frame(vec![touch(1, TouchPhase::Start, at)]);
    t.frame(vec![touch(1, TouchPhase::End, at)]);
    t.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    t.wait(0.5);
    assert_eq!(t.running(), None, "Enter ends LINE");
    assert_eq!(t.h.state().session.doc().unwrap().model.iter().count(), 1, "with the point tapped before it");
    assert!(t.h.state().session.pending_window.is_none(), "and no click is left over");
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
        touch(1, TouchPhase::End, to_a + vec2(9.0, 0.0)),
        touch(2, TouchPhase::End, to_b + vec2(9.0, 0.0)),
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
    t.aim(Layout::new(t.h.state().canvas.rect.unwrap()).center);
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

fn open_another(app: &mut CadApp) {
    app.session.open_drawing(Drawing::new_imperial(), "Another", None);
}

fn enter_viewport(app: &mut CadApp) {
    app.run("mspace", json!({})).unwrap();
}

/// As [`enter_viewport`], by an expression typed at a prompt that the next click waits for.
fn answer_enters_viewport(app: &mut CadApp) {
    app.session.cmdline("line").unwrap();
    app.session.cmdline("(progn (repeat 1000000 (setq n 1)) (command) (command \"mspace\"))").unwrap();
    assert!(app.session.lisp_busy());
}

/// A drawing, or a layout with a viewport, with the crosshair on it; and a place to touch.
fn with_crosshair(layout: bool) -> (Touches, Pos2) {
    let mut t = Touches::new(true);
    if layout {
        t.h.state_mut().run("layout.set", json!({"name": "Layout1"})).unwrap();
        t.h.state_mut().run("mview", json!({"p1": [0, 0], "p2": [10, 7]})).unwrap();
        t.h.run_steps(3);
    }
    let at = t.h.state().canvas.rect.unwrap().center() + vec2(-200.0, 120.0);
    t.web_tap(at);
    (t, at)
}

/// A tap and a long press, when a command changes what is on screen while the tap waits, or in the frame
/// of its press or its release.
#[test]
fn a_touch_begun_on_one_drawing_does_nothing_in_the_next() {
    for (layout, change) in [(false, open_another as fn(&mut CadApp)), (true, enter_viewport), (true, answer_enters_viewport)] {
        for lift in [1, 50] {
            let run = |changed_in: Option<usize>| {
                let (mut t, at) = with_crosshair(layout);
                let mut buttons = Vec::new();
                for i in 0..60 {
                    t.command = (changed_in == Some(i)).then_some(change);
                    t.frame(match i {
                        0 => vec![touch(1, TouchPhase::Start, at)],
                        i if i == lift => vec![touch(1, TouchPhase::End, at)],
                        _ => Vec::new(),
                    });
                    if t.h.ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
                        buttons.push(i);
                    }
                }
                (t, buttons)
            };
            let (_, buttons) = run(None);
            assert_eq!(buttons.len(), 2);
            for frame in [vec![2], buttons].concat() {
                let (mut t, _) = run(Some(frame));
                let acted = |t: &Touches| t.menu_open() || t.h.state().session.pending_window.is_some();
                assert!(!acted(&t) && !t.h.ctx.input(|i| i.pointer.any_down()), "lifted in frame {lift}, changed in {frame}");
                t.web_tap(t.h.state().canvas.rect.unwrap().center());
                assert!(acted(&t), "the next tap is this drawing's");
            }
        }
    }
}

#[test]
fn a_mouse_button_acts_only_on_the_drawing_it_went_down_on() {
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        for changed_in in [0, 5, 20] {
            let (mut t, at) = with_crosshair(false);
            t.frame(vec![Event::PointerMoved(at)]);
            t.wait(0.1);
            for i in 0..=20 {
                t.command = (i == changed_in).then_some(open_another as fn(&mut CadApp));
                let event = |pressed| vec![Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }];
                t.frame(if i % 20 == 0 { event(i == 0) } else { Vec::new() });
            }
            t.wait(0.1);
            let acted = t.menu_open() || t.h.state().session.pending_window.is_some();
            assert_eq!(acted, changed_in == 0, "{button:?}, changed in frame {changed_in}");
        }
    }
}
