//! Wide polylines are drawn with their linetype: each dash a filled piece of the band (issue #293).

use cadcraft_doc::{Common, Drawing, EntityKind, LwPolyline, Space, library};
use cadcraft_geom::{PolyVertex, Vec2};
use cadcraft_render::{Kind, Options, build};

/// A 0.2-wide polyline through `xs` (on y = 0) with linetype `lt` (DASHED: 0.5 on, 0.25 off).
fn drawing(xs: &[f64], lt: &str, plinegen: bool) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
    let p = LwPolyline {
        vertices: xs.iter().map(|&x| PolyVertex::new(Vec2::new(x, 0.0))).collect(),
        closed: false,
        const_width: 0.2,
        elevation: 0.0,
        plinegen,
    };
    d.add(&Space::Model, Common { linetype: lt.into(), ..Default::default() }, EntityKind::LwPolyline(p)).unwrap();
    d
}

/// Filled triangles of the drawing.
fn tris(d: &Drawing) -> Vec<Vec2> {
    let l = build(d, &Space::Model, &Options::default());
    l.prims.iter().filter(|p| p.kind == Kind::Tris).flat_map(|p| l.points(p).to_vec()).collect()
}

fn area(t: &[Vec2]) -> f64 {
    t.chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).sum()
}

#[test]
fn wide_polyline_dashes_are_filled_bands() {
    let full = tris(&drawing(&[0.0, 3.0], "Continuous", false));
    assert!((area(&full) - 0.6).abs() < 1e-9);
    // 3.0 long = four 0.5 dashes with 0.25 gaps between.
    let dashed = tris(&drawing(&[0.0, 3.0], "DASHED", false));
    assert!((area(&dashed) - 0.4).abs() < 1e-9, "{}", area(&dashed));
    assert!(dashed.iter().all(|q| !(q.x > 0.5 + 1e-9 && q.x < 0.75 - 1e-9)), "the first gap is empty");
    assert!(dashed.iter().all(|q| (q.y.abs() - 0.1).abs() < 1e-9), "dashes keep the full width");
}

#[test]
fn a_band_more_than_50000_periods_long_keeps_its_dashes_without_a_level_of_detail() {
    // 50,001 DASHED periods: two thirds of the band is dashes (0.5 of each 0.75, the end ones
    // halves), as a plot or export draws it; a display build, with a level of detail, draws it
    // whole (#1069).
    let len = 50_001.0 * 0.75;
    let d = drawing(&[0.0, len], "DASHED", false);
    let dashed = area(&tris(&d));
    assert!((dashed - 0.2 * len * 2.0 / 3.0).abs() < 1e-4, "{dashed}");
    let l = build(&d, &Space::Model, &Options { min_dash: 1e-6, ..Default::default() });
    let whole = area(&l.prims.iter().filter(|p| p.kind == Kind::Tris).flat_map(|p| l.points(p).to_vec()).collect::<Vec<_>>());
    assert!((whole - 0.2 * len).abs() < 1e-4, "{whole}");
}

#[test]
fn a_closed_plinegen_band_is_stretched_around_as_a_thin_one_is() {
    // A closed 10.5 square is 42 around: 56 DASHED periods laid from its second vertex, 10.5 along
    // (a whole number of periods), so the first side has dashes at 0-0.5, 0.75-1.25…; laid as an
    // open run they would be centred, at 0-0.25, 0.5-1.0….
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
    let p = LwPolyline {
        vertices: [(0.0, 0.0), (10.5, 0.0), (10.5, 10.5), (0.0, 10.5)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec(),
        closed: true,
        const_width: 0.2,
        elevation: 0.0,
        plinegen: true,
    };
    d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, EntityKind::LwPolyline(p)).unwrap();
    let t = tris(&d);
    let on_first_side = |x: f64| t.iter().any(|q| (q.x - x).abs() < 1e-9 && q.y.abs() <= 0.1 + 1e-9);
    assert!(on_first_side(0.75) && on_first_side(1.25) && !on_first_side(1.0), "{t:?}");

    // With fill off the outline of each dash of the band is drawn, laid out the same way.
    d.header.set_i64("FILLMODE", 0);
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().all(|p| p.kind != Kind::Tris), "not filled");
    let pts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).flat_map(|p| l.points(p).iter().copied()).collect();
    let corner = |x: f64| pts.iter().any(|q| (q.x - x).abs() < 1e-9 && (q.y.abs() - 0.1).abs() < 1e-9);
    assert!(corner(0.75) && corner(1.25) && !corner(1.0) && !corner(0.25), "{pts:?}");
}

