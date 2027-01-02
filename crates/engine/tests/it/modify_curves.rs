//! TRIM, EXTEND, JOIN and LENGTHEN on elliptical arcs and splines (#466).

use std::f64::consts::{FRAC_PI_2, PI};

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{Ellipse, Spline, Vec2, Vec3};
use serde_json::{Value, json};

fn h(r: &Value) -> String {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string()
}

fn kind(s: &Session, h: &str) -> EntityKind {
    s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind.clone()
}

fn spline(s: &Session, h: &str) -> Spline {
    match kind(s, h) {
        EntityKind::Spline(sp) => sp,
        k => panic!("not a spline: {k:?}"),
    }
}

fn ellipse(s: &Session, h: &str) -> Ellipse {
    match kind(s, h) {
        EntityKind::Ellipse(e) => Ellipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end },
        k => panic!("not an ellipse: {k:?}"),
    }
}

fn ends(sp: &Spline) -> (Vec2, Vec2) {
    let (lo, hi) = sp.domain();
    (sp.eval(lo), sp.eval(hi))
}

fn samples(sp: &Spline, n: usize) -> Vec<Vec2> {
    let (lo, hi) = sp.domain();
    (0..=n).map(|i| sp.eval(lo + (hi - lo) * i as f64 / n as f64)).collect()
}

/// Distance from `p` to the spline (dense sampling, then a ternary search round the best sample).
fn dist_to(sp: &Spline, p: Vec2) -> f64 {
    let (lo, hi) = sp.domain();
    let n = 4000;
    let step = (hi - lo) / n as f64;
    let best = (0..=n).map(|i| lo + step * i as f64).min_by(|a, b| sp.eval(*a).dist(p).total_cmp(&sp.eval(*b).dist(p))).unwrap();
    let (mut a, mut b) = ((best - step).max(lo), (best + step).min(hi));
    for _ in 0..100 {
        let (m1, m2) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if sp.eval(m1).dist(p) < sp.eval(m2).dist(p) {
            b = m2;
        } else {
            a = m1;
        }
    }
    sp.eval((a + b) / 2.0).dist(p)
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

fn length(s: &mut Session, h: &str) -> f64 {
    s.execute("lengthen", &json!({ "handle": h })).unwrap()["length"].as_f64().unwrap()
}

/// An S-shaped open cubic from (0,0) to (9,0); it leaves its end heading along (1,1).
fn s_curve(s: &mut Session) -> String {
    h(&s.execute("spline", &json!({ "control": [[0, 0], [3, 3], [6, -3], [9, 0]] })).unwrap())
}

// ---------------- EXTEND ----------------

#[test]
fn extend_runs_a_spline_on_along_its_end_tangent() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    s.execute("line", &json!({ "points": [[12, -10], [12, 20]] })).unwrap();
    let before = spline(&s, &sp);
    s.execute("extend", &json!({ "handle": sp, "pick": [8.9, 0] })).unwrap();
    let after = spline(&s, &sp);
    let (a, b) = ends(&after);
    assert!(a.near(Vec2::ZERO, 1e-9), "{a:?}");
    assert!(b.near(Vec2::new(12.0, 3.0), 1e-9), "{b:?}");
    // The original curve is still there, unchanged.
    for p in samples(&before, 20) {
        assert!(dist_to(&after, p) < 1e-9, "{p:?}");
    }
    // The start end extends backwards along its tangent, (-1,-1) here.
    s.execute("line", &json!({ "points": [[-10, -3], [10, -3]] })).unwrap();
    s.execute("extend", &json!({ "handle": sp, "pick": [0.1, 0.1] })).unwrap();
    assert!(ends(&spline(&s, &sp)).0.near(Vec2::new(-3.0, -3.0), 1e-9));
    // Nothing ahead: an error, the spline unchanged.
    let now = spline(&s, &sp);
    assert!(s.execute("extend", &json!({ "handle": sp, "pick": [11.9, 2.9] })).is_err());
    assert_eq!(spline(&s, &sp), now);
}

#[test]
fn extend_refuses_closed_splines() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4], [0, 4]], "closed": true })).unwrap());
    s.execute("line", &json!({ "points": [[10, -10], [10, 10]] })).unwrap();
    assert!(s.execute("extend", &json!({ "handle": sp, "pick": [4, 2] })).is_err());
}

// ---------------- TRIM ----------------

#[test]
fn trimming_a_closed_spline_leaves_one_open_spline() {
    for (pick, right) in [([10.0, 5.0], false), ([0.0, 5.0], true)] {
        let mut s = Session::new();
        let sp = h(&s.execute("spline", &json!({ "fit": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true })).unwrap());
        s.execute("line", &json!({ "points": [[5, -5], [5, 15]] })).unwrap();
        let r = s.execute("trim", &json!({ "handle": sp, "pick": pick })).unwrap();
        let hs = r["handles"].as_array().unwrap();
        assert_eq!(hs.len(), 1, "{pick:?}: {r}");
        let piece = spline(&s, hs[0].as_str().unwrap());
        assert!(!piece.closed);
        let (a, b) = ends(&piece);
        assert!((a.x - 5.0).abs() < 1e-6 && (b.x - 5.0).abs() < 1e-6, "{a:?} {b:?}");
        // Only the half away from the pick is left.
        for p in samples(&piece, 100) {
            if right {
                assert!(p.x > 5.0 - 1e-6, "{pick:?}: {p:?}");
            } else {
                assert!(p.x < 5.0 + 1e-6, "{pick:?}: {p:?}");
            }
        }
    }
}

/// A tilted ellipse whose touch points below fall between TRIM's 720 samples.
const TILTED: Ellipse = Ellipse { center: Vec2 { x: 1.0, y: 2.0 }, major: Vec2 { x: 3.0, y: 2.0 }, ratio: 0.5, start: 0.0, end: 2.0 * PI };

fn add_tilted(s: &mut Session, start_deg: f64, end_deg: f64) -> String {
    let (c, m) = (TILTED.center, TILTED.major);
    h(&s.execute("ellipse", &json!({ "center": [c.x, c.y], "major": [m.x, m.y], "ratio": TILTED.ratio, "start": start_deg, "end": end_deg }))
        .unwrap())
}

/// The point at parameter `t` of the tilted ellipse, and its outward unit normal there.
fn tilted_touch(t: f64) -> (Vec2, Vec2) {
    let p = TILTED.at_param(t);
    let n = (TILTED.minor() * t.cos() - TILTED.major * t.sin()).perp().normalized();
    (p, if n.dot(p - TILTED.center) > 0.0 { n } else { -n })
}

/// A line tangent to the tilted ellipse at `t`, moved `gap` outwards.
fn tangent_line(s: &mut Session, t: f64, gap: f64) {
    let (p, n) = tilted_touch(t);
    let (a, b) = (p + n * gap - n.perp() * 3.0, p + n * gap + n.perp() * 3.0);
    s.execute("line", &json!({ "points": [[a.x, a.y], [b.x, b.y]] })).unwrap();
}

/// A circle of radius 1 touching the tilted ellipse from outside at `t`, moved `gap` outwards.
fn tangent_circle(s: &mut Session, t: f64, gap: f64) {
    let (p, n) = tilted_touch(t);
    let c = p + n * (1.0 + gap);
    s.execute("circle", &json!({ "center": [c.x, c.y], "radius": 1 })).unwrap();
}

#[test]
fn trim_cuts_an_ellipse_where_a_line_and_a_circle_only_touch_it() {
    let (t1, t2) = (0.3, 2.0);
    let mut s = Session::new();
    let e = add_tilted(&mut s, 0.0, 360.0);
    tangent_line(&mut s, t1, 0.0);
    tangent_circle(&mut s, t2, 0.0);
    let pick = TILTED.at_param(4.0);
    s.execute("trim", &json!({ "handle": e, "pick": [pick.x, pick.y] })).unwrap();
    let g = ellipse(&s, &e);
    let (a, b) = (g.at_param(g.start), g.at_param(g.end));
    let (p1, p2) = (TILTED.at_param(t1), TILTED.at_param(t2));
    assert!(a.near(p1, 1e-9) && b.near(p2, 1e-9), "{a:?} {b:?}");
    // The side between the touch points that held the pick is gone.
    assert!(cadcraft_engine::geom::angle_in_sweep((t1 + t2) / 2.0, g.start, g.end), "{g:?}");
    assert!(!cadcraft_engine::geom::angle_in_sweep(4.0, g.start, g.end), "{g:?}");
}

#[test]
fn trim_does_not_cut_an_ellipse_where_only_a_short_edges_line_touches_it() {
    // The tilted ellipse's top is (2.8, 4.5), so y = 4.5 touches it. A 5e-10 edge on that
    // line one unit to the right does not, so only the circle cuts the ellipse.
    let mut s = Session::new();
    let e = add_tilted(&mut s, 0.0, 360.0);
    s.execute("line", &json!({ "points": [[3.8, 4.5], [3.8 + 5e-10, 4.5]] })).unwrap();
    tangent_circle(&mut s, 2.0, 0.0);
    let pick = TILTED.at_param(4.0);
    assert!(s.execute("trim", &json!({ "handle": e, "pick": [pick.x, pick.y] })).is_err());
    assert!(ellipse(&s, &e).is_full());
}

#[test]
fn trim_cuts_an_ellipse_where_a_short_edge_touches_it() {
    // A 5e-10 edge across the tilted ellipse's top (2.8, 4.5) still touches it there.
    let mut s = Session::new();
    let e = add_tilted(&mut s, 0.0, 360.0);
    s.execute("line", &json!({ "points": [[2.8 - 2.5e-10, 4.5], [2.8 + 2.5e-10, 4.5]] })).unwrap();
    tangent_circle(&mut s, 2.0, 0.0);
    let pick = TILTED.at_param(4.0);
    s.execute("trim", &json!({ "handle": e, "pick": [pick.x, pick.y] })).unwrap();
    assert!(!ellipse(&s, &e).is_full());
}

#[test]
fn trim_does_not_cut_an_ellipse_at_a_near_miss() {
    let mut s = Session::new();
    let e = add_tilted(&mut s, 0.0, 360.0);
    tangent_line(&mut s, 0.3, 1e-7);
    tangent_circle(&mut s, 2.0, 1e-7);
    let pick = TILTED.at_param(4.0);
    assert!(s.execute("trim", &json!({ "handle": e, "pick": [pick.x, pick.y] })).is_err());
    assert!(ellipse(&s, &e).is_full());
}

#[test]
fn extend_runs_an_elliptical_arc_to_a_line_that_touches_the_ellipse() {
    let mut s = Session::new();
    let e = add_tilted(&mut s, 0.0, 60.0);
    tangent_line(&mut s, 2.0, 0.0);
    let pick = TILTED.at_param(1.0);
    s.execute("extend", &json!({ "handle": e, "pick": [pick.x, pick.y] })).unwrap();
    let g = ellipse(&s, &e);
    assert!(g.at_param(g.start).near(TILTED.at_param(0.0), 1e-12), "{g:?}");
    assert!(g.at_param(g.end).near(TILTED.at_param(2.0), 1e-9), "{g:?}");
}

/// The crest and the trough of [`s_curve`]: y = 9t(1 - t)(1 - 2t) is level at t = (3 ∓ √3) / 6,
/// which falls between TRIM's 512 chords.
fn s_curve_extremes() -> (Vec2, Vec2) {
    let at = |t: f64| Vec2::new(9.0 * t, 9.0 * t * (1.0 - t) * (1.0 - 2.0 * t));
    let r = 3.0_f64.sqrt();
    (at((3.0 - r) / 6.0), at((3.0 + r) / 6.0))
}

/// A level line `gap` above the crest of [`s_curve`] and a circle of radius 1 `gap` below its trough.
fn s_curve_edges(s: &mut Session, gap: f64) {
    let (crest, trough) = s_curve_extremes();
    s.execute("line", &json!({ "points": [[crest.x - 2.0, crest.y + gap], [crest.x + 2.0, crest.y + gap]] })).unwrap();
    s.execute("circle", &json!({ "center": [trough.x, trough.y - 1.0 - gap], "radius": 1 })).unwrap();
}

