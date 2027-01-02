//! SVG output writes circles, arcs, ellipses and splines as curves of their own. The written path
//! is read by the rules of the SVG specification and its points compared with the drawing's curve.

use std::f64::consts::{PI, TAU};
use std::sync::Arc as Shared;

use cadcraft_doc::{Arc, Block, Circle, Common, Drawing, Ellipse, Entity, EntityKind, Handle, Insert, Line, Linetype, LwPolyline, Space, Viewport};
use cadcraft_geom::{Bounds2, PolyVertex, Spline, Vec2, Vec3};
use cadcraft_io::svg;

/// One command of a path: its letter and the points along it, the start included.
struct Step {
    command: char,
    points: Vec<Vec2>,
}

/// The `d` of every `<path>` that is stroked, in order.
fn stroked(svg: &str) -> Vec<&str> {
    svg.split("<path ")
        .skip(1)
        .filter_map(|t| t.split('>').next())
        .filter(|t| t.contains("fill=\"none\""))
        .filter_map(|t| t.split(" d=\"").nth(1).or_else(|| t.strip_prefix("d=\""))?.split('"').next())
        .collect()
}

/// The path data as commands, each sampled as the specification draws it.
fn steps(d: &str) -> Vec<Step> {
    let mut words: Vec<String> = vec![String::new()];
    for c in d.chars() {
        if c.is_ascii_alphabetic() && c != 'e' {
            words.push(c.to_string());
            words.push(String::new());
        } else if c == ' ' || c == ',' {
            words.push(String::new());
        } else if let Some(w) = words.last_mut() {
            w.push(c);
        }
    }
    let mut words = words.into_iter().filter(|w| !w.is_empty()).peekable();
    let mut out = Vec::new();
    let (mut at, mut start) = (Vec2::ZERO, Vec2::ZERO);
    while let Some(word) = words.next() {
        let command = word.chars().next().unwrap();
        let mut number = || words.next().unwrap().parse::<f64>().unwrap();
        let points = match command {
            'M' => {
                at = Vec2::new(number(), number());
                start = at;
                vec![at]
            }
            'L' => {
                let to = Vec2::new(number(), number());
                (0..=64).map(|i| at.lerp(to, f64::from(i) / 64.0)).collect()
            }
            'C' => {
                let a = Vec2::new(number(), number());
                let b = Vec2::new(number(), number());
                let to = Vec2::new(number(), number());
                (0..=64).map(|i| bezier([at, a, b, to], f64::from(i) / 64.0)).collect()
            }
            'A' => {
                let (rx, ry, turn) = (number(), number(), number());
                let (large, sweep) = (number() != 0.0, number() != 0.0);
                let to = Vec2::new(number(), number());
                arc_points(at, to, rx, ry, turn.to_radians(), large, sweep)
            }
            'Z' => (0..=64).map(|i| at.lerp(start, f64::from(i) / 64.0)).collect(),
            other => panic!("command {other} in {d}"),
        };
        at = *points.last().unwrap();
        out.push(Step { command, points });
    }
    out
}

