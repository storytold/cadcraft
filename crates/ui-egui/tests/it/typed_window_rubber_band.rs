//! A `W`, `C` or `BOX` typed at "Select objects" draws its rectangle from the first corner to the
//! cursor, in the look of the implied window a click on empty space opens (#3667).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, Handle, Space};
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Shape, vec2};
use egui_kittest::Harness;
use serde_json::json;

/// The first corner of every rectangle in these tests.
const FIRST: Vec2 = Vec2::new(70.0, 20.0);
/// A cursor position up and to the right of [`FIRST`]: the rectangle holds the vertical line.
const RIGHT: Vec2 = Vec2::new(90.0, 80.0);
/// A cursor position up and to the left of [`FIRST`]: the rectangle holds the horizontal line.
const LEFT: Vec2 = Vec2::new(10.0, 80.0);
/// The upper end of the vertical line: where the Endpoint object snap holds the cursor.
const END: Vec2 = Vec2::new(80.0, 70.0);

/// What is painted of a selection rectangle between two screen corners.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Band {
    /// The colour of the area fill over the whole rectangle.
    fill: Option<Color32>,
    /// A continuous outline around the rectangle (the window look).
    solid: bool,
    /// Short dashes along the rectangle's edges (the crossing look).
    dashed: bool,
}

/// A harness at 60 frames a second with MOVE at "Select objects" and two lines to select: a
/// horizontal one from (20, 50) to (40, 50) and a vertical one at x = 80. Returns the lines'
/// handles with it, in that order.
fn harness() -> (Harness<'static, CadApp>, Vec<Handle>) {
    harness_with(0, None)
}

/// [`harness`] with the running object snaps `osmode` and, after the two lines, one more from
/// `extra[0]` to `extra[1]`, whose handle comes third.
fn harness_with(osmode: u32, extra: Option<[Vec2; 2]>) -> (Harness<'static, CadApp>, Vec<Handle>) {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_imperial(), "Typed window", None);
    session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    session.settings.osmode = osmode;
    session.execute("line", &json!({"points": [[20, 50], [40, 50]]})).unwrap();
    session.execute("line", &json!({"points": [[80, 30], [80, 70]]})).unwrap();
    if let Some([a, b]) = extra {
        session.execute("line", &json!({"points": [[a.x, a.y], [b.x, b.y]]})).unwrap();
    }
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
    let ids = h.state().session.state().unwrap().doc.space(&Space::Model).unwrap().iter().map(|e| e.handle).collect();
    h.state_mut().start("move");
    h.run_steps(2);
    (h, ids)
}

/// Where the drawing point `p` is on screen.
fn screen(h: &Harness<'_, CadApp>, p: Vec2) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(p)
}

/// Move the pointer to the drawing point `p` and draw the frames that show it there.
fn hover(h: &mut Harness<'_, CadApp>, p: Vec2) {
    let pos = screen(h, p);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

/// Click at the drawing point `p` with the pointer at rest, then wait out the double-click
/// interval.
fn click(h: &mut Harness<'_, CadApp>, p: Vec2) {
    let pos = screen(h, p);
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(30);
}

/// Type `text` on the command line and press Enter.
fn typed(h: &mut Harness<'_, CadApp>, text: &str) {
    assert_eq!(h.state_mut().cmdline(text), None, "`{text}` is accepted");
    h.run_steps(2);
}

/// Whether `p` lies on an edge of the screen rectangle between the corners `a` and `b`.
fn on_edge(p: Pos2, a: Pos2, b: Pos2) -> bool {
    let near = |u: f32, v: f32| (u - v).abs() < 0.5;
    Rect::from_two_pos(a, b).expand(0.5).contains(p) && (near(p.x, a.x) || near(p.x, b.x) || near(p.y, a.y) || near(p.y, b.y))
}

/// Whether `p` is a corner of the screen rectangle between the corners `a` and `b`.
fn is_corner(p: Pos2, a: Pos2, b: Pos2) -> bool {
    let near = |u: f32, v: f32| (u - v).abs() < 0.5;
    (near(p.x, a.x) || near(p.x, b.x)) && (near(p.y, a.y) || near(p.y, b.y))
}

/// Add what `shape` paints of the rectangle between `a` and `b` to `band`, counting its dashes
/// (segments no longer than a dash, so the crosshair's arms are not taken for one) in `dashes`.
fn collect(shape: &Shape, a: Pos2, b: Pos2, band: &mut Band, dashes: &mut usize) {
    match shape {
        Shape::Path(path) if path.points.len() >= 4 && path.points.iter().all(|p| is_corner(*p, a, b)) => {
            if path.closed && path.fill != Color32::TRANSPARENT {
                band.fill = Some(path.fill);
            }
            if !path.closed && path.points.len() == 5 {
                band.solid = true;
            }
        }
        Shape::LineSegment { points: [p, q], .. } if on_edge(*p, a, b) && on_edge(*q, a, b) && p.distance(*q) <= 6.0 => *dashes += 1,
        Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, a, b, band, dashes)),
        _ => {}
    }
}