#[test]
fn trim_cuts_a_spline_where_a_line_and_a_circle_only_touch_it() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let before = spline(&s, &sp);
    s_curve_edges(&mut s, 0.0);
    let (crest, trough) = s_curve_extremes();
    // The middle of the S goes; the parts outside the two touch points stay.
    let r = s.execute("trim", &json!({ "handle": sp, "pick": [4.5, 0] })).unwrap();
    let hs = r["handles"].as_array().unwrap();
    assert_eq!(hs.len(), 2, "{r}");
    let mut pieces: Vec<Spline> = hs.iter().map(|v| spline(&s, v.as_str().unwrap())).collect();
    pieces.sort_by(|a, b| ends(a).0.x.total_cmp(&ends(b).0.x));
    let ((a0, a1), (b0, b1)) = (ends(&pieces[0]), ends(&pieces[1]));
    assert!(a0.near(Vec2::ZERO, 1e-9) && a1.near(crest, 1e-9), "{a0:?} {a1:?}");
    assert!(b0.near(trough, 1e-9) && b1.near(Vec2::new(9.0, 0.0), 1e-9), "{b0:?} {b1:?}");
    for p in pieces.iter().flat_map(|piece| samples(piece, 20)) {
        assert!(dist_to(&before, p) < 1e-9, "{p:?}");
    }
}

/// TRIM cuts a spline that crosses itself on the cutting line on both of its visits there: the loop
/// between them goes, and both tails stay.
#[test]
fn trim_cuts_a_spline_on_both_visits_to_a_point_where_it_crosses_itself() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "degree": 1, "control": [[0, 0], [2, 2], [0, 2], [2, 0]] })).unwrap());
    s.execute("line", &json!({ "points": [[-1, 1], [3, 1]] })).unwrap();
    let r = s.execute("trim", &json!({ "handle": sp, "pick": [1, 2] })).unwrap();
    let mut left: Vec<Vec2> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp),
            _ => None,
        })
        .flat_map(|sp| [ends(sp).0, ends(sp).1])
        .collect();
    left.sort_by(|a, b| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    let want = [(0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (1.0, 1.0)].map(|(x, y)| Vec2::new(x, y));
    assert!(left.len() == 4 && left.iter().zip(want).all(|(a, b)| a.near(b, 1e-6)), "{left:?} {r}");
}

/// Past any number of crossings before it, TRIM cuts at those on either side of the pick.
#[test]
fn trim_cuts_a_spline_at_the_crossings_next_to_the_pick_after_very_many_others() {
    let mut s = Session::new();
    let control: Vec<_> = (0..=700).map(|i| json!([i, if i % 2 == 0 { -1 } else { 1 }])).collect();
    let sp = h(&s.execute("spline", &json!({ "degree": 1, "control": control })).unwrap());
    s.execute("line", &json!({ "points": [[-1, 0], [701, 0]] })).unwrap();
    s.execute("trim", &json!({ "handle": sp, "pick": [601, 1] })).unwrap();
    let mut left: Vec<f64> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp),
            _ => None,
        })
        .flat_map(|sp| [ends(sp).0.x, ends(sp).1.x])
        .collect();
    left.sort_by(f64::total_cmp);
    let want = [0.0, 600.5, 601.5, 700.0];
    assert!(left.len() == 4 && left.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{left:?}");
}

/// Crossings far apart in the drawing are all cuts, however close they are in the spline's parameter.
#[test]
fn trim_cuts_a_spline_at_crossings_that_are_close_only_in_its_parameter() {
    let mut s = Session::new();
    let control = [(0.0, -8.0), (1.0, 14.0), (2.0, -14.0), (3.0, 8.0), (4.0, 8.0), (5.0, 8.0), (6.0, 8.0)];
    let mut curve = Spline::from_control(control.map(|(x, y)| Vec2::new(x, y)).to_vec(), 3);
    curve.knots = vec![0.0, 0.0, 0.0, 0.0, 1e-7, 1e-7, 1e-7, 1.0, 1.0, 1.0, 1.0];
    let sp = s.add_entity(EntityKind::Spline(curve)).unwrap().hex();
    s.execute("line", &json!({ "points": [[-1, 0], [7, 0]] })).unwrap();
    // It crosses at x = 0.6, 1.5 and 2.4.
    s.execute("trim", &json!({ "handle": sp, "pick": [1, 1.04] })).unwrap();
    let mut left: Vec<f64> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp),
            _ => None,
        })
        .flat_map(|sp| [ends(sp).0.x, ends(sp).1.x])
        .collect();
    left.sort_by(f64::total_cmp);
    let want = [0.0, 0.6, 1.5, 6.0];
    assert!(left.len() == 4 && left.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{left:?}");
}

/// The cutting edge ends just before the spline: however long the spline is, that is no cut.
#[test]
fn trim_does_not_cut_a_long_spline_just_past_the_end_of_an_edge() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "degree": 1, "control": [[0.01, -1e6], [0.01, 1e6]] })).unwrap());
    s.execute("line", &json!({ "points": [[-1, 0], [0, 0]] })).unwrap();
    let before = spline(&s, &sp);
    assert!(s.execute("trim", &json!({ "handle": sp, "pick": [0.01, 5] })).is_err());
    assert_eq!(spline(&s, &sp), before);
}

/// The ends of every spline in the drawing, turned back by `turn` about the origin, by x.
fn spline_ends_turned(s: &Session, turn: f64) -> Vec<Vec2> {
    let mut left: Vec<Vec2> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(ends(sp)),
            _ => None,
        })
        .flat_map(|(a, b)| [a.rotate(-turn), b.rotate(-turn)])
        .collect();
    left.sort_by(|a, b| a.x.total_cmp(&b.x));
    left
}

/// TRIMs the spline of `degree` through `control` at `pick`, with a line from x = -20 to 20 at the
/// height `y` as the edge, all turned by `turn`: the ends of what stays, turned back.
fn trim_at_level(degree: usize, control: &[(f64, f64)], y: f64, pick: (f64, f64), turn: f64) -> Result<Vec<Vec2>, String> {
    let at = |(x, y): (f64, f64)| Vec2::new(x, y).rotate(turn);
    let xy = |p: (f64, f64)| json!([at(p).x, at(p).y]);
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "degree": degree, "control": control.iter().map(|p| xy(*p)).collect::<Vec<_>>() })).unwrap());
    s.execute("line", &json!({ "points": [xy((-20.0, y)), xy((20.0, y))] })).unwrap();
    s.execute("trim", &json!({ "handle": sp, "pick": xy(pick) })).map_err(|e| e.to_string())?;
    Ok(spline_ends_turned(&s, turn))
}

fn assert_ends(left: &[Vec2], want: &[(f64, f64)]) {
    let near = left.iter().zip(want).all(|(a, b)| a.near(Vec2::new(b.0, b.1), 1e-6));
    assert!(left.len() == want.len() && near, "{left:?}, not {want:?}");
}

/// The touch is where TRIM samples the spline: halfway along it, or at a corner between two of its
/// straight pieces.
#[test]
fn trim_cuts_a_spline_that_touches_an_edge_at_one_of_the_samples() {
    for turn in [0.0, 0.3] {
        let arch = trim_at_level(2, &[(0.0, 0.0), (5.0, 10.0), (10.0, 0.0)], 5.0, (1.0, 1.8), turn);
        assert_ends(&arch.unwrap(), &[(5.0, 5.0), (10.0, 0.0)]);
        let corner = trim_at_level(1, &[(0.0, 0.0), (5.0, 5.0), (10.0, 0.0), (12.0, -4.0)], 5.0, (1.0, 1.0), turn);
        assert_ends(&corner.unwrap(), &[(5.0, 5.0), (12.0, -4.0)]);
    }
}

/// A spline that runs along the edge for a while is cut where it comes to the edge and where it
/// leaves it, on whichever side, and nowhere in between.
#[test]
fn trim_cuts_a_spline_at_the_ends_of_a_stretch_along_an_edge() {
    for turn in [0.0, 0.3] {
        for end in [(9.0, 0.0), (9.0, 4.0)] {
            let control = [(0.0, 0.0), (2.0, 2.0), (6.0, 2.0), end];
            let along = |pick| trim_at_level(1, &control, 2.0, pick, turn).unwrap();
            assert_ends(&along((1.0, 1.0)), &[(2.0, 2.0), end]);
            assert_ends(&along((4.0, 2.0)), &[(0.0, 0.0), (2.0, 2.0), (6.0, 2.0), end]);
        }
        assert!(trim_at_level(1, &[(0.0, 2.0), (3.0, 2.0), (9.0, 2.0)], 2.0, (4.0, 2.0), turn).is_err());
    }
}

/// Both ends of a short knot span can be on the edge while the spline leaves it in between and
/// crosses it there: that is no stretch along the edge, and the crossing is a cut.
#[test]
fn trim_cuts_a_spline_between_two_samples_on_an_edge() {
    let mut s = Session::new();
    let control = json!([[0, 0], [1, 1], [2, -1], [3, 0], [4, 1], [5, 1], [6, 1]]);
    let sp = h(&s.execute("spline", &json!({ "degree": 3, "control": control })).unwrap());
    let k = 1e-4;
    let short = |e: &mut cadcraft_doc::Entity| {
        let EntityKind::Spline(sp) = &mut e.kind else { unreachable!() };
        sp.knots = vec![0.0, 0.0, 0.0, 0.0, k, k, k, 1.0, 1.0, 1.0, 1.0];
    };
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&sp).unwrap(), short).unwrap();
    s.execute("line", &json!({ "points": [[-1, 0], [7, 0]] })).unwrap();
    s.execute("trim", &json!({ "handle": sp, "pick": [2.25, -0.28125] })).unwrap();
    assert_ends(&spline_ends_turned(&s, 0.0), &[(0.0, 0.0), (1.5, 0.0), (3.0, 0.0), (6.0, 1.0)]);
}

/// Straight pieces that each pass right through a small circle are cut at it, also the pieces after
/// more crossings than one search returns.
#[test]
fn trim_cuts_a_late_pass_of_a_zigzag_spline_through_a_small_circle() {
    let mut s = Session::new();
    let control: Vec<_> = (0..400).map(|i| json!([if i % 2 == 0 { -10 } else { 10 }, 1e-4 * f64::from(i)])).collect();
    let sp = h(&s.execute("spline", &json!({ "degree": 1, "control": control })).unwrap());
    s.execute("circle", &json!({ "center": [0, 0.03], "radius": 0.5 })).unwrap();
    s.execute("trim", &json!({ "handle": sp, "pick": [0, 1e-4 * 350.5] })).unwrap();
    let left = spline_ends_turned(&s, 0.0);
    let at_circle = left.iter().filter(|p| (p.dist(Vec2::new(0.0, 0.03)) - 0.5).abs() < 1e-6 && (p.y - 1e-4 * 350.5).abs() < 1e-4);
    assert!(left.len() == 4 && at_circle.count() == 2, "{left:?}");
}

/// A straight piece that leaves a corner on a circle, or comes to one, passes through the circle
/// between two samples: it is cut where it crosses, also after more crossings than one search returns.
#[test]
fn trim_cuts_a_spline_beside_a_corner_on_a_circle_after_very_many_crossings() {
    let pieces = |last: &[(f64, f64)]| {
        let mut s = Session::new();
        let zigzag = (0..200).map(|i| (if i % 2 == 0 { -10.0 } else { 10.0 }, 1e-4 * f64::from(i)));
        let control: Vec<_> = zigzag.chain(last.iter().copied()).map(|(x, y)| json!([x, y])).collect();
        let sp = h(&s.execute("spline", &json!({ "degree": 1, "control": control })).unwrap());
        s.execute("circle", &json!({ "center": [0, 0.03], "radius": 0.5 })).unwrap();
        s.execute("trim", &json!({ "handle": sp, "pick": [0, 0.03] })).unwrap();
        spline_ends_turned(&s, 0.0)
    };
    // It leaves the corner through the circle.
    let leaving = [(10.0, -5.0), (-10.0, -5.0), (-10.0, 0.03), (-0.5, 0.03), (1000.0, 0.03)];
    // It comes through the circle to the corner.
    let arriving = [(10.0, -5.0), (1000.0, -5.0), (1000.0, 0.03), (-0.5, 0.03), (-10.0, 0.03)];
    for last in [leaving, arriving] {
        let left = pieces(&last);
        let cut = |x: f64| left.iter().any(|p| p.near(Vec2::new(x, 0.03), 1e-6));
        assert!(left.len() == 4 && cut(-0.5) && cut(0.5), "{left:?}");
    }
}