fn bezier(p: [Vec2; 4], t: f64) -> Vec2 {
    let u = 1.0 - t;
    p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// An elliptical arc by its end points (SVG 1.1, F.6.5 and F.6.6).
fn arc_points(from: Vec2, to: Vec2, rx: f64, ry: f64, turn: f64, large: bool, sweep: bool) -> Vec<Vec2> {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    let p = ((from - to) * 0.5).rotate(-turn);
    let lambda = (p.x / rx).powi(2) + (p.y / ry).powi(2);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let top = (rx * ry).powi(2) - (rx * p.y).powi(2) - (ry * p.x).powi(2);
    let bottom = (rx * p.y).powi(2) + (ry * p.x).powi(2);
    let k = (top / bottom).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let c = Vec2::new(k * rx * p.y / ry, -k * ry * p.x / rx);
    let center = c.rotate(turn) + from.mid(to);
    let angle = |q: Vec2| ((q.y - c.y) / ry).atan2((q.x - c.x) / rx);
    let first = angle(p);
    let mut delta = (angle(p * -1.0) - first).rem_euclid(TAU);
    if !sweep {
        delta -= TAU;
    }
    (0..=64)
        .map(|i| {
            let (s, co) = (first + delta * f64::from(i) / 64.0).sin_cos();
            center + Vec2::new(rx * co, ry * s).rotate(turn)
        })
        .collect()
}

fn commands(d: &str) -> String {
    steps(d).iter().map(|s| s.command).collect()
}

/// The window every test exports: page `(x, y)` is drawing `(x + min.x, max.y - y)`.
fn window(center: Vec2) -> Bounds2 {
    Bounds2 { min: center - Vec2::new(100.0, 100.0), max: center + Vec2::new(100.0, 100.0) }
}

fn add(d: &mut Drawing, kind: EntityKind) {
    d.add(&Space::Model, Common::default(), kind).unwrap();
}

/// The one path the drawing exports to, in drawing coordinates.
fn written(d: &Drawing, center: Vec2) -> Vec<Step> {
    let w = window(center);
    let out = svg::export_window(d, &Space::Model, Some(w));
    let paths = stroked(&out);
    assert_eq!(paths.len(), 1, "{out}");
    let mut steps = steps(paths[0]);
    for s in &mut steps {
        for q in &mut s.points {
            *q = Vec2::new(q.x + w.min.x, w.max.y - q.y);
        }
    }
    steps
}

fn all(steps: &[Step]) -> Vec<Vec2> {
    steps.iter().flat_map(|s| s.points.iter().copied()).collect()
}

fn letters(steps: &[Step]) -> String {
    steps.iter().map(|s| s.command).collect()
}

/// Every point of `curve` is near a written sample, and every written point is near the curve.
#[track_caller]
fn same_shape(steps: &[Step], curve: &[Vec2], off: impl Fn(Vec2) -> f64, tol: f64) {
    let points = all(steps);
    for q in &points {
        assert!(off(*q) <= tol, "{q:?} is {} off the curve", off(*q));
    }
    // The samples are chords of the path, so allow for half the widest gap between two.
    let gap = points.windows(2).map(|w| w[0].dist(w[1])).fold(0.0, f64::max);
    for c in curve {
        let near = points.iter().map(|q| q.dist(*c)).fold(f64::INFINITY, f64::min);
        assert!(near <= gap / 2.0 + tol, "{c:?} of the curve is {near} from the path");
    }
}

fn conic(center: Vec2, u: Vec2, v: Vec2, start: f64, sweep: f64) -> Vec<Vec2> {
    (0..=200)
        .map(|i| {
            let (s, c) = (start + sweep * f64::from(i) / 200.0).sin_cos();
            center + u * c + v * s
        })
        .collect()
}

/// How far `q` is from the whole ellipse `center + u cos t + v sin t`, `u` and `v` at right angles.
fn off_ellipse(center: Vec2, u: Vec2, v: Vec2) -> impl Fn(Vec2) -> f64 {
    move |q| {
        let d = q - center;
        let r = (d.dot(u) / u.dot(u)).hypot(d.dot(v) / v.dot(v));
        (r - 1.0).abs() * u.len().min(v.len())
    }
}

fn circle(center: Vec2, radius: f64) -> EntityKind {
    EntityKind::Circle(Circle { center: Vec3::new(center.x, center.y, 0.0), radius })
}

#[test]
fn a_circle_is_one_closed_path_of_two_arcs() {
    for center in [Vec2::new(3.0, 4.0), Vec2::new(2.0e7, -3.0e7)] {
        let mut d = Drawing::new_metric();
        add(&mut d, circle(center, 40.0));
        let steps = written(&d, center);
        assert_eq!(letters(&steps), "MAAZ");
        let (u, v) = (Vec2::new(40.0, 0.0), Vec2::new(0.0, 40.0));
        same_shape(&steps, &conic(center, u, v, 0.0, TAU), |q| (q.dist(center) - 40.0).abs(), 1e-6);
    }
}

#[test]
fn arcs_keep_their_ends_and_their_side() {
    let center = Vec2::new(-20.0, 10.0);
    // A quarter, one past half a turn, one past three quarters, a tiny one and one through zero.
    for (start, sweep, expected) in [(0.3, 0.5 * PI, "MA"), (1.0, 1.3 * PI, "MA"), (2.0, 1.8 * PI, "MAA"), (0.7, 0.01, "MA"), (5.5, 1.5, "MA")] {
        let mut d = Drawing::new_metric();
        let end = (start + sweep) % TAU;
        add(&mut d, EntityKind::Arc(Arc { center: Vec3::new(center.x, center.y, 0.0), radius: 50.0, start, end }));
        let steps = written(&d, center);
        assert_eq!(letters(&steps), expected, "sweep {sweep}");
        let (u, v) = (Vec2::new(50.0, 0.0), Vec2::new(0.0, 50.0));
        let exact = conic(center, u, v, start, sweep);
        same_shape(&steps, &exact, |q| (q.dist(center) - 50.0).abs(), 1e-6);
        let points = all(&steps);
        assert!(points[0].dist(exact[0]) < 1e-6 && points.last().unwrap().dist(*exact.last().unwrap()) < 1e-6, "sweep {sweep}");
    }
}

#[test]
fn ellipses_and_elliptical_arcs_are_arcs() {
    let center = Vec2::new(5.0, -5.0);
    let major = Vec2::new(60.0, 0.0).rotate(0.6);
    let minor = major.perp() * 0.4;
    for (start, sweep, expected) in [(0.0, TAU, "MAAZ"), (0.5, 2.0, "MA"), (4.0, 4.0, "MA")] {
        let mut d = Drawing::new_metric();
        let end = if sweep == TAU { TAU } else { (start + sweep) % TAU };
        let kind = Ellipse { center: Vec3::new(center.x, center.y, 0.0), major: Vec3::new(major.x, major.y, 0.0), ratio: 0.4, start, end };
        add(&mut d, EntityKind::Ellipse(kind));
        let steps = written(&d, center);
        assert_eq!(letters(&steps), expected);
        same_shape(&steps, &conic(center, major, minor, start, sweep), off_ellipse(center, major, minor), 1e-6);
    }
}

fn block(d: &mut Drawing, kind: EntityKind, scale: Vec3, rotation: f64) {
    let mut block = Block::new("B");
    block.entities.push(Entity { handle: Handle(0x300), common: Common::default(), kind });
    d.blocks.insert(block.name.clone(), Shared::new(block));
    let insert = Insert {
        block: "B".into(),
        insert: Vec3::new(10.0, 20.0, 0.0),
        scale,
        rotation,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    add(d, EntityKind::Insert(insert));
}

#[test]
fn a_block_scaled_unevenly_or_mirrored_still_gives_arcs() {
    let at = Vec2::new(10.0, 20.0);
    for (scale, rotation) in [(Vec2::new(3.0, 1.0), 0.5), (Vec2::new(-2.0, 2.0), 0.3), (Vec2::new(1.0, -4.0), 2.0)] {
        let mut d = Drawing::new_metric();
        // An arc of the block's own, so the mirror shows.
        let arc = Arc { center: Vec3::new(2.0, 1.0, 0.0), radius: 10.0, start: 0.2, end: 2.2 };
        block(&mut d, EntityKind::Arc(arc), Vec3::new(scale.x, scale.y, 1.0), rotation);
        let place = |q: Vec2| at + Vec2::new(q.x * scale.x, q.y * scale.y).rotate(rotation);
        let exact: Vec<Vec2> = conic(Vec2::new(2.0, 1.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 0.2, 2.0).into_iter().map(place).collect();
        let steps = written(&d, at);
        assert_eq!(letters(&steps), "MA");
        let center = place(Vec2::new(2.0, 1.0));
        let (u, v) = (Vec2::new(10.0 * scale.x, 0.0).rotate(rotation), Vec2::new(0.0, 10.0 * scale.y).rotate(rotation));
        same_shape(&steps, &exact, off_ellipse(center, u, v), 1e-6);
        let points = all(&steps);
        assert!(points[0].dist(exact[0]) < 1e-6 && points.last().unwrap().dist(exact[200]) < 1e-6);
    }
}

fn polyline(points: &[(f64, f64, f64)], closed: bool) -> EntityKind {
    let vertices = points.iter().map(|&(x, y, bulge)| PolyVertex { bulge, ..PolyVertex::new(Vec2::new(x, y)) }).collect();
    EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width: 0.0, elevation: 0.0, plinegen: false })
}

#[test]
fn polyline_bulges_are_arcs_and_straight_sides_stay_straight() {
    let mut d = Drawing::new_metric();
    // A shallow arc, a reversed one past half a turn (bulge -2) and one near a whole turn (bulge 5).
    add(&mut d, polyline(&[(0.0, 0.0, 0.0), (30.0, 0.0, 0.25), (30.0, 20.0, -2.0), (10.0, 20.0, 0.0), (0.0, 20.0, 5.0)], true));
    let steps = written(&d, Vec2::ZERO);
    assert_eq!(letters(&steps), "MLAALAAZ");
    // The circle through `a` and `b` whose arc has this bulge (a quarter of the angle's tangent).
    let arc = |a: Vec2, b: Vec2, bulge: f64| {
        let sweep = 4.0 * bulge.atan();
        let center = a.mid(b) + (b - a).perp() * (0.5 / (sweep / 2.0).tan());
        let d = a - center;
        conic(center, d, d.perp(), 0.0, sweep)
    };
    let p = |x: f64, y: f64| Vec2::new(x, y);
    for (step, exact) in [(2, arc(p(30.0, 0.0), p(30.0, 20.0), 0.25)), (3, arc(p(30.0, 20.0), p(10.0, 20.0), -2.0))] {
        let center = circle_center(&exact);
        same_shape(&steps[step..=step], &exact, |q| (q.dist(center) - exact[0].dist(center)).abs(), 1e-6);
    }
    let exact = arc(p(0.0, 20.0), p(0.0, 0.0), 5.0);
    let center = circle_center(&exact);
    same_shape(&steps[5..=6], &exact, |q| (q.dist(center) - exact[0].dist(center)).abs(), 1e-6);
}

fn circle_center(arc: &[Vec2]) -> Vec2 {
    let (a, b, c) = (arc[0], arc[arc.len() / 3], arc[2 * arc.len() / 3]);
    let (u, v) = (b - a, c - a);
    let k = 2.0 * u.cross(v);
    a + Vec2::new(v.y * u.dot(u) - u.y * v.dot(v), u.x * v.dot(v) - v.x * u.dot(u)) / k
}

#[test]
fn a_polyline_of_straight_sides_is_still_a_polyline() {
    let mut d = Drawing::new_metric();
    add(&mut d, polyline(&[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0), (10.0, 10.0, 0.0)], false));
    add(&mut d, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 5.0, 0.0) }));
    let out = svg::export_window(&d, &Space::Model, Some(window(Vec2::ZERO)));
    assert_eq!(out.matches("<polyline").count(), 2, "{out}");
    assert!(stroked(&out).is_empty(), "{out}");
}

