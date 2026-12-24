//! Hatch drawing: island detection styles, background colour, two-colour gradients and
//! pattern definitions kept from a file (issues #289, #290).

use cadcraft_color::{Color, Rgb, aci_rgb};
use cadcraft_doc::library::PatternLine;
use cadcraft_doc::{Common, Drawing, EntityKind, Gradient, Hatch, HatchLoop, HatchOpenLoop, Layer, Space};
use cadcraft_geom::{Bounds2, PolyVertex, Vec2};
use cadcraft_render::{DisplayList, Kind, Options, build};

fn square(lo: f64, hi: f64) -> HatchLoop {
    let v = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)].into_iter().map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
    HatchLoop { vertices: v, outer: lo == 0.0, boundary_flags: None, open: false, sources: Vec::new() }
}

fn hatch(pattern: &str, loops: Vec<HatchLoop>) -> Hatch {
    Hatch {
        pattern: pattern.into(),
        solid: pattern == "SOLID",
        loops,
        scale: 1.0,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
        open_loops: Vec::new(),
    }
}

/// Square 0..10 with the island 2..8 and the island-in-an-island 4..6.
fn nested(pattern: &str, style: u8) -> Hatch {
    Hatch { style, ..hatch(pattern, vec![square(0.0, 10.0), square(2.0, 8.0), square(4.0, 6.0)]) }
}

fn draw(h: Hatch, layer: &str) -> DisplayList {
    let mut d = Drawing::new_imperial();
    d.layers.push(Layer { color: Color::Index(1), ..Layer::new("RED") });
    let common = Common { layer: layer.into(), ..Common::default() };
    d.add(&Space::Model, common, EntityKind::Hatch(h)).expect("add");
    build(&d, &Space::Model, &Options::default())
}

fn tri_area(l: &DisplayList, color: Option<Rgb>) -> f64 {
    l.prims
        .iter()
        .filter(|p| p.kind == Kind::Tris && color.is_none_or(|c| p.color == c))
        .flat_map(|p| l.points(p).chunks(3))
        .map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs())
        .sum()
}

/// Mid points of the pattern line runs.
fn line_mids(l: &DisplayList) -> Vec<Vec2> {
    l.prims.iter().filter(|p| p.kind == Kind::Polyline).filter_map(|p| Some(l.points(p).first()?.mid(*l.points(p).last()?))).collect()
}

#[test]
fn island_detection_styles() {
    // Normal: odd parity (100 - 36 + 4); outer: the innermost island stays empty; ignore: all.
    for (style, area) in [(0, 68.0), (1, 64.0), (2, 100.0)] {
        let a = tri_area(&draw(nested("SOLID", style), "0"), None);
        assert!((a - area).abs() < 1e-6, "style {style}: {a}");
    }
    let inside = |p: &Vec2, lo: f64, hi: f64| p.x > lo && p.x < hi && p.y > lo && p.y < hi;
    let island = |p: &Vec2| inside(p, 2.0, 8.0) && !inside(p, 4.0, 6.0);
    let normal = line_mids(&draw(nested("ANSI31", 0), "0"));
    assert!(!normal.iter().any(island) && normal.iter().any(|p| inside(p, 4.0, 6.0)));
    let outer = line_mids(&draw(nested("ANSI31", 1), "0"));
    assert!(!outer.is_empty() && !outer.iter().any(|p| inside(p, 2.0, 8.0)), "outer hatches only the outer band");
    let ignore = line_mids(&draw(nested("ANSI31", 2), "0"));
    assert!(ignore.iter().any(island) && ignore.iter().any(|p| inside(p, 4.0, 6.0)));
}

#[test]
fn pattern_background_is_filled_under_the_lines() {
    let plain = draw(nested("ANSI31", 0), "0");
    assert!(plain.prims.iter().all(|p| p.kind != Kind::Tris));
    let l = draw(Hatch { background: Some(Color::Index(3)), ..nested("ANSI31", 0) }, "0");
    assert!((tri_area(&l, Some(aci_rgb(3))) - 68.0).abs() < 1e-6);
    // The fill comes first so the pattern lines draw over it.
    assert_eq!(l.prims.first().map(|p| p.kind), Some(Kind::Tris));
    assert!(l.prims.iter().any(|p| p.kind == Kind::Polyline));
}