/// Weights past the last control point are never read: they don't stop TRIM from finding the cut.
#[test]
fn trim_cuts_a_spline_with_a_surplus_weight_that_is_not_a_number() {
    let mut s = Session::new();
    let mut curve = Spline::from_control([(0.0, 0.0), (3.0, 3.0), (6.0, -3.0), (9.0, 0.0)].map(|(x, y)| Vec2::new(x, y)).to_vec(), 3);
    curve.weights = vec![1.0, 1.0, 1.0, 1.0, f64::NAN];
    let sp = s.add_entity(EntityKind::Spline(curve)).unwrap().hex();
    s.execute("line", &json!({ "points": [[4.5, -5], [4.5, 5]] })).unwrap();
    s.execute("trim", &json!({ "handle": sp, "pick": [8, -0.5] })).unwrap();
    assert_ends(&spline_ends_turned(&s, 0.0), &[(0.0, 0.0), (4.5, 0.0)]);
}

/// Quick mode erases what no edge cuts: not a spline that rests on one.
#[test]
fn quick_trim_keeps_the_rest_of_a_spline_that_rests_on_an_edge() {
    for control in [json!([[0, 0], [5, 5], [10, 0]]), json!([[0, 0], [5, 5], [7, 5], [10, 0]])] {
        let mut s = Session::new();
        s.execute("spline", &json!({ "degree": 1, "control": control })).unwrap();
        s.execute("line", &json!({ "points": [[-20, 5], [20, 5]] })).unwrap();
        s.script("TRIM 1,1\n\n").unwrap();
        assert_ends(&spline_ends_turned(&s, 0.0), &[(5.0, 5.0), (10.0, 0.0)]);
    }
}

/// The points of a spline of straight pieces through `control`, closed: it starts and ends at the first.
fn closed_polygon(control: &[(f64, f64)], turn: f64) -> Spline {
    let points = control.iter().chain(control.first()).map(|(x, y)| Vec2::new(*x, *y).rotate(turn)).collect();
    Spline { closed: true, ..Spline::from_control(points, 1) }
}

/// A closed spline is also cut where it starts and ends, whichever side of that place is picked, in
/// Quick mode too, where an object no edge cuts is erased (#5384).
#[test]
fn trim_cuts_a_closed_spline_where_it_closes() {
    for quick in [false, true] {
        for gone in [0.25, 0.75] {
            let mut s = Session::new();
            let sp = h(&s.execute("spline", &json!({ "fit": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true })).unwrap());
            let before = spline(&s, &sp);
            let (lo, hi) = before.domain();
            let on = |f: f64| before.eval(lo + (hi - lo) * f);
            // Through the start of the spline and the corner across from it.
            s.execute("line", &json!({ "points": [[-20, -20], [30, 30]] })).unwrap();
            let pick = on(gone);
            if quick {
                s.script(&format!("TRIM {},{}\n\n", pick.x, pick.y)).unwrap();
            } else {
                s.execute("trim", &json!({ "handle": sp, "pick": [pick.x, pick.y] })).unwrap();
            }
            assert_ends(&spline_ends_turned(&s, 0.0), &[(0.0, 0.0), (10.0, 10.0)]);
            let left = spline(&s, &sp);
            assert!(!left.closed && dist_to(&left, on(gone)) > 1.0 && dist_to(&left, on(1.0 - gone)) < 1e-6, "{gone}");
        }
    }
}

/// Where a closed spline starts at one end of a stretch along an edge, it is cut there; where it
/// starts within the stretch, it isn't.
#[test]
fn trim_cuts_a_closed_spline_at_the_ends_of_a_stretch_it_starts_on() {
    let corner = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let middle = [(5.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)];
    for turn in [0.0, 0.3] {
        for (control, seam) in [(&corner[..], false), (&middle[..], true)] {
            for (pick, stays) in [((3.0, 0.0), (5.0, 10.0)), ((5.0, 10.0), (3.0, 0.0))] {
                let xy = |x: f64, y: f64| {
                    let p = Vec2::new(x, y).rotate(turn);
                    json!([p.x, p.y])
                };
                let mut s = Session::new();
                let sp = s.add_entity(EntityKind::Spline(closed_polygon(control, turn))).unwrap().hex();
                s.execute("line", &json!({ "points": [xy(-20.0, 0.0), xy(20.0, 0.0)] })).unwrap();
                s.execute("trim", &json!({ "handle": sp, "pick": xy(pick.0, pick.1) })).unwrap();
                assert_ends(&spline_ends_turned(&s, turn), &[(0.0, 0.0), (10.0, 0.0)]);
                let left = spline(&s, &sp);
                let off = |(x, y): (f64, f64)| dist_to(&left, Vec2::new(x, y).rotate(turn));
                assert!(off(stays) < 1e-6 && off(pick) > 1.0, "{pick:?}, starts within the stretch: {seam}");
            }
        }
    }
}

/// A spline that lies on an edge from end to end meets it all along: TRIM says so and leaves it, in
/// Quick mode too (#5385).
#[test]
fn trim_leaves_a_spline_that_lies_on_an_edge() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let at = |points: &[(f64, f64)]| points.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>();
    let quarter = Spline { weights: vec![1.0, w, 1.0], ..Spline::from_control(at(&[(5.0, 0.0), (5.0, 5.0), (0.0, 5.0)]), 2) };
    let round = at(&[(5.0, 0.0), (5.0, 5.0), (0.0, 5.0), (-5.0, 5.0), (-5.0, 0.0), (-5.0, -5.0), (0.0, -5.0), (5.0, -5.0), (5.0, 0.0)]);
    let whole = Spline {
        weights: vec![1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        closed: true,
        ..Spline::from_control(round, 2)
    };
    let straight = Spline::from_control(at(&[(-4.0, 9.0), (0.0, 9.0), (4.0, 9.0)]), 2);
    for (curve, pick) in [(quarter, (5.0 * w, 5.0 * w)), (whole, (5.0 * w, 5.0 * w)), (straight, (1.0, 9.0))] {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
        s.execute("line", &json!({ "points": [[-20, 9], [20, 9]] })).unwrap();
        // Drawn last, so the pick takes the spline and not the edge under it.
        let sp = s.add_entity(EntityKind::Spline(curve.clone())).unwrap().hex();
        let e = s.execute("trim", &json!({ "handle": sp, "pick": [pick.0, pick.1] })).unwrap_err().to_string();
        assert!(e.contains("lies along a cutting edge"), "{e}");
        s.script(&format!("TRIM {},{}\n\n", pick.0, pick.1)).unwrap();
        assert_eq!(spline(&s, &sp), curve);
    }
}

/// The ends, turned back by `turn`, of what TRIM leaves of `curve` when it is picked at `pick` with
/// `edges` in the drawing: in Quick mode, or with the handle. The piece at the pick must be gone: the
/// other piece of a closed spline has the same ends.
fn trim_along(curve: &Spline, edges: &[EntityKind], pick: Vec2, turn: f64, quick: bool) -> Vec<Vec2> {
    let mut s = Session::new();
    for e in edges {
        s.add_entity(e.clone()).unwrap();
    }
    // Drawn last, so the pick takes the spline and not the edge under it.
    let sp = s.add_entity(EntityKind::Spline(curve.clone())).unwrap().hex();
    if quick {
        s.script(&format!("TRIM {},{}\n\n", pick.x, pick.y)).unwrap();
    } else {
        s.execute("trim", &json!({ "handle": sp, "pick": [pick.x, pick.y] })).unwrap();
    }
    for e in s.doc().unwrap().model.iter() {
        if let EntityKind::Spline(left) = &e.kind {
            let (_, near) = left.closest_param(pick).unwrap();
            assert!(near.dist(pick) > 0.5, "the piece at {pick:?} is still there");
        }
    }
    spline_ends_turned(&s, turn)
}

/// An open polyline through `points`, turned by `turn`.
fn edge(points: &[(f64, f64)], turn: f64) -> EntityKind {
    let vertices = points.iter().map(|(x, y)| cadcraft_engine::geom::PolyVertex::new(Vec2::new(*x, *y).rotate(turn))).collect();
    EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false })
}

/// A spline that runs along an edge and on past its ends is cut at those ends, but not where one
/// segment of the edge runs on into the next (#5386).
#[test]
fn trim_cuts_a_spline_at_the_ends_of_an_edge_it_runs_along() {
    let (start, end) = ((0.0, 0.0), (12.0, 0.0));
    let at = |p: (f64, f64), turn: f64| Vec2::new(p.0, p.1).rotate(turn);
    for (turn, quick) in [(0.0, false), (0.0, true), (0.3, false)] {
        let curve = Spline::from_control([start, (2.0, 2.0), (10.0, 2.0), end].map(|p| at(p, turn)).to_vec(), 1);
        let trim = |points: &[(f64, f64)], pick| trim_along(&curve, &[edge(points, turn)], at(pick, turn), turn, quick);
        // The edge lies within the stretch, in one piece, backwards or in three pieces.
        for points in [&[(4.0, 2.0), (7.0, 2.0)][..], &[(7.0, 2.0), (4.0, 2.0)], &[(4.0, 2.0), (5.0, 2.0), (6.5, 2.0), (7.0, 2.0)]] {
            assert_ends(&trim(points, (5.7, 2.0)), &[start, (4.0, 2.0), (7.0, 2.0), end]);
            assert_ends(&trim(points, (3.0, 2.0)), &[(4.0, 2.0), end]);
            assert_ends(&trim(points, (11.0, 1.0)), &[start, (7.0, 2.0)]);
        }
        // The edge runs past one end of the stretch.
        assert_ends(&trim(&[(-5.0, 2.0), (7.0, 2.0)], (5.0, 2.0)), &[start, (2.0, 2.0), (7.0, 2.0), end]);
        assert_ends(&trim(&[(-5.0, 2.0), (7.0, 2.0)], (8.0, 2.0)), &[start, (7.0, 2.0)]);
    }
}

/// An edge only runs on into another that starts at its end: not into one past a gap, however fast
/// the spline crosses it, nor into a line without length.
#[test]
fn trim_cuts_a_spline_at_the_end_of_an_edge_that_does_not_run_on_into_the_next() {
    let straight = Spline::from_control([0.0, 10.0, 20.0].map(|x| Vec2::new(x, 0.0)).to_vec(), 1);
    let fast = Spline { knots: vec![0.0, 0.0, 1e-8, 1.0, 1.0], ..straight.clone() };
    let line = |a: f64, b: f64| edge(&[(a, 0.0), (b, 0.0)], 0.0);
    let point = |x: f64| EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 0.0, 0.0) });
    for quick in [false, true] {
        for (curve, other) in [(&straight, line(10.0, 18.0)), (&fast, line(10.0, 18.0)), (&straight, point(6.0)), (&straight, point(4.0))] {
            let left = trim_along(curve, &[line(2.0, 4.0), other], Vec2::new(3.0, 0.0), 0.0, quick);
            assert_ends(&left, &[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (20.0, 0.0)]);
        }
        // Nor into one that crosses the spline right after that end: the cut stays at the end itself.
        let across = edge(&[(4.000002, -1.0), (4.000002, 1.0)], 0.0);
        let left = trim_along(&straight, &[line(2.0, 4.0), across], Vec2::new(3.0, 0.0), 0.0, quick);
        assert!(left.len() == 4 && (left[2].x - 4.0).abs() < 1e-9, "{left:?}");
        // Two edges end to end are one.
        let left = trim_along(&straight, &[line(2.0, 4.0), line(4.0, 6.0)], Vec2::new(3.0, 0.0), 0.0, quick);
        assert_ends(&left, &[(0.0, 0.0), (2.0, 0.0), (6.0, 0.0), (20.0, 0.0)]);
    }
}