fn control() -> Vec<Vec2> {
    [(-60.0, 0.0), (-30.0, 50.0), (-5.0, -40.0), (20.0, 45.0), (35.0, -10.0), (50.0, 30.0), (70.0, 0.0)].map(|(x, y)| Vec2::new(x, y)).to_vec()
}

#[test]
fn a_cubic_or_quadratic_spline_is_written_exactly() {
    for degree in [2, 3] {
        let spline = Spline::from_control(control(), degree);
        let mut d = Drawing::new_metric();
        add(&mut d, EntityKind::Spline(spline.clone()));
        let steps = written(&d, Vec2::ZERO);
        let spans: Vec<(f64, f64)> = {
            let mut knots = spline.knots.clone();
            knots.dedup();
            knots.windows(2).map(|w| (w[0], w[1])).collect()
        };
        assert_eq!(letters(&steps), format!("M{}", "C".repeat(spans.len())));
        for (step, (a, b)) in steps[1..].iter().zip(spans) {
            for (i, q) in step.points.iter().enumerate() {
                let exact = spline.eval(a + (b - a) * i as f64 / 64.0);
                assert!(q.dist(exact) < 1e-6, "{q:?} {exact:?}");
            }
        }
    }
}

/// A whole circle of radius `r` as a rational quadratic spline of four quarters.
fn nurbs_circle(r: f64) -> Spline {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let control = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0)];
    let mut s = Spline::from_control(control.iter().map(|&(x, y)| Vec2::new(x * r, y * r)).collect(), 2);
    s.knots = [0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 4].map(f64::from).to_vec();
    s.weights = vec![1.0, h, 1.0, h, 1.0, h, 1.0, h, 1.0];
    s.closed = true;
    s
}