fn gradient(name: &str, angle: f64, color1: Color) -> Hatch {
    let g = Gradient { name: name.into(), color1, color2: Color::Index(3), angle, centered: true };
    Hatch { gradient: Some(g), ..hatch("SOLID", vec![square(0.0, 10.0)]) }
}

/// Mean position of the triangles drawn in `c` (the base fill has the middle colour).
fn centre_of(l: &DisplayList, c: Rgb) -> Option<Vec2> {
    let pts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Tris && p.color == c).flat_map(|p| l.points(p).iter().copied()).collect();
    (!pts.is_empty()).then(|| pts.iter().fold(Vec2::ZERO, |a, p| a + *p) * (1.0 / pts.len() as f64))
}

#[test]
fn linear_gradient_blends_from_the_layer_colour_to_colour_2() {
    let (red, green) = (aci_rgb(1), aci_rgb(3));
    let l = draw(gradient("LINEAR", 0.0, Color::ByLayer), "RED");
    assert!(!l.prims.iter().any(|p| p.color == Rgb(255, 255, 255)), "ByLayer colour 1 is the layer's red, not white");
    let (a, b) = (centre_of(&l, red).expect("red end"), centre_of(&l, green).expect("green end"));
    assert!(a.x < 1.0 && b.x > 9.0, "{a:?} {b:?}");
    assert!(l.prims.iter().filter(|p| p.kind == Kind::Tris).count() > 20, "blended in steps");
    // Base fill plus the steps cover the square twice.
    assert!((tri_area(&l, None) - 200.0).abs() < 1e-6);
    // 90°: the blend runs bottom to top.
    let l = draw(gradient("LINEAR", std::f64::consts::FRAC_PI_2, Color::ByLayer), "RED");
    let (a, b) = (centre_of(&l, red).expect("red end"), centre_of(&l, green).expect("green end"));
    assert!(a.y < 1.0 && b.y > 9.0, "{a:?} {b:?}");
}

#[test]
fn one_colour_gradient_is_one_plain_fill() {
    // Both ends green: one fill, not a base fill plus up to 64 steps of small triangles (a drawing
    // with thousands of such hatches spent the plot's point budget and lost the objects after them).
    let l = draw(gradient("LINEAR", 0.0, Color::Index(3)), "0");
    let fills: Vec<_> = l.prims.iter().filter(|p| p.kind == Kind::Tris).collect();
    assert_eq!(fills.len(), 1, "one fill primitive");
    assert!(fills.iter().all(|p| p.color == aci_rgb(3)));
    assert!((tri_area(&l, None) - 100.0).abs() < 1e-6);
    assert!(l.tris.len() <= 6, "the square's own two triangles: {}", l.tris.len());
}

/// Mean position of the gradient step closest in colour to `c` (the first fill is the base).
fn nearest_step(l: &DisplayList, c: Rgb) -> Vec2 {
    let d = |x: Rgb| (i32::from(x.0) - i32::from(c.0)).abs() + (i32::from(x.1) - i32::from(c.1)).abs() + (i32::from(x.2) - i32::from(c.2)).abs();
    let best = l.prims.iter().skip(1).filter(|p| p.kind == Kind::Tris).min_by_key(|p| d(p.color)).expect("steps");
    centre_of(l, best.color).expect("step")
}

#[test]
fn radial_and_inverted_gradients() {
    let (blue, green) = (aci_rgb(5), aci_rgb(3));
    let c = Vec2::new(5.0, 5.0);
    let l = draw(gradient("SPHERICAL", 0.0, Color::Index(5)), "0");
    assert!(nearest_step(&l, green).dist(c) < 0.5);
    let corners: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Tris && p.color == blue).flat_map(|p| l.points(p).iter().copied()).collect();
    assert!(!corners.is_empty() && corners.iter().all(|p| p.dist(c) > 4.5), "colour 1 only in the corners: {corners:?}");
    let l = draw(gradient("INVSPHERICAL", 0.0, Color::Index(5)), "0");
    assert!(nearest_step(&l, blue).dist(c) < 0.5);
    let l = draw(gradient("CYLINDER", 0.0, Color::Index(5)), "0");
    assert!((nearest_step(&l, green).x - 5.0).abs() < 0.5);
    let l = draw(gradient("HEMISPHERICAL", 0.0, Color::Index(5)), "0");
    assert!((nearest_step(&l, green) - Vec2::new(5.0, 0.0)).len() < 0.5);
    // Shifted: the highlight moves off the centre.
    let mut h = gradient("SPHERICAL", 0.0, Color::Index(5));
    if let Some(g) = h.gradient.as_mut() {
        g.centered = false;
    }
    assert!(nearest_step(&draw(h, "0"), green).dist(c) > 1.0);
}