/// What the last frame painted of a selection rectangle from the drawing point `first` to the
/// drawing point `cursor`.
fn band(h: &Harness<'_, CadApp>, first: Vec2, cursor: Vec2) -> Band {
    let (a, b) = (screen(h, first), screen(h, cursor));
    let (mut band, mut dashes) = (Band::default(), 0);
    for clipped in &h.output().shapes {
        collect(&clipped.shape, a, b, &mut band, &mut dashes);
    }
    band.dashed = dashes > 8;
    band
}

/// The look of the implied window MOVE's "Select objects" opens at [`FIRST`]: with the cursor at
/// [`RIGHT`] (a window) and at [`LEFT`] (a crossing). The window is cancelled again.
fn implied_looks(h: &mut Harness<'_, CadApp>) -> (Band, Band) {
    click(h, FIRST);
    assert!(h.state().session.pending_window.is_some(), "a click on empty space opens a window");
    hover(h, RIGHT);
    let window = band(h, FIRST, RIGHT);
    hover(h, LEFT);
    let crossing = band(h, FIRST, LEFT);
    h.state_mut().session.pending_window = None;
    h.run_steps(2);
    assert_eq!(band(h, FIRST, LEFT), Band::default(), "nothing is left of the cancelled window");
    assert!(window.fill.is_some() && window.solid && !window.dashed, "{window:?}");
    assert!(crossing.fill.is_some() && !crossing.solid && crossing.dashed, "{crossing:?}");
    assert_ne!(window.fill, crossing.fill);
    (window, crossing)
}

/// Typed `W`: no rectangle before the first corner; after it the rectangle follows the cursor in
/// the window look, to the left as well as to the right, and the second corner selects.
#[test]
fn a_typed_window_draws_its_rectangle_after_the_first_corner() {
    let (mut h, ids) = harness();
    let (window, _) = implied_looks(&mut h);
    typed(&mut h, "W");
    assert_eq!(h.state().session.current_prompt().unwrap().message, "Specify first corner");
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), Band::default(), "no rectangle before the first corner");
    click(&mut h, FIRST);
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), window, "the rectangle follows the cursor as a window");
    hover(&mut h, LEFT);
    assert_eq!(band(&h, FIRST, LEFT), window, "W is a window to the left too");
    click(&mut h, RIGHT);
    assert_eq!(h.state().session.selection(), vec![ids[1]], "the window took the vertical line");
    hover(&mut h, LEFT);
    assert_eq!(band(&h, FIRST, LEFT), Band::default(), "no rectangle once the window is closed");
}

/// Typed `C`: the rectangle follows the cursor in the crossing look, to the right as well.
#[test]
fn a_typed_crossing_draws_its_rectangle_in_the_crossing_look() {
    let (mut h, ids) = harness();
    let (_, crossing) = implied_looks(&mut h);
    typed(&mut h, "C");
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), Band::default(), "no rectangle before the first corner");
    click(&mut h, FIRST);
    hover(&mut h, LEFT);
    assert_eq!(band(&h, FIRST, LEFT), crossing);
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), crossing, "C is a crossing to the right too");
    click(&mut h, RIGHT);
    assert_eq!(h.state().session.selection(), vec![ids[1]], "the crossing took the vertical line");
}