#[test]
fn a_closed_plinegen_run_is_anchored_at_its_second_vertex_after_an_arc() {
    // The first segment is an arc (bulge 0.5): the pattern is measured along the run as drawn, so
    // a dash starts right at the second vertex, without width and with fill off alike.
    for width in [0.0, 0.2] {
        let mut d = Drawing::new_imperial();
        d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
        d.header.set_i64("FILLMODE", 0);
        let mut vertices: Vec<PolyVertex> =
            [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        if let Some(v) = vertices.first_mut() {
            v.bulge = 0.5;
        }
        let p = LwPolyline { vertices, closed: true, const_width: width, elevation: 0.0, plinegen: true };
        d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, EntityKind::LwPolyline(p)).unwrap();
        let l = build(&d, &Space::Model, &Options::default());
        let starts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).filter_map(|p| l.points(p).first().copied()).collect();
        if width > 0.0 {
            // Fill off: the outline of each dash of the band, whose corners are half the width
            // to either side of where the dash starts.
            let pts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).flat_map(|p| l.points(p).iter().copied()).collect();
            assert!(pts.iter().any(|q| q.y.abs() < 1e-9 && ((q.x - 10.0).abs() - width / 2.0).abs() < 1e-9), "{width}: {pts:?}");
        } else {
            assert!(starts.iter().any(|q| q.dist(Vec2::new(10.0, 0.0)) < 1e-9), "{width}: {starts:?}");
        }
    }
}

#[test]
fn a_closed_plinegen_run_whose_first_two_vertices_coincide_is_anchored_at_them() {
    // The zero-length first segment is left out of the drawn run, but the second vertex is still
    // where the run starts: the 40-unit square is stretched to 53 DASHED periods from there, so
    // dashes start at 0 and 40/53 (not 10 + k * 40/53, from the next vertex). Without width, with
    // fill off, and with fill on (the band's centre line) alike.
    for (width, fill) in [(0.0, 0), (0.2, 0), (0.2, 1)] {
        let mut d = Drawing::new_imperial();
        d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
        d.header.set_i64("FILLMODE", fill);
        let vertices: Vec<PolyVertex> =
            [(0.0, 0.0), (0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let p = LwPolyline { vertices, closed: true, const_width: width, elevation: 0.0, plinegen: true };
        d.add(&Space::Model, Common { linetype: "DASHED".into(), ..Default::default() }, EntityKind::LwPolyline(p)).unwrap();
        let l = build(&d, &Space::Model, &Options { min_dash: 1e-6, ..Default::default() });
        let starts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).filter_map(|p| l.points(p).first().copied()).collect();
        // A band with fill off is drawn as the outline of each dash: its corners lie half the
        // width off the run, where the dash starts.
        let pts: Vec<Vec2> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).flat_map(|p| l.points(p).iter().copied()).collect();
        for x in [0.0, 40.0 / 53.0] {
            if width > 0.0 && fill == 0 {
                assert!(pts.iter().any(|q| (q.x - x).abs() < 1e-9 && (q.y.abs() - width / 2.0).abs() < 1e-9), "{width} {fill} {x}: {pts:?}");
            } else {
                assert!(starts.iter().any(|q| q.dist(Vec2::new(x, 0.0)) < 1e-9), "{width} {fill} {x}: {starts:?}");
            }
        }
    }
}

#[test]
fn plinegen_runs_the_pattern_along_the_whole_polyline() {
    // Two 0.6 segments: per segment each is shorter than the 0.75 pattern, so drawn continuous;
    // along the whole 1.2 the centred pattern gives 0.475 + 0.475.
    let per_segment = area(&tris(&drawing(&[0.0, 0.6, 1.2], "DASHED", false)));
    let whole = area(&tris(&drawing(&[0.0, 0.6, 1.2], "DASHED", true)));
    assert!((per_segment - 0.24).abs() < 1e-9, "{per_segment}");
    assert!((whole - 0.19).abs() < 1e-9, "{whole}");
}