#[test]
fn hostile_gradients_stay_bounded() {
    let mut h = gradient("NOSUCHGRADIENT", f64::NAN, Color::ByBlock);
    h.loops.push(square(-1e300, 1e300));
    let l = draw(h, "0");
    assert!(l.prims.len() <= 65);
    let l = draw(Hatch { style: 200, ..gradient("CURVED", 1e308, Color::Index(5)) }, "0");
    assert!(l.prims.len() <= 65 && l.tris.len() <= 3 * 200_000 + 6);
}

#[test]
fn pattern_lines_from_a_file_are_drawn_for_unknown_names() {
    // A grid: horizontal and vertical lines one unit apart.
    let fam = |angle| PatternLine { angle, origin: (0.0, 0.0), delta: (0.0, 1.0), dashes: vec![] };
    let h = Hatch { pattern_lines: vec![fam(0.0), fam(90.0)], ..hatch("MYGRID", vec![square(0.5, 9.5)]) };
    let l = draw(h, "0");
    let runs: Vec<&[Vec2]> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p)).collect();
    assert_eq!(runs.len(), 18);
    assert!(runs.iter().all(|r| { r.len() == 2 && ((r[0].x - r[1].x).abs() < 1e-9 || (r[0].y - r[1].y).abs() < 1e-9) }));
    // Without a definition an unknown name still falls back to ANSI31 (diagonal lines).
    let l = draw(hatch("MYGRID", vec![square(0.5, 9.5)]), "0");
    let p = l.prims.iter().find(|p| p.kind == Kind::Polyline).map(|p| l.points(p)).expect("lines");
    assert!(((p[1] - p[0]).angle().to_degrees().rem_euclid(180.0) - 45.0).abs() < 1e-6);
}

#[test]
fn pattern_swatches_stay_in_their_square_and_show_a_few_repeats() {
    for p in cadcraft_doc::library::standard_patterns() {
        let runs = cadcraft_render::pattern_swatch(&p.lines, 1.0);
        if p.lines.is_empty() {
            assert!(runs.is_empty(), "{}", p.name);
            continue;
        }
        assert!(runs.len() >= 3, "{} has {} runs", p.name, runs.len());
        assert!(runs.len() <= 4000, "{} has {} runs", p.name, runs.len());
        for v in runs.iter().flatten() {
            assert!((-1e-9..=1.0 + 1e-9).contains(&v.x) && (-1e-9..=1.0 + 1e-9).contains(&v.y), "{} at {v:?}", p.name);
        }
    }
    assert!(cadcraft_render::pattern_swatch(&[], 1.0).is_empty());
}