#[test]
fn a_rational_spline_stays_within_a_hundredth_of_a_millimetre_at_true_size() {
    // Inches, where the drawing's own tolerance is coarser than 0.01 mm.
    let mm = 25.4;
    let r = 40.0;
    let mut d = Drawing::new_imperial();
    add(&mut d, EntityKind::Spline(nurbs_circle(r)));
    let (bytes, _) = cadcraft_io::write_framed_noted_with_svg(
        &d,
        "a.svg",
        Some(window(Vec2::ZERO)),
        svg::SvgOptions { true_size: Some(mm), ..Default::default() },
    )
    .unwrap();
    let out = String::from_utf8(bytes).unwrap();
    let paths = stroked(&out);
    assert_eq!(paths.len(), 1, "{out}");
    let steps = steps(paths[0]);
    let letters = letters(&steps);
    assert!(letters.starts_with("MC") && letters.ends_with("CZ") && letters.len() <= 80, "{letters}");
    for q in all(&steps) {
        let q = Vec2::new(q.x - 100.0, 100.0 - q.y);
        assert!((q.len() - r).abs() <= 0.01 / mm, "{q:?}");
    }
}

#[test]
fn a_spline_of_degree_five_is_followed_closely() {
    let spline = Spline::from_control(control(), 5);
    let mut d = Drawing::new_metric();
    add(&mut d, EntityKind::Spline(spline.clone()));
    let steps = written(&d, Vec2::ZERO);
    let (lo, hi) = spline.domain();
    let exact: Vec<Vec2> = (0..=4000).map(|i| spline.eval(lo + (hi - lo) * f64::from(i) / 4000.0)).collect();
    assert!(steps.len() < 60, "{}", letters(&steps));
    for q in all(&steps) {
        let off = exact
            .windows(2)
            .map(|w| {
                let e = w[1] - w[0];
                let t = if e.dot(e) > 0.0 { ((q - w[0]).dot(e) / e.dot(e)).clamp(0.0, 1.0) } else { 0.0 };
                q.dist(w[0] + e * t)
            })
            .fold(f64::INFINITY, f64::min);
        assert!(off <= 0.002, "{q:?} {off}");
    }
}