#[test]
fn with_fill_off_a_wide_polyline_draws_the_outline_of_its_band() {
    // FILLMODE 0 draws a wide polyline in outline: both sides of the band and its ends, not the
    // centre line. With fill on the band is filled.
    let mut d = Drawing::new_imperial();
    let p = LwPolyline {
        vertices: [(0.0, 0.0), (10.0, 0.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec(),
        closed: false,
        const_width: 2.0,
        elevation: 0.0,
        plinegen: false,
    };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    assert!(!tris(&d).is_empty(), "filled with fill on");
    d.header.set_i64("FILLMODE", 0);
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().all(|p| p.kind == Kind::Polyline), "outlines only");
    let pts: Vec<Vec2> = l.prims.iter().flat_map(|p| l.points(p).iter().copied()).collect();
    // Points on both sides of the band, and none on the centre line between the ends.
    assert!(pts.iter().any(|q| q.y > 0.5) && pts.iter().any(|q| q.y < -0.5), "{pts:?}");
    assert!(!pts.iter().any(|q| q.y.abs() < 1e-9 && q.x > 1e-9 && q.x < 10.0 - 1e-9), "{pts:?}");
    // A build without fills (what picking uses) keeps the centre line.
    let l = build(&d, &Space::Model, &Options { fill: false, ..Default::default() });
    let pts: Vec<Vec2> = l.prims.iter().flat_map(|p| l.points(p).iter().copied()).collect();
    assert!(!pts.is_empty() && pts.iter().all(|q| q.y.abs() < 1e-9), "{pts:?}");
}

/// The polylines a 1-wide polyline through `v` draws with fill off (DASHED with `dashed`).
fn fill_off_lines(v: &[(f64, f64)], closed: bool, dashed: bool) -> Vec<Vec<Vec2>> {
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
    d.header.set_i64("FILLMODE", 0);
    let p = LwPolyline {
        vertices: v.iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect(),
        closed,
        const_width: 1.0,
        elevation: 0.0,
        plinegen: false,
    };
    let lt = if dashed { "DASHED" } else { "Continuous" };
    d.add(&Space::Model, Common { linetype: lt.into(), ..Default::default() }, EntityKind::LwPolyline(p)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).to_vec()).collect()
}

/// The distance from `q` to the centre line through `v`.
fn off_centre(v: &[(f64, f64)], closed: bool, q: Vec2) -> f64 {
    let pts: Vec<Vec2> = v.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let n = if closed { pts.len() } else { pts.len() - 1 };
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            // Across a segment, not past its ends (an open band's end is its edge).
            let t = (q - a).dot(b - a) / (b - a).dot(b - a);
            if t > 1e-9 && t < 1.0 - 1e-9 { q.dist(a.lerp(b, t)) } else { f64::INFINITY }
        })
        .fold(f64::INFINITY, f64::min)
}

/// No vertex of the outline, and no point halfway along one of its edges, lies inside the band
/// (nearer the centre line than half its width): no edges of overlapping pieces are drawn.
fn on_the_band_edge(name: &str, v: &[(f64, f64)], closed: bool, lines: &[Vec<Vec2>]) {
    for l in lines {
        for w in l.windows(2) {
            for q in [w[0], w[0].lerp(w[1], 0.5)] {
                assert!(off_centre(v, closed, q) > 0.5 - 1e-6, "{name}: {q:?} is inside the band: {lines:?}");
            }
        }
    }
}

fn perimeter(lines: &[Vec<Vec2>]) -> f64 {
    lines.iter().flat_map(|l| l.windows(2).map(|w| w[0].dist(w[1]))).sum()
}