#[test]
fn brick_joints_are_drawn_once_half_a_brick_apart_course_to_course() {
    let l = draw(hatch("BRICK", vec![square(0.0, 2.0)]), "0");
    // Vertical joints: (x, course) for every vertical segment, rounded.
    let mut joints: Vec<(i64, i64)> = l
        .prims
        .iter()
        .filter(|p| p.kind == Kind::Polyline)
        .filter_map(|p| match l.points(p) {
            [a, b] if (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() > 1e-9 => {
                Some(((a.x * 1000.0).round() as i64, ((a.y + b.y) / 2.0 / 0.25).floor() as i64))
            }
            _ => None,
        })
        .collect();
    let n = joints.len();
    joints.sort_unstable();
    joints.dedup();
    assert_eq!(joints.len(), n, "a joint drawn twice");
    // Within a course joints are a brick (0.5) apart; the next course is offset half a brick.
    let xs = |course: i64| joints.iter().filter(|j| j.1 == course).map(|j| j.0).collect::<Vec<_>>();
    for course in 0..4 {
        let x = xs(course);
        assert!(x.len() >= 3, "course {course}: {x:?}");
        assert!(x.windows(2).all(|w| w[1] - w[0] == 500), "course {course}: {x:?}");
        let next = xs(course + 1);
        assert!(next.iter().all(|nx| (nx - x[0]).rem_euclid(500) == 250), "courses {course}/{}: {x:?} {next:?}", course + 1);
    }
}

/// A pattern with a huge number of tiny dashes makes a swatch of a few thousand runs, stopping
/// there; and many scanlines over a many-edged boundary are charged to the hatch's work allowance.
#[test]
fn compact_patterns_stop_at_the_swatch_limits() {
    let lines = vec![PatternLine { angle: 0.0, origin: (0.0, 0.0), delta: (0.0, 1.0), dashes: vec![1e-6, -1e-6] }];
    let started = std::time::Instant::now();
    let runs = cadcraft_render::pattern_swatch(&lines, 1.0);
    assert!(!runs.is_empty() && runs.len() <= 4000, "{}", runs.len());
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

/// A loop through `at`, stored as open (group 73 = 0) or closed.
fn path(at: &[(f64, f64)], open: bool) -> HatchLoop {
    let vertices = at.iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
    HatchLoop { vertices, outer: true, boundary_flags: None, open, sources: Vec::new() }
}

/// An edge path stored as not closed (group 92 bit 32) of straight `edges`.
fn edge_path(edges: &[[(f64, f64); 2]]) -> HatchOpenLoop {
    let edges = edges.iter().map(|e| e.iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect()).collect();
    HatchOpenLoop { edges, polyline: None, boundary_flags: 33, sources: Vec::new() }
}

/// A path stored as not closed (group 73 = 0) has no closing side, so solid and gradient fills
/// leave it out: alone, beside a closed path or as an island. One whose last point repeats its
/// first is filled as a closed path is; an edge path (group 92 bit 32) never is.
#[test]
fn a_path_stored_as_open_is_not_filled() {
    let gradient = Gradient { name: "LINEAR".into(), color1: Color::Index(1), color2: Color::Index(5), angle: 0.0, centered: false };
    let corners = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
    let repeated = [&corners[..], &corners[..1]].concat();
    let chain = edge_path(&[[corners[0], corners[1]], [corners[1], corners[2]], [corners[2], corners[3]], [corners[3], corners[0]]]);
    for gradient in [None, Some(gradient)] {
        let area = |loops: Vec<HatchLoop>, open_loops: Vec<HatchOpenLoop>| {
            tri_area(&draw(Hatch { gradient: gradient.clone(), open_loops, ..hatch("SOLID", loops) }, "0"), None)
        };
        let near = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-6, "{what}, gradient {}: {a}, not {b}", gradient.is_some());
        let closed = |l: HatchLoop| area(vec![l], vec![]);
        assert!(closed(path(&corners, false)) > 35.0, "a closed path is filled");
        near(closed(path(&corners, true)), 0.0, "alone");
        near(area(vec![square(20.0, 22.0), path(&corners, true)], vec![]), closed(square(20.0, 22.0)), "beside a closed path");
        near(area(vec![square(0.0, 10.0), path(&corners, true)], vec![]), closed(square(0.0, 10.0)), "as an island");
        near(closed(path(&repeated, true)), closed(path(&corners, false)), "first point repeated");
        near(area(vec![], vec![chain.clone()]), 0.0, "edge path");
    }
}

/// Pattern lines run between the stored sides of all the paths, with no side added to an open one.
/// Crossings pair up in order; of an odd number the middle one is left out.
#[test]
fn pattern_lines_run_between_the_stored_sides_of_open_paths() {
    // The runs of a pattern with one line in reach, at `angle` degrees and `at` from the origin.
    let runs = |loops: &[HatchLoop], open_loops: &[HatchOpenLoop], angle: f64, at: f64, opts: &Options| -> Vec<(f64, f64)> {
        let origin = if angle == 0.0 { (0.0, at) } else { (at, 0.0) };
        let pattern_lines = vec![PatternLine { angle, origin, delta: (0.0, 1000.0), dashes: vec![] }];
        let mut d = Drawing::new_imperial();
        let h = Hatch { pattern_lines, open_loops: open_loops.to_vec(), ..hatch("ONE", loops.to_vec()) };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).expect("add");
        let l = build(&d, &Space::Model, opts);
        assert!(l.prims.iter().all(|p| p.kind == Kind::Polyline), "nothing is filled");
        let along = |p: &Vec2| if angle == 0.0 { p.x } else { p.y };
        let mut out: Vec<(f64, f64)> = l.prims.iter().filter_map(|p| Some((along(l.points(p).first()?), along(l.points(p).last()?)))).collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    };
    // A zigzag between y = 0 and y = 6 through the x positions given.
    let zigzag = |xs: &[f64]| -> Vec<(f64, f64)> { xs.iter().enumerate().map(|(i, x)| (*x, if i % 2 == 0 { 0.0 } else { 6.0 })).collect() };
    let corner = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0)];
    let around = [(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    let beside = [(20.0, -1.0), (24.0, -1.0), (24.0, 9.0), (20.0, 9.0)];
    let twelfth = 1.0 / 12.0;
    type Case<'a> = (&'a str, Vec<(f64, f64)>, Option<&'a [(f64, f64)]>, f64, f64, Vec<(f64, f64)>);
    let cases: Vec<Case> = vec![
        ("one crossing", corner.clone(), None, 0.0, 0.25, vec![]),
        ("first point repeated", [&corner[..], &corner[..1]].concat(), None, 0.0, 0.25, vec![(1.0 / 3.0, 8.0)]),
        ("two sides facing", vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)], None, 90.0, 0.25, vec![(0.0, 6.0)]),
        ("three", zigzag(&[0.0, 2.0, 4.0, 6.0]), None, 0.0, 0.25, vec![(twelfth, 4.0 + twelfth)]),
        ("four", zigzag(&[0.0, 1.0, 3.0, 6.0, 8.0]), None, 0.0, 0.25, vec![(twelfth / 2.0, 3.0 - twelfth), (3.125, 8.0 - twelfth)]),
        ("five", zigzag(&[0.0, 1.0, 3.0, 6.0, 8.0, 12.0]), None, 0.0, 5.25, vec![(0.875, 1.25), (6.25, 11.5)]),
        (
            "seven",
            zigzag(&[0.0, 1.0, 3.0, 6.0, 8.0, 12.0, 15.0, 17.0]),
            None,
            0.0,
            0.25,
            vec![(twelfth / 2.0, 3.0 - twelfth), (3.125, 8.0 + 2.0 * twelfth), (14.875, 15.0 + twelfth)],
        ),
        ("inside a closed path", corner.clone(), Some(&around), 0.0, 0.25, vec![(-1.0, 9.0)]),
        ("beside a closed path", corner, Some(&beside), 0.0, 0.25, vec![(8.0, 24.0)]),
    ];
    let same =
        |a: &[(f64, f64)], b: &[(f64, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
    for (name, mut at, closed, angle, line, want) in cases {
        for order in ["as given", "reversed"] {
            let loops: Vec<HatchLoop> = std::iter::once(path(&at, true)).chain(closed.map(|c| path(c, false))).collect();
            let mut got = runs(&loops, &[], angle, line, &Options::default());
            got.iter_mut().filter(|r| r.0 > r.1).for_each(|r| *r = (r.1, r.0));
            assert!(same(&got, &want), "{name}, {order}: {got:?}, not {want:?}");
            at.reverse();
        }
    }
    // The edges of an edge path count the same way, on screen too: they are inside its box, and
    // lines too close to tell apart don't turn into a fill.
    let edges = edge_path(&[0.0, 3.0, 6.0].map(|x| [(x, 0.0), (x, 5.0)]));
    let screen = Options { view: Some(Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(7.0, 6.0))), min_dash: 5000.0, ..Options::default() };
    for opts in [Options::default(), screen] {
        let got = runs(&[], std::slice::from_ref(&edges), 0.0, 0.25, &opts);
        assert!(same(&got, &[(0.0, 6.0)]), "edge path: {got:?}");
    }
    let mut d = Drawing::new_imperial();
    let h = Hatch { open_loops: vec![edges], ..hatch("ANSI31", vec![]) };
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).expect("add");
    let b = cadcraft_doc::entity_bounds(&d, d.model.iter().next().expect("hatch"), 0);
    assert!(b.min.near(Vec2::ZERO, 1e-9) && b.max.near(Vec2::new(6.0, 5.0), 1e-9), "{b:?}");
}