#[test]
fn a_closed_spline_closes_its_path() {
    let fit = [(-40.0, 0.0), (0.0, 30.0), (40.0, 0.0), (0.0, -30.0)].map(|(x, y)| Vec2::new(x, y));
    let mut d = Drawing::new_metric();
    add(&mut d, EntityKind::Spline(Spline::from_fit_points_closed(&fit)));
    let steps = written(&d, Vec2::ZERO);
    let l = letters(&steps);
    assert!(l.starts_with("MC") && l.ends_with("CZ"), "{l}");
}

#[test]
fn dashes_of_a_circle_are_arcs_of_it() {
    let mut d = Drawing::new_metric();
    d.linetypes.push(Linetype::simple("DASHED", "", &[20.0, -10.0]));
    d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Common::default() }, circle(Vec2::ZERO, 40.0)).unwrap();
    let out = svg::export_window(&d, &Space::Model, Some(window(Vec2::ZERO)));
    let paths = stroked(&out);
    assert!(paths.len() >= 4, "{out}");
    let mut length = 0.0;
    for path in paths {
        assert_eq!(commands(path), "MA");
        let points = steps(path).pop().unwrap().points;
        for q in &points {
            assert!((Vec2::new(q.x - 100.0, 100.0 - q.y).len() - 40.0).abs() < 1e-6);
        }
        length += points.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    }
    // Two thirds of the circle are inked, and the dashes keep the length the points give them.
    let circumference = TAU * 40.0;
    assert!(length > 0.55 * circumference && length < 0.8 * circumference, "{length}");
}