#[test]
fn with_fill_off_a_band_s_corners_and_crossings_draw_its_outer_edge_only() {
    // An L: one loop, mitred outside and meeting inside, 10.5 + 10.5 + 1 + 9.5 + 9.5 + 1 around.
    let l = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
    let lines = fill_off_lines(&l, false, false);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!((perimeter(&lines) - 42.0).abs() < 1e-9, "{}: {lines:?}", perimeter(&lines));
    on_the_band_edge("L", &l, false, &lines);

    // A sharp turn back (bevelled past the miter limit): still one loop.
    let sharp = [(0.0, 0.0), (10.0, 0.0), (0.0, 1.0)];
    let lines = fill_off_lines(&sharp, false, false);
    assert_eq!(lines.len(), 1, "{lines:?}");
    on_the_band_edge("sharp", &sharp, false, &lines);

    // A closed square: the outer and the inner edge, 44 and 36 around.
    let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let lines = fill_off_lines(&square, true, false);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!((perimeter(&lines) - 80.0).abs() < 1e-9, "{}: {lines:?}", perimeter(&lines));
    on_the_band_edge("square", &square, true, &lines);

    // A band crossing itself: the outline of the union, around the outside and around the hole it
    // encloses, with no edge drawn across the crossing.
    let cross = [(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (5.0, 5.0), (5.0, -5.0)];
    let lines = fill_off_lines(&cross, false, false);
    assert_eq!(lines.len(), 2, "{lines:?}");
    on_the_band_edge("cross", &cross, false, &lines);
    let hole = lines.iter().any(|l| {
        let b = cadcraft_geom::Bounds2::from_points(l.iter().copied());
        b.min.dist(Vec2::new(5.5, 0.5)) < 1e-9 && b.max.dist(Vec2::new(9.5, 4.5)) < 1e-9
    });
    assert!(hole, "{lines:?}");

    // Dashed, the pattern restarting at the corner: the last dash before it (9.625 to 10 along x)
    // and the first after it (0 to 0.375 along y) overlap, and are outlined as one, 4 around, with
    // neither's edges inside the other.
    let lines = fill_off_lines(&l, false, true);
    let at_corner: Vec<Vec<Vec2>> = lines.iter().filter(|l| l.iter().any(|q| q.dist(Vec2::new(10.5, 0.0)) < 1e-9)).cloned().collect();
    assert_eq!(at_corner.len(), 1, "{lines:?}");
    assert!((perimeter(&at_corner) - 4.0).abs() < 1e-9, "{}: {at_corner:?}", perimeter(&at_corner));
}

#[test]
fn with_fill_off_long_and_curved_bands_are_one_loop_per_edge() {
    // A 5000-vertex zigzag, far from the origin at its far end: one loop, no slivers where the
    // inner edges of each corner cross.
    let zigzag: Vec<(f64, f64)> = (0..5000).map(|i| (f64::from(i), if i % 2 == 0 { 0.0 } else { 3.0 })).collect();
    let lines = fill_off_lines(&zigzag, false, false);
    assert_eq!(lines.len(), 1, "{}", lines.len());
    // A closed circle of two half-circle arcs, 1000 across and 5 wide: the outer and inner edge,
    // nothing between them where the arcs' bands and corner wedges meet.
    let mut d = Drawing::new_imperial();
    d.header.set_i64("FILLMODE", 0);
    let mut vertices: Vec<PolyVertex> = [(0.0, 0.0), (1000.0, 0.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    for v in &mut vertices {
        v.bulge = 1.0;
    }
    let p = LwPolyline { vertices, closed: true, const_width: 5.0, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let lines: Vec<Vec<Vec2>> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).to_vec()).collect();
    assert_eq!(lines.len(), 2, "{}", lines.len());
    let centre = Vec2::new(500.0, 0.0);
    let off = lines.iter().flatten().map(|q| (q.dist(centre) - 502.5).abs().min((q.dist(centre) - 497.5).abs())).fold(0.0, f64::max);
    assert!(off < 0.01, "every outline point is on the inner or outer edge: {off}");
}

#[test]
fn with_fill_off_a_narrow_band_far_from_the_origin_keeps_both_sides() {
    // A 0.2-wide vertical band at x = 1e9: its two sides are 0.2 apart, far more than the
    // rounding there, so they stay two edges of one outline (not merged into nothing, which
    // drew the centre line instead), as the same band at the origin does.
    for x0 in [0.0, 1e9] {
        let mut d = Drawing::new_imperial();
        d.header.set_i64("FILLMODE", 0);
        let vertices: Vec<PolyVertex> = [(x0, 0.0), (x0, 10.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let p = LwPolyline { vertices, closed: false, const_width: 0.2, elevation: 0.0, plinegen: false };
        d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
        let l = build(&d, &Space::Model, &Options::default());
        let lines: Vec<Vec<Vec2>> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).to_vec()).collect();
        assert_eq!(lines.len(), 1, "{x0}: {lines:?}");
        let pts: Vec<Vec2> = lines.iter().flatten().copied().collect();
        assert!(pts.iter().any(|q| q.x > x0 + 0.05) && pts.iter().any(|q| q.x < x0 - 0.05), "{x0}: both sides: {pts:?}");
        assert!((perimeter(&lines) - 20.4).abs() < 1e-5, "{x0}: {}: {lines:?}", perimeter(&lines));
    }
}

#[test]
fn with_fill_off_a_long_narrow_band_keeps_both_sides() {
    // A 0.2-wide band 1e9 long (vertical and diagonal): its aspect ratio is 5e9, so a tolerance
    // tied to the region's largest extent (~1) would merge its two sides and cancel its winding.
    // Both sides stay distinct in one closed outline.
    for (p1, expected_perim, check_sides) in [
        ((0.0, 1e9), 2e9 + 0.4, true),
        ((1e9, 1e9), 2.0 * (2.0f64.sqrt() * 1e9) + 0.4, false),
    ] {
        let mut d = Drawing::new_imperial();
        d.header.set_i64("FILLMODE", 0);
        let vertices: Vec<PolyVertex> = [(0.0, 0.0), p1].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let p = LwPolyline { vertices, closed: false, const_width: 0.2, elevation: 0.0, plinegen: false };
        d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
        let l = build(&d, &Space::Model, &Options::default());
        let lines: Vec<Vec<Vec2>> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).to_vec()).collect();
        assert_eq!(lines.len(), 1, "{p1:?}: {lines:?}");
        if check_sides {
            let pts: Vec<Vec2> = lines.iter().flatten().copied().collect();
            assert!(pts.iter().any(|q| q.x > 0.05) && pts.iter().any(|q| q.x < -0.05), "{p1:?}: both sides: {pts:?}");
        }
        assert!((perimeter(&lines) - expected_perim).abs() < 1e-3, "{p1:?}: {} vs {expected_perim}", perimeter(&lines));
    }
}