/// A closed spline of degree 2 along the circle of radius 5 around the origin, from angle 0.
fn round_spline() -> Spline {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let round = [(5.0, 0.0), (5.0, 5.0), (0.0, 5.0), (-5.0, 5.0), (-5.0, 0.0), (-5.0, -5.0), (0.0, -5.0), (5.0, -5.0), (5.0, 0.0)];
    Spline {
        weights: vec![1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        closed: true,
        ..Spline::from_control(round.map(|(x, y)| Vec2::new(x, y)).to_vec(), 2)
    }
}

/// A line that touches a closed spline a hair beside the place where it closes meets it once: there
/// are not two cuts there with a piece too short to see between them.
#[test]
fn trim_takes_a_touch_beside_the_start_of_a_closed_spline_for_one() {
    let mut s = Session::new();
    s.add_entity(edge(&[(5.000001000001, -10.0), (4.999999000001, 10.0)], 0.0)).unwrap();
    let sp = s.add_entity(EntityKind::Spline(round_spline())).unwrap().hex();
    let e = s.execute("trim", &json!({ "handle": sp, "pick": [-5, 0] })).unwrap_err().to_string();
    assert!(e.contains("two or more points"), "{e}");
    assert_eq!(spline(&s, &sp), round_spline());
}

/// Quick mode erases a closed curve that no edge cuts. One that an edge cuts at one point only can't be
/// trimmed, and stays as it is.
#[test]
fn quick_trim_erases_a_closed_curve_only_when_no_edge_cuts_it() {
    for (command, params) in [
        ("circle", json!({ "center": [0, 0], "radius": 5 })),
        ("ellipse", json!({ "center": [0, 0], "major": [5, 0], "ratio": 0.5 })),
        ("spline", json!({ "fit": [[-5, 0], [0, 4], [5, 0], [0, -4]], "closed": true })),
    ] {
        // From inside the curve out through its right side, and a line that stays inside.
        for (to, stays) in [(20, true), (1, false)] {
            let mut s = Session::new();
            let curve = h(&s.execute(command, &params).unwrap());
            s.execute("line", &json!({ "points": [[0, 0.5], [to, 0.5]] })).unwrap();
            let before = s.doc().unwrap().entity(Handle::parse_hex(&curve).unwrap()).unwrap().kind.clone();
            s.script("TRIM -5,0\n\n").unwrap();
            let after = s.doc().unwrap().entity(Handle::parse_hex(&curve).unwrap()).map(|e| e.kind.clone());
            assert_eq!(after, stays.then_some(before), "{command} to {to}");
        }
    }
}

/// A closed spline that runs along one edge and is cut at one point by another meets both of them:
/// Quick mode leaves it.
#[test]
fn quick_trim_keeps_a_closed_spline_along_one_edge_and_cut_once_by_another() {
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    s.execute("line", &json!({ "points": [[0, 1], [20, 1]] })).unwrap();
    let sp = s.add_entity(EntityKind::Spline(round_spline())).unwrap().hex();
    s.script("TRIM -5,0\n\n").unwrap();
    assert_eq!(spline(&s, &sp), round_spline());
}

/// The end of a closed spline can pass its start by a hair. An edge through that place cuts it once:
/// TRIM does not leave only the bit between the two.
#[test]
fn trim_keeps_a_closed_spline_that_ends_a_hair_past_its_start() {
    // The edge goes through the start, between the two and through the end.
    for (size, off) in [(1.0, 0.0), (0.5, 0.0), (0.01, 0.0), (1.0, 5e-7), (0.01, 5e-7), (1.0, 1e-6)] {
        let points = [(5.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0), (5.0, 0.0)];
        let mut points = points.map(|(x, y)| Vec2::new(x, y) * size).to_vec();
        points[5].x += 1e-6;
        let curve = Spline { closed: true, ..Spline::from_control(points, 1) };
        let pick = [10.0 * size, 5.0 * size];
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[5.0 * size + off, -size], [5.0 * size + off, size]] })).unwrap();
        let sp = s.add_entity(EntityKind::Spline(curve.clone())).unwrap().hex();
        let e = s.execute("trim", &json!({ "handle": sp, "pick": pick })).unwrap_err().to_string();
        assert!(e.contains("two or more points"), "{size} {off}: {e}");
        assert_eq!(spline(&s, &sp), curve);
        // A second edge across it gives the other cut.
        s.execute("line", &json!({ "points": [[5.0 * size, 9.0 * size], [5.0 * size, 11.0 * size]] })).unwrap();
        s.execute("trim", &json!({ "handle": sp, "pick": pick })).unwrap();
        let left = spline(&s, &sp);
        let near = |x: f64, y: f64| dist_to(&left, Vec2::new(x, y) * size) / size;
        assert!(!left.closed && near(0.0, 5.0) < 1e-3 && near(10.0, 5.0) > 4.0, "{size} {off}: {left:?}");
    }
}

/// A cut close beside the place where a closed spline closes is taken where it is, also when another
/// edge cuts it at that place.
#[test]
fn trim_cuts_a_closed_spline_exactly_beside_its_start() {
    let curve = closed_polygon(&[(0.0, 0.0), (1e4, 0.0), (1e4, 1e4), (0.0, 1e4)], 0.0);
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[-1, 1], [1, -1]] })).unwrap();
    for x in [5e-4, 5e3] {
        s.execute("line", &json!({ "points": [[x, -1], [x, 1]] })).unwrap();
    }
    let sp = s.add_entity(EntityKind::Spline(curve)).unwrap().hex();
    s.execute("trim", &json!({ "handle": sp, "pick": [1e3, 0] })).unwrap();
    let left = spline(&s, &sp);
    let (lo, hi) = left.domain();
    let ends = [left.eval(lo), left.eval(hi)];
    assert!(ends.iter().any(|p| p.dist(Vec2::new(5e-4, 0.0)) < 1e-8), "{ends:?}");
}

/// An edge that crosses an ellipse within rounding of the end of its major axis cuts it once.
#[test]
fn trim_takes_a_cut_at_the_end_of_the_major_axis_for_one() {
    for y in [0.0, 1e-11, -1e-11] {
        let mut s = Session::new();
        let el = h(&s.execute("ellipse", &json!({ "center": [0, 0], "major": [5, 0], "ratio": 0.5 })).unwrap());
        s.execute("line", &json!({ "points": [[0, y], [20, y]] })).unwrap();
        let e = s.execute("trim", &json!({ "handle": el, "pick": [-5, 0] })).unwrap_err().to_string();
        assert!(e.contains("two or more points"), "{y}: {e}");
    }
}

/// The ends of the only spline left by TRIM of `curve` at `pick` are `a` and `b`, in some order.
fn assert_cut_between(curve: &Spline, edges: &[EntityKind], pick: Vec2, (a, b): (Vec2, Vec2), case: &str) {
    let mut s = Session::new();
    for e in edges {
        s.add_entity(e.clone()).unwrap();
    }
    let sp = s.add_entity(EntityKind::Spline(curve.clone())).unwrap().hex();
    s.execute("trim", &json!({ "handle": sp, "pick": [pick.x, pick.y] })).unwrap_or_else(|e| panic!("{case}: {e}"));
    let ends = spline_ends_turned(&s, 0.0);
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let same = matches!(ends.as_slice(), [p, q] if (near(*p, a) && near(*q, b)) || (near(*p, b) && near(*q, a)));
    assert!(same, "{case}: {ends:?} for {a:?} and {b:?}");
}

/// A closed spline with periodic knots can end a last digit away from its start. An edge along it
/// from that place still cuts it at both of its ends.
#[test]
fn trim_cuts_a_periodic_spline_at_an_edge_that_starts_where_it_closes() {
    let way = Vec2::X.rotate(0.31);
    let side = |n: i32, f: &dyn Fn(f64) -> (f64, f64)| (0..n).map(|i| f(f64::from(i) * 10.0)).collect::<Vec<_>>();
    let around = [side(4, &|t| (40.0 + t, 0.0)), side(4, &|t| (80.0, t)), side(8, &|t| (80.0 - t, 40.0)), side(4, &|t| (0.0, 40.0 - t))];
    let mut control: Vec<Vec2> = around.concat().into_iter().chain(side(4, &|t| (t, 0.0))).map(|(x, y)| Vec2::new(x, y)).collect();
    control = control.into_iter().map(|p| Vec2::new(1234.5, 678.9) + p.rotate(0.31)).collect();
    let spans = control.len();
    control.extend_from_within(..3);
    let knots = (0..control.len() + 4).map(|i| (i as f64 - 3.0) / spans as f64).collect();
    let curve = Spline { knots, closed: true, ..Spline::from_control(control, 3) };
    // Also with the start at the origin, where the coordinates say nothing of the rounding.
    let start = curve.eval(curve.domain().0);
    let moved = Spline { control: curve.control.iter().map(|p| *p - start).collect(), ..curve.clone() };
    for curve in [curve, moved] {
        let start = curve.eval(curve.domain().0);
        for along in [20.0, -20.0] {
            let end = start + way * along;
            for points in [[start, end], [end, start]] {
                let line = edge(&points.map(|p| (p.x, p.y)), 0.0);
                assert_cut_between(&curve, &[line], start + way * (along / 2.0), (start, end), &format!("{along}, {points:?}"));
            }
        }
    }
}

/// A cut far along the curve from where it closes stays a cut of its own, however short the knot
/// span between them: at the end of a side on the edge, and where an S crosses the edge again.
#[test]
fn trim_keeps_a_cut_away_from_the_start_on_a_very_short_knot_span() {
    let at = |points: &[(f64, f64)]| points.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>();
    let line = [edge(&[(-5.0, 0.0), (15.0, 0.0)], 0.0)];
    let square = at(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)]);
    let side = Spline { knots: vec![0.0, 0.0, 0.001, 0.4, 0.7, 1.0, 1.0], closed: true, ..Spline::from_control(square, 1) };
    assert_cut_between(&side, &line, Vec2::new(5.0, 0.0), (Vec2::ZERO, Vec2::new(10.0, 0.0)), "side");
    let mut control = at(&[(0.0, 0.0), (10.0 / 3.0, 6.0), (20.0 / 3.0, -6.0), (10.0, 0.0)]);
    for (from, to) in [((10.0, 0.0), (10.0, 10.0)), ((10.0, 10.0), (0.0, 10.0)), ((0.0, 10.0), (0.0, 0.0))] {
        let (from, to) = (Vec2::new(from.0, from.1), Vec2::new(to.0, to.1));
        control.extend([from + (to - from) * (1.0 / 3.0), from + (to - from) * (2.0 / 3.0), to]);
    }
    let knots = [(0.0, 4), (0.001, 3), (0.4, 3), (0.7, 3), (1.0, 4)].iter().flat_map(|(k, n)| vec![*k; *n]).collect();
    let bend = Spline { knots, closed: true, ..Spline::from_control(control, 3) };
    assert_cut_between(&bend, &line, Vec2::new(7.5, -1.6875), (Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0)), "S");
}

/// Two arcs end to end are one edge at large coordinates too, where a small arc's ends are rounded.
#[test]
fn trim_takes_two_small_arcs_end_to_end_for_one_edge_far_from_the_origin() {
    let center = Vec2::new(350_012.345, 6_700_045.678);
    let r = 0.05;
    let on = |rad: f64| center + Vec2::X.rotate(rad) * r;
    let curve = Spline { control: round_spline().control.iter().map(|p| center + *p * (r / 5.0)).collect(), ..round_spline() };
    let arc = |start: f64, end: f64| EntityKind::Arc(cadcraft_doc::Arc { center: center.to3(0.0), radius: r, start, end });
    for i in 0..8 {
        let (from, mid, to) = (0.4, 0.9 + 0.23 * f64::from(i), 4.5);
        assert_cut_between(&curve, &[arc(from, mid), arc(mid, to)], on(3.0), (on(from), on(to)), &format!("meeting at {mid}"));
    }
}