/// A sheet with one viewport 80 across and 80 high, at `1 : 1`, looking at the origin.
fn sheet(radius: f64) -> String {
    let mut d = Drawing::new_metric();
    add(&mut d, circle(Vec2::ZERO, radius));
    let layout = Space::Paper(d.layouts[0].name.clone());
    let vp = Viewport {
        center: Vec3::new(100.0, 100.0, 0.0),
        width: 80.0,
        height: 80.0,
        view_center: Vec2::ZERO,
        view_height: 80.0,
        id: 2,
        on: true,
        ..Viewport::default()
    };
    d.add(&layout, Common::default(), EntityKind::Viewport(vp)).unwrap();
    svg::export(&d, &layout)
}

#[test]
fn a_sheet_keeps_the_arcs_a_viewport_shows_whole() {
    let whole = sheet(30.0);
    assert!(stroked(&whole).iter().any(|p| commands(p) == "MAAZ"), "{whole}");
    // Cut by the viewport's edge, the circle goes out as the points that are left.
    let cut = sheet(48.0);
    assert!(stroked(&cut).is_empty() && cut.contains("<polyline"), "{cut}");
}

/// Export at one millimetre per unit and read the file back.
fn round_trip(kind: EntityKind) -> (Vec<EntityKind>, Vec2) {
    let mut d = Drawing::new_metric();
    add(&mut d, kind);
    // A line whose start says where the reader put the drawing.
    add(&mut d, EntityKind::Line(Line { a: Vec3::new(-100.0, -100.0, 0.0), b: Vec3::new(-99.0, -100.0, 0.0) }));
    // Without the page background, which would come back as a square of its own.
    let options = svg::SvgOptions { true_size: Some(1.0), background: svg::SvgBackground::Transparent };
    let (bytes, _) = cadcraft_io::write_framed_noted_with_svg(&d, "a.svg", Some(window(Vec2::ZERO)), options).unwrap();
    let back = cadcraft_io::read(&bytes, "a.svg").unwrap();
    let mut kinds: Vec<EntityKind> = back.model.iter().map(|e| e.kind.clone()).collect();
    let marker = kinds
        .iter()
        .position(|k| matches!(k, EntityKind::LwPolyline(p) if p.vertices.len() == 2 && p.vertices[0].p.dist(p.vertices[1].p) < 1.5))
        .unwrap();
    let EntityKind::LwPolyline(line) = kinds.remove(marker) else { unreachable!() };
    let offset = line.vertices[0].p - Vec2::new(-100.0, -100.0);
    (kinds, offset)
}

#[test]
fn a_circle_and_an_arc_come_back_as_arcs() {
    let center = Vec2::new(3.0, 4.0);
    let arc = EntityKind::Arc(Arc { center: Vec3::new(3.0, 4.0, 0.0), radius: 40.0, start: 0.4, end: 2.4 });
    for (kind, vertices) in [(circle(center, 40.0), 3), (arc, 2)] {
        let (kinds, offset) = round_trip(kind);
        let [EntityKind::LwPolyline(p)] = kinds.as_slice() else { panic!("{kinds:?}") };
        assert!(p.vertices.len() <= vertices, "{p:?}");
        let segments = p.vertices.windows(2);
        for w in segments {
            let sweep = 4.0 * w[0].bulge.atan();
            assert!(sweep.abs() > 0.1, "a straight side: {p:?}");
            let (a, b) = (w[0].p - offset, w[1].p - offset);
            let found = a.mid(b) + (b - a).perp() * (0.5 / (sweep / 2.0).tan());
            assert!(found.dist(center) < 1e-5 && (a.dist(center) - 40.0).abs() < 1e-5, "{found:?} {a:?}");
        }
    }
}