/// Typed `BOX`: a window while the cursor is right of the first corner, a crossing left of it.
#[test]
fn a_typed_box_draws_a_window_to_the_right_and_a_crossing_to_the_left() {
    let (mut h, ids) = harness();
    let (window, crossing) = implied_looks(&mut h);
    typed(&mut h, "BOX");
    click(&mut h, FIRST);
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), window);
    hover(&mut h, LEFT);
    assert_eq!(band(&h, FIRST, LEFT), crossing);
    click(&mut h, LEFT);
    assert_eq!(h.state().session.selection(), vec![ids[0]], "the box took the horizontal line");
}

/// With the area fill off (SELECTIONAREA 0) the typed window keeps its outline and has no fill,
/// as the implied window does.
#[test]
fn a_typed_window_follows_the_selection_area_setting() {
    let (mut h, _) = harness();
    h.state_mut().session.settings.selectionarea = false;
    typed(&mut h, "W");
    click(&mut h, FIRST);
    hover(&mut h, RIGHT);
    assert_eq!(band(&h, FIRST, RIGHT), Band { fill: None, solid: true, dashed: false });
}

/// Hover at `raw`, a point near [`END`], and check that the Endpoint snap holds the cursor on
/// [`END`] while the pointer itself is somewhere else on screen.
fn hover_snapped(h: &mut Harness<'_, CadApp>, raw: Vec2) {
    hover(h, raw);
    assert!(h.state().canvas.snap.is_some(), "the Endpoint snap is active at the corner prompt");
    let cursor = h.state().canvas.cursor.unwrap();
    assert!(cursor.dist(END) < 1e-9, "the cursor is held on the line's end: {cursor:?}");
    assert!(screen(h, raw).distance(screen(h, END)) > 1.0, "the pointer is off the snapped point");
}

/// Typed `W` with a running object snap: the rectangle is drawn to the snapped point, the corner a
/// click gives, not to the pointer. A line between the two is inside the drawn rectangle and the
/// click selects it.
#[test]
fn a_typed_window_draws_its_rectangle_to_the_snapped_corner() {
    let between = [Vec2::new(79.75, 40.0), Vec2::new(79.75, 60.0)];
    let (mut h, ids) = harness_with(cadcraft_engine::snap::mode::END, Some(between));
    let (window, _) = implied_looks(&mut h);
    typed(&mut h, "W");
    click(&mut h, FIRST);
    assert_eq!(h.state().session.current_prompt().unwrap().message, "Specify opposite corner");
    let raw = Vec2::new(79.5, 70.4);
    hover_snapped(&mut h, raw);
    assert_eq!(band(&h, FIRST, END), window, "the rectangle reaches the snapped point");
    assert_eq!(band(&h, FIRST, raw), Band::default(), "no rectangle to the pointer itself");
    click(&mut h, raw);
    assert!(h.state().session.selection().contains(&ids[2]), "the click selects what the rectangle held");
}

/// Typed `BOX` with a running object snap that takes the cursor across the first corner: the
/// pointer is right of the corner and the snapped point left of it, so the rectangle is drawn as
/// the crossing the click makes.
#[test]
fn a_typed_box_takes_its_direction_from_the_snapped_corner() {
    let between = [Vec2::new(80.1, 40.0), Vec2::new(80.1, 60.0)];
    let (mut h, ids) = harness_with(cadcraft_engine::snap::mode::END, Some(between));
    let (_, crossing) = implied_looks(&mut h);
    typed(&mut h, "BOX");
    let first = Vec2::new(80.25, 20.0);
    click(&mut h, first);
    hover_snapped(&mut h, Vec2::new(80.5, 70.4));
    assert_eq!(band(&h, first, END), crossing, "left of the first corner after the snap: a crossing");
    click(&mut h, Vec2::new(80.5, 70.4));
    assert!(h.state().session.selection().contains(&ids[2]), "the crossing took the line it held");
}