/// The same along a circle, also over the place where a closed spline starts, and where that place
/// is an end of the edge.
#[test]
fn trim_cuts_a_spline_at_the_ends_of_an_arc_it_runs_along() {
    let on = |deg: f64| Vec2::new(5.0, 0.0).rotate(deg.to_radians());
    let whole = round_spline();
    for (from, to, pick, away) in [(30.0, 80.0, 50.0, 200.0), (-40.0, 30.0, 10.0, 200.0), (0.0, 60.0, 20.0, 200.0), (300.0, 0.0, 330.0, 100.0)] {
        for quick in [false, true] {
            let mut s = Session::new();
            s.execute("arc", &json!({ "center": [0, 0], "radius": 5, "start": from, "end": to })).unwrap();
            let arc = s.doc().unwrap().model.iter().next().unwrap().kind.clone();
            let mut want = [on(from), on(to)];
            want.sort_by(|a, b| a.x.total_cmp(&b.x));
            for at in [pick, away] {
                let left = trim_along(&whole, std::slice::from_ref(&arc), on(at), 0.0, quick);
                assert_ends(&left, &want.map(|p| (p.x, p.y)));
            }
        }
    }
}

/// Two arcs end to end are one edge, also where one of them is more than half the circle.
#[test]
fn trim_cuts_a_spline_at_the_far_ends_of_two_arcs_that_run_on_into_each_other() {
    let on = |deg: f64| Vec2::new(5.0, 0.0).rotate(deg.to_radians());
    for (from, mid, to, picks) in [(0.0, 30.0, 300.0, [15.0, 170.0, 330.0]), (20.0, 250.0, 310.0, [130.0, 280.0, 350.0])] {
        let mut s = Session::new();
        for (a, b) in [(from, mid), (mid, to)] {
            s.execute("arc", &json!({ "center": [0, 0], "radius": 5, "start": a, "end": b })).unwrap();
        }
        let arcs: Vec<EntityKind> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
        let mut want = [on(from), on(to)];
        want.sort_by(|a, b| a.x.total_cmp(&b.x));
        for pick in picks {
            assert_ends(&trim_along(&round_spline(), &arcs, on(pick), 0.0, false), &want.map(|p| (p.x, p.y)));
        }
    }
}

/// An arc that is a circle but for a very small opening is cut at both sides of the opening: it
/// does not run on into itself. A closed spline keeps the piece in the opening, also in Quick mode,
/// where the opening is even shorter in its parameter, and where the spline closes in it.
#[test]
fn trim_cuts_a_spline_at_the_ends_of_an_arc_that_almost_closes() {
    let on = |rad: f64| Vec2::new(5.0, 0.0).rotate(rad);
    for scale in [1.0, 0.125] {
        let faster = |knots: Vec<f64>| knots.into_iter().map(|k| k * scale).collect::<Vec<f64>>();
        let whole = Spline { knots: faster(round_spline().knots), ..round_spline() };
        let half = Spline {
            control: whole.control[..5].to_vec(),
            weights: whole.weights[..5].to_vec(),
            knots: faster(vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]),
            closed: false,
            ..whole.clone()
        };
        // The middle of the opening: between two samples, at a knot, and where the closed spline starts.
        for middle in [1.8, std::f64::consts::FRAC_PI_2, 0.0] {
            let arc =
                cadcraft_doc::Arc { center: Vec2::ZERO.to3(0.0), radius: 5.0, start: middle + 5e-9, end: middle - 5e-9 + std::f64::consts::TAU };
            let arc = [EntityKind::Arc(arc)];
            let at = (on(middle).x, on(middle).y);
            for quick in [false, true] {
                assert_ends(&trim_along(&whole, &arc, on(4.0), 0.0, quick), &[at, at]);
                if middle > 0.0 {
                    assert_ends(&trim_along(&half, &arc, on(0.5), 0.0, quick), &[(-5.0, 0.0), at]);
                    assert_ends(&trim_along(&half, &arc, on(2.8), 0.0, quick), &[at, (5.0, 0.0)]);
                }
            }
        }
    }
}

/// A closed spline that starts at an end of the edge, on a stretch that runs on past it.
#[test]
fn trim_cuts_a_closed_spline_that_starts_at_the_end_of_an_edge() {
    let square = [(5.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)];
    for turn in [0.0, 0.3] {
        let curve = closed_polygon(&square, turn);
        for far in [8.0, 2.0] {
            for pick in [((5.0 + far) / 2.0, 0.0), (5.0, 10.0)] {
                let left = trim_along(&curve, &[edge(&[(5.0, 0.0), (far, 0.0)], turn)], Vec2::new(pick.0, pick.1).rotate(turn), turn, false);
                let (a, b) = if far > 5.0 { (5.0, far) } else { (far, 5.0) };
                assert_ends(&left, &[(a, 0.0), (b, 0.0)]);
            }
        }
    }
}

/// A cut right after the start of a closed spline in parameter, but not in distance, is not moved
/// to where it closes.
#[test]
fn trim_cuts_a_closed_spline_on_a_very_short_knot_span_next_to_where_it_closes() {
    let square = closed_polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], 0.0);
    let curve = Spline { knots: vec![0.0, 0.0, 5e-10, 0.4, 0.7, 1.0, 1.0], ..square };
    let across = edge(&[(3.0, -5.0), (7.0, 15.0)], 0.0);
    let trim = |edges: &[EntityKind], pick: (f64, f64)| trim_along(&curve, edges, Vec2::new(pick.0, pick.1), 0.0, false);
    assert_ends(&trim(std::slice::from_ref(&across), (8.0, 0.0)), &[(4.0, 0.0), (6.0, 10.0)]);
    assert_ends(&trim(std::slice::from_ref(&across), (0.0, 5.0)), &[(4.0, 0.0), (6.0, 10.0)]);
    // With an edge through the place where it closes too.
    let corner = edge(&[(-5.0, 5.0), (5.0, -5.0)], 0.0);
    assert_ends(&trim(&[across, corner], (8.0, 0.0)), &[(4.0, 0.0), (6.0, 10.0)]);
}

/// A straight spline in line with an edge, up to its end, does not lie along it.
#[test]
fn trim_finds_no_cut_where_a_straight_spline_meets_the_end_of_an_edge_in_line() {
    let mut s = Session::new();
    s.add_entity(edge(&[(4.0, 0.0), (9.0, 0.0)], 0.0)).unwrap();
    let straight = Spline::from_control([0.0, 2.0, 4.0].map(|x| Vec2::new(x, 0.0)).to_vec(), 2);
    let sp = s.add_entity(EntityKind::Spline(straight)).unwrap().hex();
    let e = s.execute("trim", &json!({ "handle": sp, "pick": [1, 0] })).unwrap_err().to_string();
    assert!(e.contains("does not intersect"), "{e}");
}

/// A straight spline in line with an edge that comes to its end and turns back there is not cut:
/// from outside it does not intersect the edge, and from inside it lies along it. One that passes
/// the end is cut there, also when a sample is exactly at the end. One that starts within rounding of
/// the end does not pass it either, and a closed one does where it comes from the other side.
#[test]
fn trim_does_not_cut_a_straight_spline_that_turns_back_at_the_end_of_an_edge() {
    for turn in [0.0, 0.3] {
        let straight = |x: [f64; 3]| Spline::from_control(x.map(|x| Vec2::new(x, 0.0).rotate(turn)).to_vec(), 2);
        let line = edge(&[(0.0, 0.0), (10.0, 0.0)], turn);
        for (x, pick, answer) in [([-1.0, 1.0, -1.0], -0.5, "does not intersect"), ([1.0, -1.0, 1.0], 0.5, "lies along a cutting edge")] {
            let mut s = Session::new();
            s.add_entity(line.clone()).unwrap();
            let sp = s.add_entity(EntityKind::Spline(straight(x))).unwrap().hex();
            let pick = Vec2::new(pick, 0.0).rotate(turn);
            let e = s.execute("trim", &json!({ "handle": sp, "pick": [pick.x, pick.y] })).unwrap_err().to_string();
            assert!(e.contains(answer), "{x:?}: {e}");
        }
        for x in [[-5e-10, 0.0, -1.0], [-1.0, 0.0, -5e-10]] {
            let mut s = Session::new();
            s.add_entity(line.clone()).unwrap();
            let bent = Spline::from_control(x.map(|x| Vec2::new(x, 0.0).rotate(turn)).to_vec(), 1);
            let sp = s.add_entity(EntityKind::Spline(bent)).unwrap().hex();
            let pick = Vec2::new(-0.5, 0.0).rotate(turn);
            let e = s.execute("trim", &json!({ "handle": sp, "pick": [pick.x, pick.y] })).unwrap_err().to_string();
            assert!(e.contains("does not intersect"), "{x:?}: {e}");
        }
        let left = trim_along(&straight([-2.0, 0.0, 2.0]), &[line], Vec2::new(-1.0, 0.0).rotate(turn), turn, false);
        assert_ends(&left, &[(0.0, 0.0), (2.0, 0.0)]);
    }
}

#[test]
fn trim_does_not_cut_a_spline_at_a_near_miss() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let before = spline(&s, &sp);
    s_curve_edges(&mut s, 1e-7);
    assert!(s.execute("trim", &json!({ "handle": sp, "pick": [4.5, 0] })).is_err());
    assert_eq!(spline(&s, &sp), before);
}

// ---------------- LENGTHEN ----------------

/// A quarter of the ellipse x²/16 + y²/4 = 1, from (4,0) to (0,2).
fn quarter_ellipse(s: &mut Session) -> String {
    h(&s.execute("ellipse", &json!({ "center": [0, 0], "major": [4, 0], "ratio": 0.5, "start": 0, "end": 90 })).unwrap())
}

#[test]
fn lengthen_elliptical_arcs_along_the_ellipse() {
    let mut s = Session::new();
    let e = quarter_ellipse(&mut s);
    let l0 = length(&mut s, &e);
    assert!((l0 - ellipse(&s, &e).length()).abs() < 1e-9);
    // DElta at the end nearest the pick (the (0,2) end); the start stays.
    s.execute("lengthen", &json!({ "handle": e, "pick": [0, 2], "delta": 1.0 })).unwrap();
    assert!((length(&mut s, &e) - (l0 + 1.0)).abs() < 1e-6);
    assert!(ellipse(&s, &e).start.abs() < 1e-12);
    // Total, Percent; picking the start end moves the start.
    s.execute("lengthen", &json!({ "handle": e, "pick": [0, 2], "total": l0 })).unwrap();
    assert!((ellipse(&s, &e).end - FRAC_PI_2).abs() < 1e-6);
    s.execute("lengthen", &json!({ "handle": e, "pick": [4, 0], "percent": 200 })).unwrap();
    assert!((length(&mut s, &e) - 2.0 * l0).abs() < 1e-6);
    assert!((ellipse(&s, &e).end - FRAC_PI_2).abs() < 1e-6);
    assert!((ellipse(&s, &e).start - 1.5 * PI).abs() < 1e-6, "{}", ellipse(&s, &e).start);
    // DYnamic / To: the end follows the point round the ellipse.
    s.execute("lengthen", &json!({ "handle": e, "pick": [0, 2], "to": [-4, 0] })).unwrap();
    assert!((ellipse(&s, &e).end - PI).abs() < 1e-9);
    // Too long (a full ellipse), too short, angle options: errors, the arc unchanged.
    let before = ellipse(&s, &e);
    for p in [json!({ "total": 1000.0 }), json!({ "delta": -1000.0 }), json!({ "deltaAngle": 10 }), json!({ "percent": f64::MIN_POSITIVE })] {
        let mut q = p.clone();
        q["handle"] = json!(e);
        q["pick"] = json!([0, 2]);
        assert!(s.execute("lengthen", &q).is_err(), "{q}");
        assert_eq!(ellipse(&s, &e), before);
    }
}