#[test]
fn a_spline_comes_back_as_the_same_spline() {
    // One cubic; a chain is checked in `a_cornered_spline_opens_again_as_the_same_shape`.
    let spline = Spline::from_control(control()[..4].to_vec(), 3);
    let (kinds, offset) = round_trip(EntityKind::Spline(spline.clone()));
    let [EntityKind::Spline(back)] = kinds.as_slice() else { panic!("{kinds:?}") };
    let sample = |s: &Spline, n: usize| {
        let (lo, hi) = s.domain();
        (0..=n).map(|i| s.eval(lo + (hi - lo) * i as f64 / n as f64)).collect::<Vec<_>>()
    };
    let exact = sample(&spline, 4000);
    for q in sample(back, 400) {
        let near = exact.iter().map(|e| e.dist(q - offset)).fold(f64::INFINITY, f64::min);
        assert!(near < 0.2, "{q:?} {near}");
    }
    // Sample by sample along each span, the two are the same curve.
    let mut knots = spline.knots.clone();
    knots.dedup();
    for (k, w) in knots.windows(2).enumerate() {
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let a = spline.eval(w[0] + (w[1] - w[0]) * t);
            let b = back.eval(k as f64 + t) - offset;
            assert!(a.dist(b) < 1e-5, "span {k}: {a:?} {b:?}");
        }
    }
}

/// Five cubics joined by triple knots, two of them a few hundredths of a millimetre long and with
/// control points on top of each other, back to where the first began.
fn tiny_pieces() -> (Spline, Vec<[Vec2; 4]>) {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let pieces = vec![
        [p(0.0, 0.0), p(0.0, 0.0), p(20.0, 40.0), p(50.0, 40.0)],
        [p(50.0, 40.0), p(50.008, 40.0), p(50.022, 39.999), p(50.03, 39.998)],
        [p(50.03, 39.998), p(70.0, 37.0), p(90.0, 20.0), p(90.0, 0.0)],
        [p(90.0, 0.0), p(90.0, 0.0), p(89.98, -0.01), p(89.98, -0.01)],
        [p(89.98, -0.01), p(60.0, -30.0), p(20.0, -30.0), p(0.0, 0.0)],
    ];
    let mut control = vec![pieces[0][0]];
    control.extend(pieces.iter().flat_map(|c| c[1..].to_vec()));
    let mut s = Spline::from_control(control, 3);
    s.knots = [0, 0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 5, 5].map(f64::from).to_vec();
    s.closed = true;
    (s, pieces)
}

#[test]
fn bezier_pieces_are_written_as_they_are_however_small() {
    let (spline, pieces) = tiny_pieces();
    let mut d = Drawing::new_metric();
    add(&mut d, EntityKind::Spline(spline));
    for true_size in [None, Some(1.0)] {
        let options = svg::SvgOptions { true_size, ..Default::default() };
        let (bytes, _) = cadcraft_io::write_framed_noted_with_svg(&d, "a.svg", Some(window(Vec2::ZERO)), options).unwrap();
        let out = String::from_utf8(bytes).unwrap();
        let paths = stroked(&out);
        assert_eq!(paths.len(), 1, "{out}");
        let steps = steps(paths[0]);
        assert_eq!(letters(&steps), "MCCCCCZ");
        for (step, c) in steps[1..].iter().zip(&pieces) {
            for (i, q) in step.points.iter().enumerate() {
                let q = Vec2::new(q.x - 100.0, 100.0 - q.y);
                assert!(q.dist(bezier(*c, i as f64 / 64.0)) < 1e-6, "{true_size:?} {q:?}");
            }
        }
    }
}

/// Each half of a circle is half a turn, where rounded ends would move the centre a viewer finds.
#[test]
fn the_halves_of_a_far_circle_keep_their_centre() {
    for center in [Vec2::new(500_000_000.123_456_7, -300_000_000.765_432_1), Vec2::new(4_500_000_000.31, 0.77)] {
        let radius = 1000.0 / 3.0;
        let mut d = Drawing::new_metric();
        add(&mut d, circle(center, radius));
        let steps = written(&d, center);
        assert_eq!(letters(&steps), "MAAZ");
        for q in all(&steps) {
            assert!((q.dist(center) - radius).abs() <= 1e-4, "{center:?}: {}", q.dist(center) - radius);
        }
    }
}