/// An open path's area counts in the extents a plot or export is sized and centred by, as other
/// programs count it: frame (0,0)-(10,10) and an open path at (100,100)-(110,110).
#[test]
fn a_path_stored_as_open_still_counts_in_the_plotted_extents() {
    for pattern in ["SOLID", "ANSI31"] {
        let mut d = Drawing::new_imperial();
        for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 10.0)), ((10.0, 10.0), (0.0, 10.0)), ((0.0, 10.0), (0.0, 0.0))] {
            let line = cadcraft_doc::Line { a: Vec2::new(a.0, a.1).to3(0.0), b: Vec2::new(b.0, b.1).to3(0.0) };
            d.add(&Space::Model, Common::default(), EntityKind::Line(line)).expect("add");
        }
        let far = HatchLoop { open: true, outer: true, ..square(100.0, 110.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(pattern, vec![far]))).expect("add");
        let l = build(&d, &Space::Model, &Options::default());
        assert!(l.prims.iter().all(|p| p.kind != Kind::Tris), "{pattern}: painted");
        assert!(l.bounds.min.near(Vec2::ZERO, 1e-9) && l.bounds.max.near(Vec2::new(110.0, 110.0), 1e-9), "{pattern}: {:?}", l.bounds);
    }
}

/// Rows far closer than a pixel, more than are ever swept, between the sides of an open path: there
/// is no boundary to fill in their place, so on screen some of them are drawn, spread over the
/// whole height. Beside a closed path too, and with the pattern's rows starting far away.
#[test]
fn a_very_dense_pattern_between_open_sides_is_thinned_not_dropped() {
    let cup = path(&[(0.0, 1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)], true);
    let beside = path(&[(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)], false);
    let view = Bounds2::new(Vec2::ZERO, Vec2::new(1.0, 1.0));
    for (name, loops, origin, view, pixel) in [
        ("in view", vec![cup.clone()], 0.0, Some(view), 0.001),
        ("no view", vec![cup.clone()], 0.0, None, 0.001),
        ("beside a closed path", vec![cup.clone(), beside], 0.0, Some(view), 0.001),
        ("rows from far away", vec![cup.clone()], -1234.5, Some(view), 0.001),
        ("smaller than a pixel", vec![cup.clone()], -1234.5, None, 7.0),
        // Not too many to sweep, but still several to a pixel.
        ("ten rows to a pixel", vec![cup], 0.0, Some(view), 0.0011),
    ] {
        let spacing = if name == "ten rows to a pixel" { 1.1e-4 } else { 1e-6 };
        let pattern_lines = vec![PatternLine { angle: 0.0, origin: (0.0, origin), delta: (0.0, spacing), dashes: vec![] }];
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(Hatch { pattern_lines, ..hatch("DENSE", loops) })).expect("add");
        let l = build(&d, &Space::Model, &Options { view, min_dash: 2.0 * pixel, ..Options::default() });
        assert!(l.prims.iter().all(|p| p.kind == Kind::Polyline), "{name}: nothing is filled");
        let ys: Vec<f64> = l.prims.iter().filter_map(|p| Some(l.points(p).first()?.y)).collect();
        if pixel > 1.0 {
            assert_eq!(ys.len(), 1, "{name}");
            continue;
        }
        assert!((500..=1100).contains(&ys.len()), "{name}: {} rows", ys.len());
        let (lo, hi) = ys.iter().fold((f64::MAX, f64::MIN), |(lo, hi), y| (lo.min(*y), hi.max(*y)));
        assert!(lo < 0.01 && hi > 0.99, "{name}: rows from {lo} to {hi}");
    }
}

/// Rows closer than a pixel whose dashes are far apart don't run together: between open sides too,
/// each dash is drawn.
#[test]
fn a_sparse_pattern_between_open_sides_keeps_its_dashes() {
    let cup = path(&[(0.0, 1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)], true);
    let dashes = |min_dash: f64| {
        let line = PatternLine { angle: 0.0, origin: (0.0, 0.0005), delta: (0.0101, 0.001), dashes: vec![0.01, -0.99] };
        let mut d = Drawing::new_imperial();
        let h = Hatch { pattern_lines: vec![line], ..hatch("SPARSE", vec![cup.clone()]) };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).expect("add");
        build(&d, &Space::Model, &Options { min_dash, ..Options::default() }).prims.len()
    };
    let all = dashes(0.0);
    assert!(all >= 900, "{all}");
    assert_eq!(dashes(2.0 * 0.01), all, "on screen, ten rows to a pixel");
}