#[test]
fn lengthen_open_splines() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let before = spline(&s, &sp);
    let l0 = length(&mut s, &sp);
    // Longer: runs on along the end tangent.
    s.execute("lengthen", &json!({ "handle": sp, "pick": [9, 0], "delta": 2f64.sqrt() })).unwrap();
    assert!(ends(&spline(&s, &sp)).1.near(Vec2::new(10.0, 1.0), 1e-9));
    assert!((length(&mut s, &sp) - l0 - 2f64.sqrt()).abs() < 1e-6);
    // Shorter from the start: the far end stays put.
    s.execute("lengthen", &json!({ "handle": sp, "pick": [0, 0], "total": 5.0 })).unwrap();
    let now = spline(&s, &sp);
    assert!((length(&mut s, &sp) - 5.0).abs() < 1e-6);
    assert!(ends(&now).1.near(Vec2::new(10.0, 1.0), 1e-9));
    assert!(dist_to(&before, ends(&now).0) < 1e-9, "the new start lies on the old curve");
    // To a point on the curve: cut there.
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let mid = before.eval(0.5);
    s.execute("lengthen", &json!({ "handle": sp, "pick": [9, 0], "to": [mid.x, mid.y] })).unwrap();
    assert!(ends(&spline(&s, &sp)).1.near(mid, 1e-6));
    // Closed splines and nonsense lengths are refused.
    let c = h(&s.execute("spline", &json!({ "fit": [[0, 0], [4, 0], [4, 4]], "closed": true })).unwrap());
    assert!(s.execute("lengthen", &json!({ "handle": c, "delta": 1 })).is_err());
    assert!(s.execute("lengthen", &json!({ "handle": sp, "pick": [9, 0], "delta": -1e9 })).is_err());
}

#[test]
fn shortening_a_tightly_bent_spline_reaches_the_requested_length() {
    // #705: a fixed quadrature left this cubic 0.137 longer than asked, whatever the mode.
    let control = json!([[2.164, -9.484], [8.964, -13.012], [-16.428, -1.276], [18.58, -18.08]]);
    let half = 26.708_124_545_291_4 / 2.0;
    for mode in [json!({ "total": half }), json!({ "delta": -half }), json!({ "percent": 50 })] {
        let mut s = Session::new();
        let sp = h(&s.execute("spline", &json!({ "degree": 3, "control": control })).unwrap());
        let before = spline(&s, &sp);
        assert!((length(&mut s, &sp) - 2.0 * half).abs() < 1e-6, "{mode}");
        let mut q = mode.clone();
        q["handle"] = json!(sp);
        s.execute("lengthen", &q).unwrap();
        let got = length(&mut s, &sp);
        assert!((got - half).abs() < 1e-6, "{mode}: {got}");
        let now = spline(&s, &sp);
        assert!(ends(&now).0.near(ends(&before).0, 1e-9), "{mode}");
        assert!(dist_to(&before, ends(&now).1) < 1e-9, "{mode}: the new end lies on the old curve");
    }
}

#[test]
fn lengthen_at_the_command_line_on_an_elliptical_arc() {
    let mut s = Session::new();
    let e = quarter_ellipse(&mut s);
    let l0 = ellipse(&s, &e).length();
    s.script("LENGTHEN DE 1 0,2\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!((ellipse(&s, &e).length() - l0 - 1.0).abs() < 1e-6);
}

// ---------------- JOIN ----------------

fn arc_on_ellipse(s: &mut Session, start: f64, end: f64) -> String {
    h(&s.execute("ellipse", &json!({ "center": [1, 1], "major": [4, 0], "ratio": 0.5, "start": start, "end": end })).unwrap())
}

#[test]
fn join_merges_elliptical_arcs_on_one_ellipse() {
    // Touching arcs: one larger arc.
    let mut s = Session::new();
    let a = arc_on_ellipse(&mut s, 0.0, 90.0);
    let b = arc_on_ellipse(&mut s, 90.0, 180.0);
    let r = s.execute("join", &json!({ "handles": [a, b] })).unwrap();
    assert_eq!(h(&r), a, "the source arc is kept");
    let m = ellipse(&s, &a);
    assert!(m.start.abs() < 1e-9 && (m.end - PI).abs() < 1e-9, "{m:?}");
    assert_eq!(count(&s), 1);
    // A gap closes; the widest gap stays open.
    let mut s = Session::new();
    let a = arc_on_ellipse(&mut s, 0.0, 90.0);
    let b = arc_on_ellipse(&mut s, 120.0, 270.0);
    s.execute("join", &json!({ "handles": [a, b] })).unwrap();
    let m = ellipse(&s, &a);
    assert!(m.start.abs() < 1e-9 && (m.end - 1.5 * PI).abs() < 1e-9, "{m:?}");
    // Two halves: the full ellipse. The same ellipse with its major axis the other way round
    // (parameters shifted by half a turn) counts.
    let mut s = Session::new();
    let a = arc_on_ellipse(&mut s, 0.0, 180.0);
    let b = h(&s.execute("ellipse", &json!({ "center": [1, 1], "major": [-4, 0], "ratio": 0.5, "start": 0, "end": 180 })).unwrap());
    s.execute("join", &json!({ "handles": [a, b] })).unwrap();
    assert!(ellipse(&s, &a).is_full());
    assert_eq!(count(&s), 1);
}

#[test]
fn join_names_an_elliptical_arc_twice_without_losing_it() {
    // The same arc twice is one object: nothing to join, and the arc stays.
    let mut s = Session::new();
    let a = arc_on_ellipse(&mut s, 0.0, 90.0);
    let before = ellipse(&s, &a);
    assert!(s.execute("join", &json!({ "handles": [a, a] })).is_err());
    assert_eq!(count(&s), 1);
    assert_eq!(ellipse(&s, &a), before);
    // Repeating the source next to a second arc still merges the two into the source.
    let mut s = Session::new();
    let a = arc_on_ellipse(&mut s, 0.0, 90.0);
    let b = arc_on_ellipse(&mut s, 90.0, 180.0);
    let r = s.execute("join", &json!({ "handles": [a, a, b] })).unwrap();
    assert_eq!(h(&r), a);
    let m = ellipse(&s, &a);
    assert!(m.start.abs() < 1e-9 && (m.end - PI).abs() < 1e-9, "{m:?}");
    assert_eq!(count(&s), 1);
}

#[test]
fn join_makes_one_spline_from_lines_arcs_polylines_and_splines() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let before = spline(&s, &sp);
    let line = h(&s.execute("line", &json!({ "points": [[-5, 0], [0, 0]] })).unwrap());
    // An arc leaving (9,0) and a polyline (with an arc segment) after it, picked in any order.
    let arc = h(&s.execute("arc", &json!({ "center": [9, 3], "radius": 3, "start": 270, "end": 0 })).unwrap());
    let pl = h(&s.execute("pline", &json!({ "vertices": [[12, 3], { "p": [12, 6], "bulge": 0.5 }, [14, 6]] })).unwrap());
    let far = h(&s.execute("line", &json!({ "points": [[50, 50], [60, 60]] })).unwrap());
    s.execute("join", &json!({ "handles": [line, pl, sp, arc, far] })).unwrap();
    let j = spline(&s, &line);
    let (a, b) = ends(&j);
    assert!(a.near(Vec2::new(-5.0, 0.0), 1e-9), "{a:?}");
    assert!(b.near(Vec2::new(14.0, 6.0), 1e-9), "{b:?}");
    // Every joined piece lies on the result, exactly for the arc.
    for p in samples(&before, 20) {
        assert!(dist_to(&j, p) < 1e-9, "{p:?}");
    }
    for k in 0..=8 {
        let t = -FRAC_PI_2 + FRAC_PI_2 * k as f64 / 8.0;
        assert!(dist_to(&j, Vec2::new(9.0 + 3.0 * t.cos(), 3.0 + 3.0 * t.sin())) < 1e-9);
    }
    // The unconnected line stays; the others are consumed.
    assert_eq!(count(&s), 2);
    assert!(matches!(kind(&s, &far), EntityKind::Line(_)));
    assert!(s.doc().unwrap().entity(Handle::parse_hex(&sp).unwrap()).is_none());
}