#[test]
fn with_fill_off_many_overlapping_bands_stop_within_work_budget() {
    // 20,001 collinear vertices alternating across 1e6 produce ~80,000 edges whose non-zero union
    // collapses to one interval per slab (few output points) while visiting hundreds of millions
    // of active edges without an independent work cap. The cap stops the union pass and falls back.
    let mut d = Drawing::new_imperial();
    d.header.set_i64("FILLMODE", 0);
    let vertices: Vec<PolyVertex> = (0..20_001)
        .map(|k| PolyVertex::new(Vec2::new(0.0, if k % 2 == 0 { f64::from(k) } else { 1_000_000.0 + f64::from(k) })))
        .collect();
    let p = LwPolyline { vertices, closed: false, const_width: 1.0, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    assert!(l.prims.iter().any(|p| p.kind == Kind::Polyline));
}

#[test]
fn with_fill_off_a_segment_without_width_still_draws_its_centre_line() {
    // 2 wide from (0, 0), narrowing to nothing at (10, 0); no width on to (20, 0).
    let mut d = Drawing::new_imperial();
    d.header.set_i64("FILLMODE", 0);
    let mut vertices: Vec<PolyVertex> = [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
    vertices[0].start_width = 2.0;
    let p = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    let l = build(&d, &Space::Model, &Options::default());
    let lines: Vec<Vec<Vec2>> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).to_vec()).collect();
    let thin = lines.iter().any(|l| l.iter().any(|q| q.dist(Vec2::new(10.0, 0.0)) < 1e-9) && l.iter().any(|q| q.dist(Vec2::new(20.0, 0.0)) < 1e-9));
    assert!(thin, "the second segment is drawn: {lines:?}");
    let band = lines.iter().any(|l| l.iter().any(|q| q.dist(Vec2::new(0.0, 1.0)) < 1e-9));
    assert!(band, "the first segment's band is outlined: {lines:?}");
}