/// An arc a hair off half a turn keeps its centre: a viewer can't find it from such ends.
#[test]
fn an_arc_near_half_a_turn_keeps_its_centre() {
    let (center, radius) = (Vec2::new(7.0, -3.0), 1.0e6);
    // The last but one is near a full turn, so each of its halves is near half a turn.
    let cases = [(PI - 5.0e-7, "MAA"), (PI + 5.0e-7, "MAA"), (PI - 0.05, "MAA"), (2.0 * PI - 1.0e-6, "MAAAA"), (PI, "MA")];
    for (sweep, expected) in cases {
        let mut d = Drawing::new_metric();
        add(&mut d, EntityKind::Arc(Arc { center: Vec3::new(center.x, center.y, 0.0), radius, start: 0.0, end: sweep }));
        let steps = written(&d, center);
        for q in all(&steps) {
            assert!((q.dist(center) - radius).abs() <= 1e-3, "sweep {sweep}: {}", q.dist(center) - radius);
        }
        assert_eq!(letters(&steps), expected, "sweep {sweep}");
    }
}

#[test]
fn an_arc_that_is_flat_within_the_tolerance_stays_points() {
    let mut d = Drawing::new_metric();
    // Ten millimetres of a circle a thousand kilometres in radius.
    add(&mut d, EntityKind::Arc(Arc { center: Vec3::new(0.0, -1.0e9, 0.0), radius: 1.0e9, start: PI / 2.0, end: PI / 2.0 + 1.0e-8 }));
    let out = svg::export_window(&d, &Space::Model, Some(window(Vec2::ZERO)));
    assert!(stroked(&out).is_empty() && out.contains("<polyline"), "{out}");
}

/// Half of a very flat ellipse, far out, with its ends on the short axis: radii shortened by one
/// amount would be scaled back to another shape.
#[test]
fn half_a_flat_far_ellipse_keeps_its_shape() {
    let center = Vec2::new(1.0e9, 0.0);
    let mut d = Drawing::new_metric();
    let kind =
        Ellipse { center: Vec3::new(center.x, center.y, 0.0), major: Vec3::new(100.0, 0.0, 0.0), ratio: 1.0e-4, start: PI / 2.0, end: 1.5 * PI };
    add(&mut d, EntityKind::Ellipse(kind));
    let steps = written(&d, center);
    assert_eq!(letters(&steps), "MA");
    let far = all(&steps).iter().map(|q| center.x - q.x).fold(0.0, f64::max);
    assert!((far - 100.0).abs() <= 1e-3, "reaches {far}");
}

/// Two cubic spans with a corner between them come back from the written path as that shape.
#[test]
fn a_cornered_spline_opens_again_as_the_same_shape() {
    let v = Vec2::new;
    let control = vec![v(0.0, 0.0), v(0.0, 0.0), v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(10.0, 10.0), v(10.0, 10.0)];
    let mut spline = Spline::from_control(control, 3);
    spline.knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    let mut d = Drawing::new_metric();
    add(&mut d, EntityKind::Spline(spline.clone()));
    let w = window(Vec2::ZERO);
    let out = svg::export_window(&d, &Space::Model, Some(w));
    let paths = stroked(&out);
    assert_eq!(paths.len(), 1, "{out}");
    let page =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="{}"/></svg>"#, paths[0]);
    let back = cadcraft_io::read(page.as_bytes(), "a.svg").unwrap();
    let read: Vec<&Spline> = back.model.iter().filter_map(|e| if let EntityKind::Spline(s) = &e.kind { Some(s) } else { None }).collect();
    assert_eq!(read.len(), 1, "{out}");
    let (lo, hi) = read[0].domain();
    for i in 0..=40 {
        let t = f64::from(i) / 40.0;
        let (wanted, found) = (spline.eval(2.0 * t), read[0].eval(lo + (hi - lo) * t) + w.min);
        assert!(found.dist(wanted) < 1e-2, "at {t}: {found:?}, not {wanted:?} in {out}");
    }
}