#[test]
fn join_at_the_command_line_names_the_result() {
    let mut s = Session::new();
    s_curve(&mut s);
    s.execute("line", &json!({ "points": [[9, 0], [12, 0]] })).unwrap();
    s.script("JOIN ALL\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|l| l.contains("2 objects joined into 1 spline")), "{:?}", s.log);
    assert!(matches!(s.doc().unwrap().model.last().unwrap().kind, EntityKind::Spline(_)));
    assert_eq!(count(&s), 1);
}

#[test]
fn join_at_the_command_line_counts_multiple_polylines() {
    let mut s = Session::new();
    for pts in [[[0, 0], [5, 0]], [[5, 0], [5, 5]], [[20, 0], [25, 0]], [[25, 0], [25, 5]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    s.script("JOIN ALL\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|l| l.contains("4 objects joined into 2 polylines")), "{:?}", s.log);
    assert_eq!(count(&s), 2);
}

#[test]
fn join_refuses_unconnected_curves() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let l = h(&s.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap());
    assert!(s.execute("join", &json!({ "handles": [sp, l] })).is_err());
    assert_eq!(count(&s), 2);
    // Arcs on different ellipses that do not touch.
    let a = arc_on_ellipse(&mut s, 0.0, 90.0);
    let b = h(&s.execute("ellipse", &json!({ "center": [40, 40], "major": [4, 0], "ratio": 0.5, "start": 0, "end": 90 })).unwrap());
    assert!(s.execute("join", &json!({ "handles": [a, b] })).is_err());
}

#[test]
fn hostile_curve_edits_do_not_panic() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let e = quarter_ellipse(&mut s);
    // A degenerate spline (all control points equal) and a huge-degree one.
    let d = h(&s.execute("spline", &json!({ "control": [[1, 1], [1, 1], [1, 1], [1, 1]] })).unwrap());
    s.execute("line", &json!({ "points": [[0, -50], [0, 50]] })).unwrap();
    for target in [&sp, &e, &d] {
        for p in [
            json!({ "delta": 1e308 }),
            json!({ "delta": f64::MAX }),
            json!({ "total": 1e-300 }),
            json!({ "percent": 1e300 }),
            json!({ "to": [1e308, -1e308] }),
            json!({ "to": [0, 0] }),
        ] {
            let mut q = p.clone();
            q["handle"] = json!(target);
            let _ = s.execute("lengthen", &q);
        }
        let _ = s.execute("extend", &json!({ "handle": target, "pick": [1e308, 1e308] }));
        let _ = s.execute("trim", &json!({ "handle": target, "pick": [-1e308, 0] }));
        for r in [0.0, 1e-300, 1e308] {
            let _ = s.execute("fillet", &json!({ "h1": target, "p1": [1e308, 0], "h2": sp, "p2": [0, 0], "radius": r }));
        }
        let _ = s.execute("join", &json!({ "handles": [target, sp, e, d] }));
    }
}

// ---------------- FILLET / CHAMFER ----------------

fn line_ends(s: &Session, h: &str) -> (Vec2, Vec2) {
    match kind(s, h) {
        EntityKind::Line(l) => (l.a.xy(), l.b.xy()),
        k => panic!("not a line: {k:?}"),
    }
}

/// The fillet arc made last: centre, radius and end points.
fn last_arc(s: &Session) -> (Vec2, f64, Vec2, Vec2) {
    match &s.doc().unwrap().model.last().unwrap().kind {
        EntityKind::Arc(a) => {
            let c = a.center.xy();
            (c, a.radius, c + Vec2::from_angle(a.start) * a.radius, c + Vec2::from_angle(a.end) * a.radius)
        }
        k => panic!("not an arc: {k:?}"),
    }
}

fn ellipse_point(deg: f64) -> [f64; 2] {
    let t = deg.to_radians();
    [4.0 * t.cos(), 2.0 * t.sin()]
}

/// The upper half of x²/16 + y²/4 = 1 and the line y = 1 across it (crossing at θ = 30°).
fn ellipse_and_line(s: &mut Session) -> (String, String) {
    let e = h(&s.execute("ellipse", &json!({ "center": [0, 0], "major": [4, 0], "ratio": 0.5, "start": 0, "end": 180 })).unwrap());
    let l = h(&s.execute("line", &json!({ "points": [[-6, 1], [6, 1]] })).unwrap());
    (e, l)
}

/// The fillet arc meets each object at a touch point, tangentially.
fn assert_tangent(at: Vec2, center: Vec2, tangent: Vec2) {
    assert!((at - center).normalized().dot(tangent.normalized()).abs() < 1e-6, "{at:?} {center:?} {tangent:?}");
}

#[test]
fn fillet_line_and_elliptical_arc() {
    let mut s = Session::new();
    let (e, l) = ellipse_and_line(&mut s);
    // Picks on the parts to keep: the line right of the corner, the arc below it.
    let r = s.execute("fillet", &json!({ "h1": l, "p1": [5, 1], "h2": e, "p2": ellipse_point(5.0), "radius": 0.5 })).unwrap();
    assert!(r["arc"].is_string(), "{r}");
    let (c, rad, a0, a1) = last_arc(&s);
    assert!((rad - 0.5).abs() < 1e-12 && (c.y - 0.5).abs() < 1e-9, "{c:?}");
    // The line keeps its right end and now starts at the touch point above the centre.
    let (la, lb) = line_ends(&s, &l);
    assert!(lb.near(Vec2::new(6.0, 1.0), 1e-12));
    assert!(la.near(Vec2::new(c.x, 1.0), 1e-9), "{la:?} {c:?}");
    // The arc keeps its start and ends at the other touch point, tangent to the fillet.
    let g = ellipse(&s, &e);
    assert!(g.start.abs() < 1e-12, "{g:?}");
    let te = g.at_param(g.end);
    assert!((te.dist(c) - 0.5).abs() < 1e-9);
    assert_tangent(te, c, g.derivative(g.end));
    // The fillet arc runs between the two touch points.
    assert!((a0.near(la, 1e-9) && a1.near(te, 1e-9)) || (a0.near(te, 1e-9) && a1.near(la, 1e-9)), "{a0:?} {a1:?}");
    assert_eq!(count(&s), 3);
}

#[test]
fn fillet_radius_zero_extends_an_elliptical_arc_to_a_line() {
    let mut s = Session::new();
    let e = h(&s.execute("ellipse", &json!({ "center": [0, 0], "major": [4, 0], "ratio": 0.5, "start": 0, "end": 20 })).unwrap());
    let l = h(&s.execute("line", &json!({ "points": [[-6, 1], [6, 1]] })).unwrap());
    s.execute("fillet", &json!({ "h1": e, "p1": ellipse_point(10.0), "h2": l, "p2": [5, 1], "radius": 0 })).unwrap();
    assert!((ellipse(&s, &e).end - PI / 6.0).abs() < 1e-9, "{:?}", ellipse(&s, &e));
    assert!(line_ends(&s, &l).0.near(Vec2::new(2.0 * 3f64.sqrt(), 1.0), 1e-9));
    assert_eq!(count(&s), 2);
}

#[test]
fn fillet_spline_and_line() {
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let l = h(&s.execute("line", &json!({ "points": [[4.5, -5], [4.5, 5]] })).unwrap());
    let before = spline(&s, &sp);
    let pick = before.eval(0.15);
    s.execute("fillet", &json!({ "h1": sp, "p1": [pick.x, pick.y], "h2": l, "p2": [4.5, 4], "radius": 0.3 })).unwrap();
    let (c, rad, _, _) = last_arc(&s);
    assert!((rad - 0.3).abs() < 1e-12);
    // The spline keeps its start and ends at a touch point on the old curve.
    let now = spline(&s, &sp);
    let (a, b) = ends(&now);
    assert!(a.near(Vec2::ZERO, 1e-9));
    assert!((b.dist(c) - 0.3).abs() < 1e-9 && dist_to(&before, b) < 1e-9);
    assert_tangent(b, c, now.derivative(now.domain().1));
    // The line keeps its top and starts level with the centre.
    let (la, lb) = line_ends(&s, &l);
    assert!(lb.near(Vec2::new(4.5, 5.0), 1e-12) && (la.y - c.y).abs() < 1e-9 && (c.x - 4.5).abs() > 0.29);
    // Radius 0: they meet where they cross.
    let mut s = Session::new();
    let sp = s_curve(&mut s);
    let l = h(&s.execute("line", &json!({ "points": [[4.5, -5], [4.5, 5]] })).unwrap());
    s.execute("fillet", &json!({ "h1": sp, "p1": [pick.x, pick.y], "h2": l, "p2": [4.5, 4], "radius": 0 })).unwrap();
    assert!(ends(&spline(&s, &sp)).1.near(Vec2::new(4.5, 0.0), 1e-9));
    assert!(line_ends(&s, &l).0.near(Vec2::new(4.5, 0.0), 1e-9));
}

/// A line crossing an open spline at one of its ends meets it there and leaves it whole, also for a
/// pick on that end or past it, where the nearest parameter of the pick is the end itself.
#[test]
fn fillet_at_an_end_of_a_spline_keeps_the_whole_spline() {
    // Each end of the S curve, and a point past it.
    for (end, past) in [([0.0, 0.0], [-1.0, -1.0]), ([9.0, 0.0], [10.0, 1.0])] {
        for pick in [end, past] {
            let mut s = Session::new();
            let sp = s_curve(&mut s);
            let [x, y] = end;
            let l = h(&s.execute("line", &json!({ "points": [[x, -5], [x, 5]] })).unwrap());
            let before = spline(&s, &sp);
            s.execute("fillet", &json!({ "h1": sp, "p1": pick, "h2": l, "p2": [x, 4], "radius": 0 })).unwrap();
            assert_eq!(spline(&s, &sp), before, "picked at {pick:?}");
            assert!(line_ends(&s, &l).0.near(Vec2::new(x, y), 1e-9), "picked at {pick:?}");
        }
    }
}

#[test]
fn fillet_at_the_command_line_with_no_trim() {
    let mut s = Session::new();
    let (e, l) = ellipse_and_line(&mut s);
    let (eb, lb) = (ellipse(&s, &e), line_ends(&s, &l));
    let [x, y] = ellipse_point(5.0);
    s.script(&format!("FILLET T N R 0.5 5,1 {x},{y}\n")).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(count(&s), 3, "{:?}", s.log);
    assert_eq!(ellipse(&s, &e), eb);
    assert_eq!(line_ends(&s, &l), lb);
    assert!((last_arc(&s).1 - 0.5).abs() < 1e-12);
}

#[test]
fn fillet_failures_leave_the_drawing_alone() {
    let mut s = Session::new();
    let (e, l) = ellipse_and_line(&mut s);
    let (eb, lb) = (ellipse(&s, &e), line_ends(&s, &l));
    // Invalid radii, the same object twice: errors.
    assert!(s.execute("fillet", &json!({ "h1": l, "p1": [5, 1], "h2": e, "p2": ellipse_point(5.0), "radius": -1 })).is_err());
    assert!(s.execute("fillet", &json!({ "h1": e, "p1": [4, 0], "h2": e, "p2": [0, 2], "radius": 1 })).is_err());
    assert_eq!(ellipse(&s, &e), eb);
    assert_eq!(line_ends(&s, &l), lb);
    // CHAMFER does not take ellipses or splines, and says so.
    let err = s.execute("chamfer", &json!({ "h1": l, "p1": [5, 1], "h2": e, "p2": ellipse_point(5.0), "d1": 1 })).unwrap_err();
    assert!(err.to_string().contains("cannot chamfer"), "{err}");
    // No circle of that radius touches a spline within its ends and a far line.
    let sp = s_curve(&mut s);
    let far = h(&s.execute("line", &json!({ "points": [[100, -5], [100, 5]] })).unwrap());
    let before = spline(&s, &sp);
    let err = s.execute("fillet", &json!({ "h1": sp, "p1": [9, 0], "h2": far, "p2": [100, 0], "radius": 0.1 })).unwrap_err();
    assert!(err.to_string().contains("No fillet"), "{err}");
    assert_eq!(spline(&s, &sp), before);
}

// ---------------- FILLET / CHAMFER with polyline segments ----------------

fn pline(s: &mut Session, pts: &[[f64; 2]], closed: bool) -> String {
    h(&s.execute("pline", &json!({ "vertices": pts, "closed": closed })).unwrap())
}

/// Vertices as (x, y, bulge), rounded.
fn verts(s: &Session, h: &str) -> Vec<(f64, f64, f64)> {
    let r = |v: f64| (v * 1e9).round() / 1e9;
    match kind(s, h) {
        EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| (r(v.p.x), r(v.p.y), r(v.bulge))).collect(),
        k => panic!("not a polyline: {k:?}"),
    }
}

/// Bulge of a quarter turn, counter-clockwise.
fn quarter() -> f64 {
    ((PI / 8.0).tan() * 1e9).round() / 1e9
}

#[test]
fn fillet_and_chamfer_two_segments_of_one_polyline() {
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.execute("fillet", &json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [10, 5], "radius": 2 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 0.0, 0.0), (8.0, 0.0, quarter()), (10.0, 2.0, 0.0), (10.0, 10.0, 0.0)]);
    assert_eq!(count(&s), 1);
    // CHAMFER: the first distance goes on the first segment picked.
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.execute("chamfer", &json!({ "h1": p, "p1": [10, 5], "h2": p, "p2": [5, 0], "d1": 1, "d2": 2 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 0.0, 0.0), (8.0, 0.0, 0.0), (10.0, 1.0, 0.0), (10.0, 10.0, 0.0)]);
    // One segment between them: the corner replaces it (radius 0: a sharp corner).
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [11.0, 1.0], [11.0, 10.0]], false);
    s.execute("fillet", &json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [11, 5], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 0.0, 0.0), (11.0, 0.0, 0.0), (11.0, 10.0, 0.0)]);
    // A closed polyline's corner across its start vertex.
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true);
    s.execute("fillet", &json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [0, 5], "radius": 1 })).unwrap();
    let v = verts(&s, &p);
    assert_eq!(v.len(), 5, "{v:?}");
    assert!(v.contains(&(0.0, 1.0, quarter())) && v.contains(&(1.0, 0.0, 0.0)), "{v:?}");
    assert!(!v.iter().any(|(x, y, _)| *x == 0.0 && *y == 0.0));
}

#[test]
fn fillet_and_chamfer_a_line_into_a_polyline() {
    // The polyline's last segment with a line: the line joins the polyline.
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 5.0], [0.0, 0.0], [8.0, 0.0]], false);
    let l = h(&s.execute("line", &json!({ "points": [[10, 2], [10, 10]] })).unwrap());
    s.execute("fillet", &json!({ "h1": p, "p1": [4, 0], "h2": l, "p2": [10, 8], "radius": 1 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 5.0, 0.0), (0.0, 0.0, 0.0), (9.0, 0.0, quarter()), (10.0, 1.0, 0.0), (10.0, 10.0, 0.0)]);
    assert_eq!(count(&s), 1);
    // Its first segment, the line picked first, CHAMFER distances in pick order.
    let mut s = Session::new();
    let p = pline(&mut s, &[[8.0, 0.0], [0.0, 0.0], [0.0, 5.0]], false);
    let l = h(&s.execute("line", &json!({ "points": [[10, 2], [10, 10]] })).unwrap());
    s.execute("chamfer", &json!({ "h1": l, "p1": [10, 8], "h2": p, "p2": [4, 0], "d1": 1, "d2": 2 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(10.0, 10.0, 0.0), (10.0, 1.0, 0.0), (8.0, 0.0, 0.0), (0.0, 0.0, 0.0), (0.0, 5.0, 0.0)]);
    assert_eq!(count(&s), 1);
}

#[test]
fn a_line_crossing_a_polyline_end_segment_keeps_the_picked_side() {
    // An L whose end segment a line crosses. Picked right of the crossing, the polyline keeps that
    // part and drops the rest past the crossing, the line's picked part joining it (as AutoCAD).
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 1.0], [0.0, 0.0], [4.0, 0.0]], false);
    let l = h(&s.execute("line", &json!({ "points": [[2, -1], [2, 1.5]] })).unwrap());
    s.execute("fillet", &json!({ "h1": l, "p1": [2, 1], "h2": p, "p2": [3, 0], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(2.0, 1.5, 0.0), (2.0, 0.0, 0.0), (4.0, 0.0, 0.0)]);
    assert_eq!(count(&s), 1);
    // Picked left of it, the L stays and the line's lower part joins.
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 1.0], [0.0, 0.0], [4.0, 0.0]], false);
    let _ = h(&s.execute("line", &json!({ "points": [[2, -1], [2, 1.5]] })).unwrap());
    s.script("FILLET R 0 1,0 2,-0.5\n").unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 1.0, 0.0), (0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (2.0, -1.0, 0.0)]);
}

#[test]
fn fillet_joins_two_polylines_at_their_end_segments() {
    // A wall line short of the corner and an open outline ending under it: one polyline, as AutoCAD.
    let mut s = Session::new();
    let a = pline(&mut s, &[[0.0, 8.55], [0.0, 1.25]], false);
    let b = pline(&mut s, &[[0.15, 0.15], [1.0, 0.15], [1.0, 0.0], [0.0, 0.0]], false);
    s.execute("fillet", &json!({ "h1": a, "p1": [0, 5], "h2": b, "p2": [0.5, 0], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &a), vec![(0.0, 8.55, 0.0), (0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 0.15, 0.0), (0.15, 0.15, 0.0)]);
    assert_eq!(count(&s), 1);
    // The other picked first keeps its direction; a radius rounds the corner.
    let mut s = Session::new();
    let a = pline(&mut s, &[[0.0, 8.0], [0.0, 2.0]], false);
    let b = pline(&mut s, &[[5.0, 5.0], [5.0, 0.0], [1.0, 0.0]], false);
    s.execute("fillet", &json!({ "h1": b, "p1": [3, 0], "h2": a, "p2": [0, 5], "radius": 1 })).unwrap();
    assert_eq!(verts(&s, &b), vec![(5.0, 5.0, 0.0), (5.0, 0.0, 0.0), (1.0, 0.0, -quarter()), (0.0, 1.0, 0.0), (0.0, 8.0, 0.0)]);
    assert_eq!(count(&s), 1);
}

#[test]
fn fillet_joins_a_polyline_end_segment_crossing_another_polylines_middle_segment() {
    // As AutoCAD: each keeps its picked side of the crossing, the rest past it goes (here the
    // stub below the crossing, and the middle segment's left part with the leg after it).
    let mut s = Session::new();
    let a = pline(&mut s, &[[0.0, -0.4], [0.0, 0.15], [1.4, 0.15], [1.4, 1.9], [1.2, 1.9]], false);
    let b = pline(&mut s, &[[3.4, -0.5], [3.4, 0.0], [-0.7, 0.0], [-0.7, -3.0]], false);
    s.execute("fillet", &json!({ "h1": a, "p1": [0, 0.1], "h2": b, "p2": [2, 0], "radius": 0 })).unwrap();
    assert_eq!(
        verts(&s, &a),
        vec![(3.4, -0.5, 0.0), (3.4, 0.0, 0.0), (0.0, 0.0, 0.0), (0.0, 0.15, 0.0), (1.4, 0.15, 0.0), (1.4, 1.9, 0.0), (1.2, 1.9, 0.0)]
    );
    assert_eq!(count(&s), 1);
}

/// A closed polyline filleted with a line opens at its first vertex, as AutoCAD does: the picked
/// side of the picked segment joins the line, either side, and the result is open. AutoCAD's
/// results for these shapes (a 4 x 3 RECTANG with a line short of it, crossing it, and level
/// with its right side).
#[test]
fn a_closed_polyline_opens_at_its_first_vertex_to_join_a_line() {
    let rect = |s: &mut Session, x: f64| pline(s, &[[x, 0.0], [x + 4.0, 0.0], [x + 4.0, 3.0], [x, 3.0]], true);
    let line = |s: &mut Session, a: [f64; 2], b: [f64; 2]| h(&s.execute("line", &json!({ "points": [a, b] })).unwrap());
    let open = |s: &Session, p: &str| match kind(s, p) {
        EntityKind::LwPolyline(pl) => !pl.closed,
        _ => false,
    };
    // A line short of the top side, the top's left part picked.
    let mut s = Session::new();
    let p = rect(&mut s, 0.0);
    let l = line(&mut s, [2.0, 4.5], [2.0, 3.6]);
    s.execute("fillet", &json!({ "h1": l, "p1": [2, 4.2], "h2": p, "p2": [1, 3], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(2.0, 4.5, 0.0), (2.0, 3.0, 0.0), (0.0, 3.0, 0.0), (0.0, 0.0, 0.0)]);
    assert!(open(&s, &p));
    assert_eq!(count(&s), 1);
    // Its right part: the other way round the rectangle.
    let mut s = Session::new();
    let p = rect(&mut s, 0.0);
    let l = line(&mut s, [2.0, 4.5], [2.0, 3.6]);
    s.execute("fillet", &json!({ "h1": l, "p1": [2, 4.2], "h2": p, "p2": [3, 3], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(0.0, 0.0, 0.0), (4.0, 0.0, 0.0), (4.0, 3.0, 0.0), (2.0, 3.0, 0.0), (2.0, 4.5, 0.0)]);
    // A line crossing the top side, its inner part picked.
    let mut s = Session::new();
    let p = rect(&mut s, 9.0);
    let l = line(&mut s, [11.0, 1.8], [11.0, 4.5]);
    s.execute("fillet", &json!({ "h1": l, "p1": [11, 2.2], "h2": p, "p2": [10, 3], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(11.0, 1.8, 0.0), (11.0, 3.0, 0.0), (9.0, 3.0, 0.0), (9.0, 0.0, 0.0)]);
    // A line level with the right side, below it or above it.
    for (pick, want) in [
        ([22.0, 1.0], vec![(18.0, 0.0, 0.0), (22.0, 0.0, 0.0), (22.0, 2.5, 0.0), (23.5, 2.5, 0.0)]),
        ([22.0, 2.8], vec![(23.5, 2.5, 0.0), (22.0, 2.5, 0.0), (22.0, 3.0, 0.0), (18.0, 3.0, 0.0), (18.0, 0.0, 0.0)]),
    ] {
        let mut s = Session::new();
        let p = rect(&mut s, 18.0);
        let l = line(&mut s, [23.5, 2.5], [22.6, 2.5]);
        s.execute("fillet", &json!({ "h1": l, "p1": [23.2, 2.5], "h2": p, "p2": pick, "radius": 0 })).unwrap();
        assert_eq!(verts(&s, &p), want, "{pick:?}");
    }
}

/// An arc segment crossed by a line is cut where they cross (radius 0), keeping its picked side,
/// with the bulge of what is left of it: AutoCAD's result for this shape. A line that misses
/// the arc, or a radius, is refused, as AutoCAD refuses them.
#[test]
fn an_arc_segment_crossed_by_a_line_is_cut_there() {
    let shape = |s: &mut Session| {
        let p =
            h(&s.execute("pline", &json!({ "vertices": [[45, 0], { "p": [47, 0], "bulge": -0.4 }, [49, 0], [49, -1.5]], "closed": false })).unwrap());
        let l = h(&s.execute("line", &json!({ "points": [[48, -0.5], [48, 2.2]] })).unwrap());
        (p, l)
    };
    let half = ((-4.0 * 0.4f64.atan() / 2.0 / 4.0).tan() * 1e9).round() / 1e9;
    let mut s = Session::new();
    let (p, l) = shape(&mut s);
    s.execute("fillet", &json!({ "h1": l, "p1": [48, 1.5], "h2": p, "p2": [48.8, 0.25], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(48.0, 2.2, 0.0), (48.0, 0.4, half), (49.0, 0.0, 0.0), (49.0, -1.5, 0.0)]);
    assert_eq!(count(&s), 1);
    // The other side of the arc.
    let mut s = Session::new();
    let (p, l) = shape(&mut s);
    s.execute("fillet", &json!({ "h1": l, "p1": [48, 1.5], "h2": p, "p2": [47.2, 0.25], "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(45.0, 0.0, 0.0), (47.0, 0.0, half), (48.0, 0.4, 0.0), (48.0, 2.2, 0.0)]);
    // A pick a little before the arc's start (within the pick box) keeps the start side.
    let mut s = Session::new();
    let p = h(&s.execute("pline", &json!({ "vertices": [{ "p": [47, 0], "bulge": -0.4 }, [49, 0], [49, -1.5]], "closed": false })).unwrap());
    let l = h(&s.execute("line", &json!({ "points": [[48, -0.5], [48, 2.2]] })).unwrap());
    // On the arc's circle (centre 48,-1.05, radius 1.45), 2.4° before its start.
    let a = (1.05f64).atan2(-1.0) + 2.4f64.to_radians();
    let pick = [48.0 + 1.45 * a.cos(), -1.05 + 1.45 * a.sin()];
    s.execute("fillet", &json!({ "h1": l, "p1": [48, 1.5], "h2": p, "p2": pick, "radius": 0 })).unwrap();
    assert_eq!(verts(&s, &p), vec![(47.0, 0.0, half), (48.0, 0.4, 0.0), (48.0, 2.2, 0.0)]);
    // An end arc the line doesn't reach, at radius 0 or not: refused, nothing changed.
    for r in [0.0, 0.3] {
        let mut s = Session::new();
        let p = h(&s.execute("pline", &json!({ "vertices": [[27, 0], { "p": [29, 0], "bulge": 0.3 }, [30.2, 1.2]], "closed": false })).unwrap());
        let l = h(&s.execute("line", &json!({ "points": [[31.2, -0.5], [31.2, 3]] })).unwrap());
        let before = verts(&s, &p);
        assert!(s.execute("fillet", &json!({ "h1": p, "p1": [29.8, 0.6], "h2": l, "p2": [31.2, 2.5], "radius": r })).is_err());
        assert_eq!(verts(&s, &p), before);
    }
}

#[test]
fn polyline_fillets_at_the_command_line_and_with_no_trim() {
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.script("FILLET R 2 5,0 10,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(verts(&s, &p).len(), 4, "{:?}", s.log);
    // No trim: the polyline stays, the arc is drawn on its own.
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    let before = verts(&s, &p);
    s.script("FILLET T N R 2 5,0 10,5\n").unwrap();
    assert_eq!(verts(&s, &p), before);
    let (c, r, _, _) = last_arc(&s);
    assert!(c.near(Vec2::new(8.0, 2.0), 1e-9) && (r - 2.0).abs() < 1e-9, "{c:?} {r}");
}

#[test]
fn polyline_fillet_refusals_leave_it_alone() {
    let mut s = Session::new();
    let p = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 20.0]], false);
    let before = verts(&s, &p);
    let c = h(&s.execute("circle", &json!({ "center": [30, 0], "radius": 1 })).unwrap());
    let l = h(&s.execute("line", &json!({ "points": [[20, -5], [20, 5]] })).unwrap());
    for q in [
        // Segments too far apart, the same segment, a circle, a segment parallel to a line, too big.
        json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [0, 15], "radius": 1 }),
        json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [6, 0], "radius": 1 }),
        json!({ "h1": p, "p1": [5, 0], "h2": c, "p2": [31, 0], "radius": 1 }),
        json!({ "h1": p, "p1": [10, 5], "h2": l, "p2": [20, 4], "radius": 1 }),
        json!({ "h1": p, "p1": [5, 0], "h2": p, "p2": [10, 5], "radius": 100 }),
    ] {
        assert!(s.execute("fillet", &q).is_err(), "{q}");
        assert_eq!(verts(&s, &p), before);
    }
    assert_eq!(count(&s), 3);
}

#[test]
fn trim_spline_cuts_at_exact_line_and_circle_intersections() {
    let mut s = Session::new();
    let sp = h(&s.execute("spline", &json!({ "fit": [[0, 0], [3, 4], [6, -2], [10, 1]] })).unwrap());
    let orig = spline(&s, &sp);
    let _c = h(&s.execute("circle", &json!({ "center": [5, 1], "radius": 3 })).unwrap());
    let hits = orig.intersect_circle(&cadcraft_geom::Circle::new(Vec2::new(5.0, 1.0), 3.0));
    assert!(hits.len() >= 2);
    let mid_t = 0.5 * (hits[0].0 + hits[1].0);
    let mid_p = orig.eval(mid_t);
    s.execute("trim", &json!({ "handle": sp, "pick": [mid_p.x, mid_p.y] })).unwrap();
    // Both kept pieces must end right on the cutting circle within 1e-9.
    let ends_on_circle: usize = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(x) => {
                let (lo, hi) = x.domain();
                Some([x.eval(lo), x.eval(hi)])
            }
            _ => None,
        })
        .flatten()
        .filter(|pt| (pt.dist(Vec2::new(5.0, 1.0)) - 3.0).abs() < 1e-9)
        .count();
    assert_eq!(ends_on_circle, 2);
}
