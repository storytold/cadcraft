use super::*;
use cadcraft_geom::Vec3;

fn lin(p1: (f64, f64), p2: (f64, f64), on: (f64, f64), rot: f64) -> Dimension {
    Dimension {
        kind: DimKind::Linear { rotation: rot },
        defpt: Vec3::new(on.0, on.1, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::new(p1.0, p1.1, 0.0),
        p14: Vec3::new(p2.0, p2.1, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    }
}

fn st_with(f: impl Fn(&mut DimStyle)) -> DimStyle {
    let mut s = DimStyle::default();
    f(&mut s);
    s
}

fn bbox(pts: &[Vec<Vec2>]) -> cadcraft_geom::Bounds2 {
    cadcraft_geom::Bounds2::from_points(pts.iter().flatten().copied())
}

#[test]
fn horizontal_measures_dx() {
    let g = dimension_geometry(&lin((0.0, 0.0), (10.0, 3.0), (0.0, 5.0), 0.0), &DimStyle::default(), 1.0);
    assert_eq!(g.value, "10.0000");
    assert_eq!(g.measurement, 10.0);
    assert!(!g.text.is_empty());
    assert_eq!(g.fills.len(), 2);
    assert_eq!(g.lines_of(LineRole::Ext).count(), 2);
}

#[test]
fn a_negative_dimlfac_scales_paper_space_text_only() {
    let d = lin((0.0, 0.0), (10.0, 3.0), (0.0, 5.0), 0.0);
    let negative = st_with(|s| s.linear_factor = -2.0);
    let font = DimText { width_factor: 1.0, ..Default::default() };
    let plain = dimension_geometry(&d, &DimStyle::default(), 1.0).value;
    let doubled = dimension_geometry(&d, &st_with(|s| s.linear_factor = 2.0), 1.0).value;
    assert_eq!(dimension_geometry(&d, &negative, 1.0).value, plain, "model space: the measurement unscaled");
    assert_eq!(dimension_geometry_in(&d, &negative, 1.0, &font, true).value, doubled, "paper space: times the absolute factor");
}

#[test]
fn vertical_measures_dy() {
    let g = dimension_geometry(&lin((0.0, 0.0), (10.0, 3.0), (15.0, 0.0), std::f64::consts::FRAC_PI_2), &DimStyle::default(), 1.0);
    assert_eq!(g.value, "3.0000");
    assert!((g.measurement - 3.0).abs() < 1e-12, "{}", g.measurement);
}

/// #1055: `\X` in the text puts what follows below the dimension line, on the other side of
/// it from the rest, at the same distance; the measured value is the part above.
#[test]
fn text_after_backslash_x_goes_below_the_line() {
    for (d, on) in [
        (lin((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), 0.0), Vec2::new(5.0, 3.0)),
        (lin((0.0, 0.0), (0.0, 10.0), (4.0, 5.0), std::f64::consts::FRAC_PI_2), Vec2::new(4.0, 5.0)),
    ] {
        let mut d = d;
        d.text = "30 MIN.\\X50 MAX.".into();
        for tad in [0, 1] {
            let st = st_with(|s| s.text_above = tad);
            let g = dimension_geometry(&d, &st, 1.0);
            assert_eq!(g.value, "30 MIN.", "tad {tad}");
            let (below, at) = g.below.clone().expect("a part below the line");
            assert_eq!(below, "50 MAX.");
            let n = Vec2::from_angle(g.text_angle).perp();
            let (above_side, below_side) = ((g.text_pos - on).dot(n), (at - on).dot(n));
            assert!(above_side > 0.0 && below_side < 0.0, "opposite sides of the line (tad {tad}): {above_side} {below_side}");
            assert!((above_side + below_side).abs() < 1e-9, "same distance: {above_side} {below_side}");
        }
    }
    // Text moved far off the line with DIMTMOVE 1's leader: the part below still goes just under
    // the dimension line, not along the leader nor as far below as the text is above.
    let mut moved = lin((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), 0.0);
    moved.text = "30 MIN.\\X50 MAX.".into();
    moved.user_text_pos = true;
    moved.text_mid = Vec3::new(5.0, 30.0, 0.0);
    let g = dimension_geometry(&moved, &st_with(|s| s.text_move = 1), 1.0);
    assert!(g.text_leader.is_some(), "a leader to the moved text");
    let (_, at) = g.below.clone().expect("a part below the line");
    assert!(at.y < 3.0 && at.y > 2.5 && (at.x - 5.0).abs() < 1e-6, "{at:?}");
    // Without `\X` nothing goes below.
    assert!(dimension_geometry(&lin((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), 0.0), &DimStyle::default(), 1.0).below.is_none());
}

/// The boxes of the two parts of horizontal `\X` text, above and below, from what is drawn.
fn text_rows(g: &DimGeometry) -> [cadcraft_geom::Bounds2; 2] {
    let (_, below) = g.below.clone().expect("a part below the line");
    assert!(g.text_angle.abs() < 1e-9 && !g.text.is_empty(), "horizontal strokes");
    let (lower, upper): (Vec<_>, Vec<_>) = g.text.iter().cloned().partition(|s| (s[0].y - below.y).abs() < (s[0].y - g.text_pos.y).abs());
    [bbox(&upper), bbox(&lower)]
}

/// Whether a dimension line piece runs into the box.
fn line_enters(g: &DimGeometry, b: &cadcraft_geom::Bounds2) -> bool {
    let inside = |p: Vec2| p.x > b.min.x && p.x < b.max.x && p.y > b.min.y && p.y < b.max.y;
    g.lines_of(LineRole::Dim).flat_map(|l| l.windows(2)).any(|w| (0..=2000).any(|i| inside(w[0] + (w[1] - w[0]) * (f64::from(i) / 2000.0))))
}

#[test]
fn placed_number_breaks_the_line_at_the_number() {
    let horizontal = lin((0.0, 0.0), (32.0, 0.0), (16.0, 4.0), 0.0);
    let slope = Dimension { kind: DimKind::Aligned, ..lin((0.0, 0.0), (24.0, 18.0), (-3.0, 4.0), 0.0) };
    for (mut d, at) in [(horizontal, (9.0, 4.0)), (slope, (5.0, 10.0))] {
        d.user_text_pos = true;
        d.text_mid = Vec3::new(at.0, at.1, 0.0);
        let g = dimension_geometry(&d, &st_with(|s| s.text_inside_horizontal = true), 1.0);
        let ink = bbox(&g.text);
        assert!(!line_enters(&g, &ink), "line crosses digits at {at:?}");
        let (a, b) = g.dim_axis.unwrap();
        let u = (b - a).normalized();
        // The line still runs up to both sides of the label, including the unused midpoint.
        for point in [a.mid(g.text_pos), a.mid(b), g.text_pos.mid(b)] {
            assert!(
                g.lines_of(LineRole::Dim).flat_map(|l| l.windows(2)).any(|w| { (w[0] - point).dot(u) * (w[1] - point).dot(u) <= 0.0 }),
                "missing line at {point:?}"
            );
        }
    }
}

#[test]
fn placed_number_clear_of_the_line_leaves_it_whole() {
    for above in [0, 1] {
        let st = st_with(|s| s.text_above = above);
        let mut d = lin((0.0, 0.0), (32.0, 0.0), (16.0, 4.0), 0.0);
        d.user_text_pos = true;
        d.text_mid = Vec3::new(9.0, 6.0, 0.0);
        if above == 1 {
            st.follow_text(&mut d, 1.0);
        }
        let g = dimension_geometry(&d, &st, 1.0);
        assert!(bbox(&g.text).min.y > d.defpt.y);
        assert!(g.lines_of(LineRole::Dim).any(|l| l.iter().any(|p| p.x < d.text_mid.x) && l.iter().any(|p| p.x > d.text_mid.x)));
    }
}

#[test]
fn placed_number_on_axis_respects_above_line_style() {
    // The anchor can still be on the axis when a style changes after placement.
    for (end, normal) in [((80.0, 0.0), Vec2::Y), ((64.0, 48.0), Vec2::new(-0.6, 0.8))] {
        let mut d = lin((0.0, 0.0), end, (0.0, 0.0), 0.0);
        if end.1 != 0.0 {
            d.kind = DimKind::Aligned;
        }
        let axis = Vec2::new(end.0, end.1).normalized();
        let st = DimStyle::iso25();
        let auto = dimension_geometry(&d, &st, 1.0);
        assert!(auto.text_pos.dot(normal) > 0.0);
        for distance in [40.0, 20.0] {
            d.user_text_pos = true;
            d.text_mid = Vec3::new(axis.x * distance, axis.y * distance, 0.0);
            let g = dimension_geometry(&d, &st, 1.0);
            assert!((g.text_pos.dot(axis) - distance).abs() < 1e-8);
            assert!(!g.text.is_empty() && g.text.iter().flatten().all(|p| p.dot(normal) > 0.0), "digits at {:?}", g.text_pos);
            assert!((g.text_pos - auto.text_pos).dot(normal).abs() < 1e-8);
            for drawing in [&auto, &g] {
                assert!(drawing.lines_of(LineRole::Dim).any(|l| l[0].dot(axis) < distance && l.last().unwrap().dot(axis) > distance));
            }
        }
    }
}

#[test]
fn placed_number_already_above_the_line_is_not_lifted_twice() {
    let mut d = lin((0.0, 0.0), (80.0, 0.0), (40.0, 10.0), 0.0);
    d.user_text_pos = true;
    d.text_mid = Vec3::new(20.0, 16.0, 0.0);
    let st = DimStyle::iso25();
    for follow in [false, true] {
        if follow {
            st.follow_text(&mut d, 1.0);
        }
        let g = dimension_geometry(&d, &st, 1.0);
        assert_eq!(g.text_pos, d.text_mid.xy());
        assert!(bbox(&g.text).min.y > d.defpt.y);
    }
}

fn placed_at(y: f64, text: &str) -> Dimension {
    Dimension { user_text_pos: true, text_mid: Vec3::new(20.0, y, 0.0), text: text.into(), ..lin((0.0, 0.0), (80.0, 0.0), (40.0, 10.0), 0.0) }
}

fn runs_under(g: &DimGeometry, x: f64) -> bool {
    g.lines_of(LineRole::Dim).flat_map(|l| l.windows(2)).any(|w| (w[0].x - x) * (w[1].x - x) < 0.0)
}

#[test]
fn placed_number_on_coincident_feet_ignores_ticks() {
    let d = zero_projection();
    let st = DimStyle { tick_size: 2.0, dim_line_extend: 0.0, ..DimStyle::iso25() };
    let g = dimension_geometry(&d, &st, 1.0);
    assert_eq!(g.lines_of(LineRole::Dim).count(), 2);
    assert_eq!(g.text_pos, d.text_mid.xy());
}

fn zero_projection() -> Dimension {
    Dimension { user_text_pos: true, text_mid: Vec3::new(0.5, 20.0, 0.0), text: "0".into(), ..lin((0.0, 0.0), (0.0, 10.0), (0.0, 20.0), 0.0) }
}

#[test]
fn placed_number_on_coincident_feet_clears_arrow_stubs() {
    let d = zero_projection();
    for text_above in [0, 1] {
        let g = dimension_geometry(&d, &DimStyle { text_above, ..DimStyle::iso25() }, 1.0);
        assert!(!line_enters(&g, &bbox(&g.text)));
        assert!(runs_under(&g, -4.0) && runs_under(&g, 4.0));
        assert_eq!(g.text_pos.x, d.text_mid.x);
        assert_eq!(g.text_pos.y > d.defpt.y, text_above == 1);
    }
}

// The right arrow stub spans x = 0.3 to 0.66 at y = 10.
fn short_dimension(text: &str, x: f64, y: f64) -> (Dimension, DimStyle) {
    let d = Dimension { user_text_pos: true, text_mid: Vec3::new(x, y, 0.0), text: text.into(), ..lin((0.0, 0.0), (0.3, 0.0), (0.0, 10.0), 0.0) };
    let st = DimStyle { arrow_size: 0.18, force_line_inside: false, suppress_dim1: true, text_above: 0, ..DimStyle::iso25() };
    (d, st)
}

fn short_zero(x: f64, font: TextFont, text_fill: u8) -> DimGeometry {
    let (d, mut st) = short_dimension("0", x, 10.0);
    st.text_fill = text_fill;
    dimension_geometry_with(&d, &st, 1.0, &DimText { font, ..Default::default() })
}

#[test]
fn placed_number_clears_a_stub_along_a_stroke_but_leaves_a_parallel_one_alone() {
    // The bar of the 7, its second stroke, is half the height above its centre.
    let (mut d, mut st) = short_dimension("7", 0.7, 10.0 - 2.5 / 2.0);
    st.text_fill = 1;
    let masked = dimension_geometry(&d, &st, 1.0);
    let stub = masked.lines_of(LineRole::Dim).next().unwrap();
    let bar = cadcraft_geom::Line::new(masked.text[1][0], masked.text[1][1]);
    assert!(stub.iter().all(|p| bar.dist(*p) < 1e-9));
    st.text_fill = 0;
    assert!(dimension_geometry(&d, &st, 1.0).lines_of(LineRole::Dim).next().is_none());
    d.text_mid.y += 0.001;
    assert!(runs_under(&dimension_geometry(&d, &st, 1.0), 0.5));
}

#[test]
fn placed_number_clears_ink_inside_a_duplicated_contour() {
    let (d, st) = short_dimension("●", 0.48, 10.0);
    let font = DimText { font: TextFont::resolve(crate::tests::fixture_font()), ..Default::default() };
    let g = dimension_geometry_with(&d, &st, 1.0, &font);
    assert_eq!(g.text_glyphs[0].len(), 2);
    assert!(g.lines_of(LineRole::Dim).next().is_none());
}

#[test]
fn placed_number_clears_only_the_drawn_parts_of_an_outlined_zero() {
    use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, TextStyle};
    let mut doc = Drawing::new_metric();
    let (mut d, mut st) = short_dimension("0", -0.85, 10.0);
    d.style = "Stub".into();
    st.name = d.style.clone();
    st.text_style = "Ring".into();
    doc.text_styles.push(TextStyle { name: st.text_style.clone(), font: crate::tests::fixture_font().into(), ..Default::default() });
    doc.dim_styles.push(st);
    let is_stub = |a: Vec2, b: Vec2| a.dist(Vec2::new(0.3, 10.0)) < 1e-9 && b.dist(Vec2::new(0.66, 10.0)) < 1e-9;
    let draws_stub = |doc: &Drawing, d: &Dimension, fill| {
        let entity = Entity::new(Handle(1), EntityKind::Dimension(d.clone()));
        let list = crate::build_entities_in_viewport(doc, [&entity], &crate::Options { fill, ..Default::default() }, &[]);
        list.prims.iter().any(|p| matches!(list.points(p), [a, b] if is_stub(*a, *b)))
    };
    assert!(!draws_stub(&doc, &d, true));
    assert!(draws_stub(&doc, &d, false));
    doc.header.set_i64("TEXTFILL", 0);
    assert!(draws_stub(&doc, &d, true));
    assert!(runs_under(&crate::dimension_in(&doc, &d), 0.5));
    // A saved block will be drawn with filled text on reopen.
    let block = crate::dim_block_entities(&doc, &d, "0", false);
    assert!(!block.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if is_stub(l.a.xy(), l.b.xy()))));
    // Move the outline itself across the stub.
    d.text_mid.x = -0.4;
    assert!(!draws_stub(&doc, &d, true));
    // TEXTFILL leaves the background enabled. A no-fill preview removes it.
    d.overrides.insert("textFill".into(), 1.into());
    assert!(draws_stub(&doc, &d, true));
    assert!(!draws_stub(&doc, &d, false));
}

#[test]
fn placed_number_clears_a_stub_inside_filled_ink_unless_masked() {
    let font = TextFont::resolve(crate::tests::fixture_font());
    let masked = short_zero(-0.85, font.clone(), 1);
    let stub = masked.lines_of(LineRole::Dim).next().unwrap();
    assert!(!masked.text_fill.is_empty());
    let zero = &masked.text_glyphs[0];
    assert_eq!(zero.len(), 2);
    for p in stub {
        assert!(cadcraft_geom::point_in_polygon(&zero[0], *p));
        assert!(!cadcraft_geom::point_in_polygon(&zero[1], *p));
    }
    let visible = short_zero(-0.85, font, 0);
    assert!(visible.lines_of(LineRole::Dim).next().is_none());
}

#[test]
fn placed_number_keeps_a_stub_in_the_hole_of_a_truetype_zero() {
    let g = short_zero(0.48, TextFont::resolve(crate::tests::fixture_font()), 0);
    assert_eq!(g.text_glyphs[0].len(), 2);
    assert!(runs_under(&g, 0.31) && runs_under(&g, 0.65));
}

#[test]
fn placed_number_keeps_a_stub_inside_a_stroke_font_zero() {
    let g = short_zero(0.48, TextFont::Stroke, 0);
    assert!(g.text_glyphs.is_empty());
    assert!(line_enters(&g, &bbox(&g.text)));
    assert!(runs_under(&g, 0.31) && runs_under(&g, 0.65));
}

#[test]
fn placed_number_with_a_background_keeps_its_position_and_line() {
    let d = placed_at(10.0, "");
    for text_fill in [1, 2] {
        let g = dimension_geometry(&d, &DimStyle { text_fill, ..DimStyle::iso25() }, 1.0);
        assert!(!g.text_fill.is_empty());
        assert_eq!(g.text_pos, d.text_mid.xy());
        assert!(runs_under(&g, 20.0));
    }
}

#[test]
fn placed_number_over_a_missing_piece_of_line_stays_put() {
    let mut d = placed_at(10.0, "");
    let st = DimStyle::iso25();
    let half = dimension_geometry(&d, &DimStyle { suppress_dim1: true, ..st.clone() }, 1.0);
    assert_eq!(half.text_pos, d.text_mid.xy());
    d.marks.breaks.push(cadcraft_doc::DimBreak { at: d.text_mid, size: 12.0, ..Default::default() });
    assert_eq!(dimension_geometry(&d, &st, 1.0).text_pos, d.text_mid.xy());
}

#[test]
fn placed_number_between_paragraphs_needs_neither_lift_nor_gap() {
    let d = placed_at(10.0, r"<>\P25");
    for text_above in [0, 1] {
        let g = dimension_geometry(&d, &DimStyle { text_above, ..DimStyle::iso25() }, 1.0);
        assert_eq!(g.text_pos, d.text_mid.xy());
        assert!(runs_under(&g, 20.0));
    }
}

#[test]
fn placed_number_gap_fits_only_the_crossed_paragraph() {
    let d = placed_at(8.0, r"<>\P12345678");
    let g = dimension_geometry(&d, &DimStyle { text_above: 0, ..DimStyle::iso25() }, 1.0);
    let (upper, lower): (Vec<_>, Vec<_>) = g.text.iter().cloned().partition(|s| s[0].y > d.text_mid.y);
    assert!(!line_enters(&g, &bbox(&upper)));
    assert!(runs_under(&g, bbox(&lower).min.x) && runs_under(&g, bbox(&lower).max.x));
    let lifted = dimension_geometry(&d, &DimStyle::iso25(), 1.0);
    assert!(bbox(&lifted.text).min.y > d.defpt.y && runs_under(&lifted, 20.0));
}

#[test]
fn placed_number_gap_clears_the_drawn_upper_tolerance() {
    let st = DimStyle { text_above: 4, tolerance: true, tol_plus: 0.2, tol_minus: 0.1, ..DimStyle::iso25() };
    let mut d = placed_at(10.0, "");
    st.follow_text(&mut d, 1.0);
    let g = dimension_geometry(&d, &st, 1.0);
    let upper: Vec<_> = g.text.iter().filter(|s| s.iter().any(|p| p.y > d.defpt.y)).cloned().collect();
    let b = bbox(&upper);
    assert!(b.min.y < d.defpt.y && b.max.y > d.defpt.y);
    assert!(!line_enters(&g, &b));
    assert!(runs_under(&g, 5.0) && runs_under(&g, 60.0));
}

#[test]
fn placed_number_clears_alternate_unit_brackets_at_automatic_height() {
    for text_above in [2, 3] {
        let st = DimStyle { text_above, alt: true, alt_factor: 0.03937, alt_decimals: 3, ..DimStyle::iso25() };
        let auto = dimension_geometry(&lin((0.0, 0.0), (80.0, 0.0), (40.0, 10.0), 0.0), &st, 1.0);
        let d = placed_at(auto.text_pos.y, "");
        let g = dimension_geometry(&d, &st, 1.0);
        assert_eq!(g.text_pos, d.text_mid.xy());
        assert!(!line_enters(&g, &bbox(&g.text)), "DIMTAD {text_above}");
        assert!(runs_under(&g, 5.0) && runs_under(&g, 60.0));
    }
}

#[test]
fn placed_number_lifts_alternate_unit_brackets_clear_like_automatic_text() {
    let st = DimStyle { alt: true, alt_factor: 0.03937, alt_decimals: 3, ..DimStyle::iso25() };
    let mut d = placed_at(10.0, "");
    st.follow_text(&mut d, 1.0);
    let g = dimension_geometry(&d, &st, 1.0);
    d.user_text_pos = false;
    let auto = dimension_geometry(&d, &st, 1.0);
    assert!(bbox(&auto.text).min.y > d.defpt.y);
    assert!(bbox(&g.text).min.y > d.defpt.y);
    assert!((g.text_pos.y - auto.text_pos.y).abs() < 1e-8 && runs_under(&g, 20.0));
}

/// #2768: horizontal `\X` text on a vertical or sloped dimension line: both parts lie on the line,
/// which leaves them out and goes on past them.
#[test]
fn text_after_backslash_x_leaves_a_gap_in_the_line_it_is_on() {
    let vertical = lin((0.0, 0.0), (0.0, 10.0), (4.0, 5.0), std::f64::consts::FRAC_PI_2);
    let moved = Dimension { user_text_pos: true, text_mid: Vec3::new(4.0, 7.0, 0.0), ..vertical.clone() };
    let sloped = Dimension { kind: DimKind::Aligned, ..lin((0.0, 0.0), (10.0, 10.0), (-2.0, 2.0), 0.0) };
    for (name, d) in [("vertical", vertical), ("moved", moved), ("sloped", sloped)] {
        let d = Dimension { text: "10\\X20".into(), ..d };
        for tad in [0, 1, 2, 4] {
            let st = st_with(|s| {
                s.text_inside_horizontal = true;
                s.text_above = tad;
            });
            let g = dimension_geometry(&d, &st, 1.0);
            let [above, below] = text_rows(&g);
            assert!(!line_enters(&g, &above), "{name}, tad {tad}: through the part above");
            assert!(!line_enters(&g, &below), "{name}, tad {tad}: through the part below");
            let ends: Vec<Vec2> = g.lines_of(LineRole::Dim).flatten().copied().collect();
            assert!(ends.iter().any(|p| p.y > above.max.y) && ends.iter().any(|p| p.y < below.min.y), "{name}, tad {tad}: the line goes on");
        }
    }
    // Text that doesn't fit and goes past the line's end: the line drawn out to it stops there.
    let short = Dimension { text: "10\\X20".into(), ..lin((0.0, 0.0), (0.0, 0.3), (4.0, 0.0), std::f64::consts::FRAC_PI_2) };
    let g = dimension_geometry(&short, &st_with(|s| s.text_outside_horizontal = true), 1.0);
    let rows = text_rows(&g);
    assert!(rows[1].min.y > 0.3 && rows.iter().all(|b| !line_enters(&g, b)), "{rows:?}");
}

/// A line the two parts of `\X` text sit by, one on each side, stays whole: along the text, with
/// no DIMGAP and far from the origin too, and at a slope that keeps it clear of both.
#[test]
fn text_after_backslash_x_beside_the_line_leaves_it_whole() {
    let aligned = |p2: (f64, f64), on: (f64, f64)| Dimension { kind: DimKind::Aligned, ..lin((0.0, 0.0), p2, on, 0.0) };
    let far = |k: u32| {
        let (at, u) = (Vec2::new(3e5, 7e5), Vec2::from_angle(f64::from(k) * 0.23));
        let (p2, on) = (at + u * 10.0, at + u.perp() * 3.0);
        Dimension { kind: DimKind::Aligned, ..lin((at.x, at.y), (p2.x, p2.y), (on.x, on.y), 0.0) }
    };
    let level = lin((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), 0.0);
    let mut cases = vec![(level.clone(), true, 1, 0.09), (level, true, 1, 0.0), (aligned((10.0, 3.5), (0.0, 3.0)), true, 1, 0.09)];
    cases.extend((0..24).map(|k| (far(k), false, 2, 0.0)));
    for (d, horizontal, tad, gap) in cases {
        let st = st_with(|s| {
            s.text_inside_horizontal = horizontal;
            s.text_above = tad;
            s.text_gap = gap;
        });
        let lines = |text: &str| -> Vec<Vec<Vec2>> {
            let g = dimension_geometry(&Dimension { text: text.into(), ..d.clone() }, &st, 1.0);
            g.lines_of(LineRole::Dim).cloned().collect()
        };
        assert_eq!(lines("10\\X20"), lines("10"), "{:?} {:?}, gap {gap}", d.kind, d.p14);
    }
}

/// The gap is in the dimension line only: a tick, an extension line and a mark drawn with the text
/// stay whole, and the marks are still known by their place among the lines.
#[test]
fn a_gap_under_text_is_in_the_dimension_line_only() {
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let (tick, ext, mark) = (vec![at(-1.0, -1.0), at(1.0, 1.0)], vec![at(0.0, -2.0), at(0.0, 2.0)], vec![at(0.0, -1.5), at(0.0, 1.5)]);
    let mut g = DimGeometry { text_height: 1.0, dim_axis: Some((at(0.0, -10.0), at(0.0, 10.0))), ..Default::default() };
    g.dim(vec![at(0.0, -10.0), at(0.0, 10.0)]);
    g.dim(tick.clone());
    g.ext(ext.clone());
    g.text_mark(mark.clone());
    g.cut_under_text([(at(0.0, 1.0), (3.0, 1.0)), (at(0.0, -1.0), (3.0, 1.0))], 0.0, 0.5);
    let whole = [tick, ext, mark.clone()];
    assert_eq!(g.lines.iter().filter(|l| whole.contains(*l)).count(), 3, "{:?}", g.lines);
    assert_eq!(g.text_marks.iter().map(|i| &g.lines[*i]).collect::<Vec<_>>(), [&mark]);
    let line: Vec<&Vec<Vec2>> = g.lines.iter().filter(|l| !whole.contains(*l)).collect();
    assert!(line.len() == 2 && line.iter().all(|l| l.iter().all(|p| p.y.abs() > 1.5)), "{line:?}");
}

/// `\X` with both halves of the dimension line suppressed (DIMSD1, DIMSD2): nothing of the line
/// is drawn, but both parts of the text still sit by it, one on each side, apart.
#[test]
fn text_after_backslash_x_survives_a_suppressed_dimension_line() {
    let mut d = lin((0.0, 0.0), (10.0, 5.0), (-3.0 / 5f64.sqrt(), 6.0 / 5f64.sqrt()), 0.0);
    d.kind = DimKind::Aligned;
    d.text = "30 MIN.\\X50 MAX.".into();
    let on = Vec2::new(-3.0 / 5f64.sqrt(), 6.0 / 5f64.sqrt());
    let ln = Vec2::new(10.0, 5.0).normalized().perp();
    for tad in [0, 1] {
        let st = st_with(|s| {
            s.suppress_dim1 = true;
            s.suppress_dim2 = true;
            s.text_inside_horizontal = false;
            s.text_above = tad;
        });
        let g = dimension_geometry(&d, &st, 1.0);
        assert_eq!(g.lines_of(LineRole::Dim).count(), 0, "no dimension line drawn (tad {tad})");
        assert_eq!(g.value, "30 MIN.");
        let (below, at) = g.below.clone().expect("a part below the line");
        assert_eq!(below, "50 MAX.");
        let (above_side, below_side) = ((g.text_pos - on).dot(ln), (at - on).dot(ln));
        assert!(above_side * below_side < 0.0, "opposite sides of the line (tad {tad}): {above_side} {below_side}");
        assert!((above_side - below_side).abs() >= g.text_height - 1e-9, "apart (tad {tad}): {above_side} {below_side}");
        assert!((at - on).dot(ln.perp()).abs() - (g.text_pos - on).dot(ln.perp()).abs() < 1e-9, "under the text (tad {tad})");
    }
}

/// `\X` with DIMJUST 3 and 4: the text runs along an extension line, beside it, and stays
/// there; the part below goes under it in its own frame, not onto the dimension line.
#[test]
fn text_after_backslash_x_stays_by_the_extension_line() {
    let mut d = lin((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), 0.0);
    d.text = "30 MIN.\\X50 MAX.".into();
    for just in [3, 4] {
        for tad in [1, 2] {
            let st = st_with(|s| {
                s.text_just = just;
                s.text_above = tad;
            });
            let g = dimension_geometry(&d, &st, 1.0);
            assert!((g.text_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "along the extension line");
            let beside = if just == 3 { g.text_pos.x < 0.0 } else { g.text_pos.x > 10.0 };
            assert!(
                beside && g.text_pos.y > 3.0 + g.text_height,
                "beside the extension line, off the dimension line (just {just}, tad {tad}): {:?}",
                g.text_pos
            );
            let (_, at) = g.below.clone().expect("a part below the text");
            let (x, n) = (Vec2::from_angle(g.text_angle), Vec2::from_angle(g.text_angle).perp());
            assert!((at - g.text_pos).dot(x).abs() < 1e-9, "stacked (just {just}, tad {tad}): {at:?}");
            assert!((g.text_pos - at).dot(n) >= g.text_height - 1e-9, "under it, apart (just {just}, tad {tad}): {at:?} {:?}", g.text_pos);
        }
    }
}

#[test]
fn override_text() {
    let mut d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    d.text = "<> TYP".into();
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert_eq!(g.value, "10.0000 TYP");
    d.text = " ".into();
    assert_eq!(dimension_geometry(&d, &DimStyle::default(), 1.0).value, "");
}

#[test]
fn iso_suppresses_zeros() {
    let g = dimension_geometry(&lin((0.0, 0.0), (12.5, 0.0), (0.0, 5.0), 0.0), &DimStyle::iso25(), 1.0);
    assert_eq!(g.value, "12.5");
}

#[test]
fn ticks_replace_arrows_and_extend_line() {
    let st = st_with(|s| {
        s.tick_size = 0.1;
        s.dim_line_extend = 0.2;
    });
    let g = dimension_geometry(&lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0), &st, 1.0);
    assert!(g.fills.is_empty(), "no filled arrows with ticks");
    // Two 45° ticks of half-length 0.1 centred on the feet.
    let ticks: Vec<_> = g.lines.iter().filter(|l| l.len() == 2 && ((l[1] - l[0]).angle().to_degrees() - 45.0).abs() < 1e-6).collect();
    assert_eq!(ticks.len(), 2);
    for t in &ticks {
        assert!((t[0].dist(t[1]) - 0.2).abs() < 1e-9);
        assert!((t[0].mid(t[1]).y - 5.0).abs() < 1e-9);
    }
    // The dimension line runs past both extension lines by DIMDLE.
    let b = bbox(&g.lines_of(LineRole::Dim).cloned().collect::<Vec<_>>());
    assert!((b.min.x + 0.2).abs() < 1e-9 && (b.max.x - 10.2).abs() < 1e-9, "{b:?}");
}

#[test]
fn arrowhead_shapes() {
    let tip = Vec2::new(1.0, 1.0);
    let dir = Vec2::X;
    let cf = arrowhead(Arrowhead::ClosedFilled, tip, dir, 1.0);
    assert_eq!(cf.tris.len(), 3);
    assert!(cf.tris.contains(&tip));
    let cb = arrowhead(Arrowhead::ClosedBlank, tip, dir, 1.0);
    assert!(cb.tris.is_empty() && cb.lines.len() == 1 && cb.lines[0].len() == 4);
    assert_eq!(cb.lines[0].first(), cb.lines[0].last());
    let dot = arrowhead(Arrowhead::Dot, tip, dir, 1.0);
    let r = dot.tris.iter().map(|p| p.dist(tip)).fold(0.0, f64::max);
    assert!((r - 0.25).abs() < 1e-9, "dot radius {r}");
    let ob = arrowhead(Arrowhead::Oblique, tip, dir, 1.0);
    assert_eq!(ob.lines.len(), 1);
    assert!(((ob.lines[0][1] - ob.lines[0][0]).angle().to_degrees() - 45.0).abs() < 1e-9);
    let at = arrowhead(Arrowhead::ArchTick, tip, dir, 1.0);
    assert_eq!(at.tris.len(), 6);
    let open = arrowhead(Arrowhead::Open, tip, dir, 1.0);
    assert!(open.tris.is_empty() && open.lines[0].len() == 3 && open.lines[0][1] == tip);
    let o90 = arrowhead(Arrowhead::Open90, tip, dir, 1.0);
    let (a, b) = (o90.lines[0][0] - tip, o90.lines[0][2] - tip);
    assert!(a.dot(b).abs() < 1e-9, "open 90 wings are perpendicular");
    let origin = arrowhead(Arrowhead::Origin, tip, dir, 1.0);
    assert!(origin.lines[0].iter().all(|p| (p.dist(tip) - 0.5).abs() < 1e-9));
    assert_eq!(arrowhead(Arrowhead::None, tip, dir, 1.0), ArrowGeom::default());
    assert_eq!(Arrowhead::parse("_ARCHTICK"), Arrowhead::ArchTick);
    assert_eq!(Arrowhead::parse("Architectural tick"), Arrowhead::ArchTick);
    assert_eq!(Arrowhead::parse("closed blank"), Arrowhead::ClosedBlank);
    assert_eq!(Arrowhead::parse(""), Arrowhead::ClosedFilled);
    assert_eq!(Arrowhead::parse("_ORIGIN"), Arrowhead::Origin);
    assert_eq!(Arrowhead::parse("whatever"), Arrowhead::ClosedFilled);
}

#[test]
fn dimblk_dot_and_none() {
    let st = st_with(|s| s.arrow_block = "_DOT".into());
    let g = dimension_geometry(&lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0), &st, 1.0);
    assert_eq!(g.fills.len(), 48, "two 24-triangle dots");
    let st = st_with(|s| {
        s.arrow_block1 = "_NONE".into();
        s.arrow_block2 = "_OPEN".into();
    });
    let g = dimension_geometry(&lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0), &st, 1.0);
    assert!(g.fills.is_empty());
    assert!(g.lines.iter().any(|l| l.len() == 3));
}

#[test]
fn text_above_and_centred() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let centred = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert!((centred.text_pos.y - 5.0).abs() < 1e-9);
    // Centred text breaks the dimension line in two.
    assert_eq!(centred.lines_of(LineRole::Dim).count(), 2);
    let above = dimension_geometry(&d, &st_with(|s| s.text_above = 1), 1.0);
    assert!((above.text_pos.y - (5.0 + 0.09 + 0.18 * 0.6)).abs() < 1e-6, "{}", above.text_pos.y);
    assert_eq!(above.lines_of(LineRole::Dim).count(), 1);
    let below = dimension_geometry(&d, &st_with(|s| s.text_above = 4), 1.0);
    assert!(below.text_pos.y < 5.0);
    // Outside: away from the measured points (they are below the line here).
    let outside = dimension_geometry(&d, &st_with(|s| s.text_above = 2), 1.0);
    assert!(outside.text_pos.y > 5.0);
    let d2 = lin((0.0, 10.0), (10.0, 10.0), (0.0, 5.0), 0.0);
    let outside2 = dimension_geometry(&d2, &st_with(|s| s.text_above = 2), 1.0);
    assert!(outside2.text_pos.y < 5.0);
}

#[test]
fn dimtvp_uses_the_dimension_text_height() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let style = st_with(|s| {
        s.text_above = 0;
        s.text_vertical_pos = 2.0;
        s.text_height = 0.18;
    });
    let font = DimText { fixed_height: 0.8, width_factor: 1.0, ..Default::default() };
    let g = dimension_geometry_with(&d, &style, 1.0, &font);
    assert!((g.text_pos.y - 6.6).abs() < 1e-6, "text y={} height={}", g.text_pos.y, g.text_height);
}

/// The last four lines of `g` as a frame: four sides, each starting where the one before ends.
fn frame_of(g: &DimGeometry) -> Vec<Vec<Vec2>> {
    let sides: Vec<Vec<Vec2>> = g.lines.iter().rev().take(4).rev().cloned().collect();
    assert_eq!(sides.len(), 4);
    for (a, b) in sides.iter().zip(sides.iter().cycle().skip(1)) {
        assert_eq!(a.len(), 2);
        assert!(a[1].dist(b[0]) < 1e-9, "{sides:?}");
    }
    sides
}

#[test]
fn negative_dimgap_draws_a_frame_around_the_text() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let plain = dimension_geometry(&d, &st_with(|s| s.text_gap = 0.09), 1.0);
    let framed = dimension_geometry(&d, &st_with(|s| s.text_gap = -0.09), 1.0);
    // The same text place and dimension line break as DIMGAP 0.09, and four more lines.
    assert!(framed.text_pos.dist(plain.text_pos) < 1e-12);
    assert_eq!(framed.lines.len(), plain.lines.len() + 4);
    assert_eq!(framed.lines_of(LineRole::Dim).count(), plain.lines_of(LineRole::Dim).count() + 4);
    // The frame is the text box widened by 0.09 on every side, around the text.
    let frame = bbox(&frame_of(&framed));
    let l = cadcraft_fonts::layout_mtext_with(&framed.mtext, &MTextParams { attach: 5, ..MTextParams::new(Vec2::ZERO, 0.18) });
    assert!((frame.width() - (l.bounds.width() + 0.18)).abs() < 1e-9, "{frame:?}");
    assert!((frame.height() - (l.bounds.height() + 0.18)).abs() < 1e-9, "{frame:?}");
    let text = bbox(&framed.text);
    assert!(frame.min.x < text.min.x && text.max.x < frame.max.x && frame.min.y < text.min.y && text.max.y < frame.max.y);
    assert!((frame.center().dist(framed.text_pos)) < 1e-9, "{frame:?}");
    // DIMGAP 0 and above: no frame.
    assert_eq!(dimension_geometry(&d, &st_with(|s| s.text_gap = 0.0), 1.0).lines.len(), plain.lines.len());
}

#[test]
fn the_dimgap_frame_holds_every_line_of_a_multi_line_text() {
    let mut d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let one = frame_of(&dimension_geometry(&d, &st_with(|s| s.text_gap = -0.09), 1.0));
    d.text = "<>\\PTYP".into();
    let g = dimension_geometry(&d, &st_with(|s| s.text_gap = -0.09), 1.0);
    let frame = bbox(&frame_of(&g));
    let l = cadcraft_fonts::layout_mtext_with(&g.mtext, &MTextParams { attach: 5, ..MTextParams::new(Vec2::ZERO, 0.18) });
    assert!(l.bounds.height() > 0.18 * 1.5, "two lines: {:?}", l.bounds);
    assert!((frame.height() - (l.bounds.height() + 0.18)).abs() < 1e-9, "{frame:?}");
    assert!(frame.height() > bbox(&one).height(), "{frame:?}");
    let text = bbox(&g.text);
    assert!(frame.min.x < text.min.x && text.max.x < frame.max.x && frame.min.y < text.min.y && text.max.y < frame.max.y, "{frame:?} {text:?}");
}

#[test]
fn the_dimgap_frame_is_drawn_over_a_text_background() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let g = dimension_geometry(
        &d,
        &st_with(|s| {
            s.text_gap = -0.09;
            s.text_fill = 1;
        }),
        1.0,
    );
    assert_eq!(g.text_fill.len(), 4);
    // The four sides are text marks, which are drawn after the background.
    let n = g.lines.len();
    for i in n - 4..n {
        assert!(g.text_marks.contains(&i), "{:?}", g.text_marks);
    }
}

#[test]
fn the_frame_turns_with_the_text() {
    let d = lin((0.0, 0.0), (0.0, 10.0), (5.0, 0.0), std::f64::consts::FRAC_PI_2);
    let g = dimension_geometry(
        &d,
        &st_with(|s| {
            s.text_gap = -0.09;
            s.text_inside_horizontal = false;
        }),
        1.0,
    );
    assert!((g.text_angle.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{}", g.text_angle);
    // Two sides along the text, two across it, the long ones along the dimension line.
    for s in frame_of(&g) {
        let v = s[1] - s[0];
        assert!(v.x.abs() < 1e-9 || v.y.abs() < 1e-9, "{v:?}");
    }
    let frame = bbox(&frame_of(&g));
    assert!(frame.height() > frame.width(), "{frame:?}");
    assert!(bbox(&g.text).max.y < frame.max.y && frame.min.y < bbox(&g.text).min.y);
}

#[test]
fn the_frame_takes_in_the_arc_symbol_over_the_text() {
    let mut d = lin((10.0, 0.0), (0.0, 10.0), (12.0, 0.0), 0.0);
    d.kind = DimKind::ArcLength;
    let g = dimension_geometry(
        &d,
        &st_with(|s| {
            s.text_gap = -0.09;
            s.arc_symbol = 1;
            s.text_inside_horizontal = true;
        }),
        1.0,
    );
    let frame = bbox(&frame_of(&g));
    // The arc symbol is the line drawn just before the frame.
    let sym = &g.lines[g.lines.len() - 5];
    assert_eq!(sym.len(), 13);
    let s = bbox(std::slice::from_ref(sym));
    assert!((frame.max.y - (s.max.y + 0.09)).abs() < 1e-9, "{frame:?} {s:?}");
    assert!(frame.min.x < s.min.x && s.max.x < frame.max.x, "{frame:?} {s:?}");
    let text = bbox(&g.text);
    assert!(frame.min.y < text.min.y && text.max.y < frame.max.y, "{frame:?} {text:?}");
}

#[test]
fn the_arc_symbol_and_the_frame_turn_with_a_text_angle() {
    let mut d = lin((10.0, 0.0), (0.0, 10.0), (12.0, 0.0), 0.0);
    d.kind = DimKind::ArcLength;
    d.text_rotation = 0.5;
    let g = dimension_geometry(
        &d,
        &st_with(|s| {
            s.text_gap = -0.09;
            s.arc_symbol = 1;
        }),
        1.0,
    );
    assert!((g.text_angle - 0.5).abs() < 1e-12);
    // In the text's own axes, the frame is upright and holds the symbol 0.09 below its top.
    let (x, y) = (Vec2::from_angle(0.5), Vec2::from_angle(0.5).perp());
    let local = |pts: &[Vec<Vec2>]| -> Vec<Vec<Vec2>> {
        pts.iter().map(|l| l.iter().map(|p| Vec2::new((*p - g.text_pos).dot(x), (*p - g.text_pos).dot(y))).collect()).collect()
    };
    let frame = bbox(&local(&frame_of(&g)));
    let sym = bbox(&local(std::slice::from_ref(&g.lines[g.lines.len() - 5])));
    assert!((frame.max.y - (sym.max.y + 0.09)).abs() < 1e-9, "{frame:?} {sym:?}");
    assert!(frame.min.x < sym.min.x && sym.max.x < frame.max.x, "{frame:?} {sym:?}");
    // The symbol's ends sit level in the text's axes.
    let s = &local(std::slice::from_ref(&g.lines[g.lines.len() - 5]))[0];
    assert!((s[0].y - s[12].y).abs() < 1e-9, "{s:?}");
}

#[test]
fn an_inspection_frame_takes_the_place_of_the_dimgap_frame() {
    let mut d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    d.marks.inspect = Some(cadcraft_doc::Inspection { shape: 0, label: "A".into(), rate: "50%".into() });
    let st = |gap: f64| st_with(|s| s.text_gap = gap);
    let inspected = dimension_geometry(&d, &st(0.09), 1.0).lines.len();
    assert_eq!(dimension_geometry(&d, &st(-0.09), 1.0).lines.len(), inspected);
    // Shape none draws no inspection frame, so DIMGAP's frame is drawn.
    d.marks.inspect = Some(cadcraft_doc::Inspection { shape: 2, label: String::new(), rate: String::new() });
    let none = dimension_geometry(&d, &st(0.09), 1.0).lines.len();
    assert_eq!(dimension_geometry(&d, &st(-0.09), 1.0).lines.len(), none + 4);
}

#[test]
fn fence_keeps_angular_inspection_edges_but_omits_rounded_chords() {
    let drawing = cadcraft_doc::Drawing::new_metric();
    for (shape, straight) in [(0, false), (1, true)] {
        let mut dim = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
        dim.marks.inspect = Some(cadcraft_doc::Inspection { shape, label: "A".into(), rate: "50%".into() });
        let geometry = crate::dimension_in(&drawing, &dim);
        let [.., left, right] = geometry.text_marks.as_slice() else { panic!("inspection frame must have two ends") };
        let entity = cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), cadcraft_doc::EntityKind::Dimension(dim));
        let opts = crate::Options { fill: false, text: false, ..Default::default() };
        let drawn = crate::build_entities_in_viewport(&drawing, [&entity], &opts, &[]);
        let edges = crate::build_straight_entities_in_viewport(&drawing, [&entity], &opts, &[]);
        for end in [&geometry.lines[*left], &geometry.lines[*right]] {
            let has_end = |list: &crate::DisplayList| {
                list.prims.iter().filter(|p| p.kind == crate::Kind::Polyline).any(|p| list.points(p).windows(2).any(|w| w == &end[..2]))
            };
            assert!(has_end(&drawn));
            assert_eq!(has_end(&edges), straight);
        }
    }
}

#[test]
fn dimtad_one_uses_autocad_text_clearance() {
    let d = lin((0.0, 0.10), (0.0, 0.70), (0.30, 0.40), std::f64::consts::FRAC_PI_2);
    let st = st_with(|s| {
        s.scale = 50.0;
        s.text_height = 0.0025;
        s.text_gap = 0.0008;
        s.arrow_size = 0.0015;
        s.text_above = 1;
        s.text_inside_horizontal = false;
        s.decimals = 2;
    });
    let g = dimension_geometry(&d, &st, 50.0);
    // Half the text height (0.0625) plus DIMGAP (0.04) put the centre at 0.1025;
    // AutoCAD 2026 recomputes it at about 0.115 from the line (#2004).
    assert!(
        (0.30 - g.text_pos.x - 0.115).abs() < 0.001,
        "text x={} offset={} angle={} text={}",
        g.text_pos.x,
        0.30 - g.text_pos.x,
        g.text_angle,
        g.value
    );
}

#[test]
fn text_alignment_vertical_dimension() {
    let d = lin((0.0, 0.0), (0.0, 10.0), (5.0, 0.0), std::f64::consts::FRAC_PI_2);
    let h = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert!(h.text_angle.abs() < 1e-12, "DIMTIH on: horizontal");
    let a = dimension_geometry(&d, &st_with(|s| s.text_inside_horizontal = false), 1.0);
    assert!((a.text_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "aligned: {}", a.text_angle);
}

#[test]
fn explicit_text_rotation_widens_the_dimension_line_gap() {
    // A vertical dimension's text, horizontal by DIMTIH, turned along the line (DIMTEDIT Angle,
    // the Properties palette's Text rotation): the line's gap fits the text as turned.
    let mut d = lin((0.0, 0.0), (0.0, 40.0), (5.0, 0.0), std::f64::consts::FRAC_PI_2);
    d.text_rotation = std::f64::consts::FRAC_PI_2;
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    let text = bbox(&g.text);
    assert!(text.height() > 2.0 * text.width(), "turned along the line: {text:?}");
    for l in g.lines_of(LineRole::Dim) {
        let b = bbox(std::slice::from_ref(l));
        assert!(b.max.y <= text.min.y + 1e-9 || b.min.y >= text.max.y - 1e-9, "the dimension line {l:?} crosses the text {text:?}");
    }
}

#[test]
fn justification_moves_text() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let j1 = dimension_geometry(&d, &st_with(|s| s.text_just = 1), 1.0);
    let j2 = dimension_geometry(&d, &st_with(|s| s.text_just = 2), 1.0);
    assert!(j1.text_pos.x < 5.0 && j2.text_pos.x > 5.0);
    let j3 = dimension_geometry(&d, &st_with(|s| s.text_just = 3), 1.0);
    assert!((j3.text_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(j3.text_pos.y > 5.0 && j3.text_pos.x < 0.0);
}

#[test]
fn text_moves_outside_when_it_does_not_fit() {
    let d = lin((0.0, 0.0), (0.5, 0.0), (0.0, 5.0), 0.0);
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert!(g.text_pos.x > 0.5, "text beyond the second extension line: {}", g.text_pos.x);
}

#[test]
fn text_that_does_not_fit_follows_dimtmove_2() {
    // Vertical, measured points left of the line: the text goes over the middle of the
    // line, on the side away from them, and the line is not carried out to it.
    let d = lin((0.0, 0.0), (0.0, 0.5), (5.0, 0.0), std::f64::consts::FRAC_PI_2);
    let g = dimension_geometry(&d, &st_with(|s| s.text_move = 2), 1.0);
    assert!((g.text_pos.y - 0.25).abs() < 1e-9 && g.text_pos.x > 5.2, "{:?}", g.text_pos);
    assert!(g.lines_of(LineRole::Dim).flatten().all(|p| p.y <= 0.5 + 1e-9 && p.x <= 5.0 + 1e-9), "no leader, no line out to the text");
    // Horizontal, measured points above the line: below it.
    let d = lin((0.0, 10.0), (0.5, 10.0), (0.0, 5.0), 0.0);
    let g = dimension_geometry(&d, &st_with(|s| s.text_move = 2), 1.0);
    assert!((g.text_pos.x - 0.25).abs() < 1e-9 && g.text_pos.y < 4.8, "{:?}", g.text_pos);
    assert!(g.lines_of(LineRole::Dim).flatten().all(|p| p.x <= 0.5 + 1e-9 && p.y >= 5.0 - 1e-9), "no leader, no line out to the text");
}

#[test]
fn dimtmove_2_text_clears_the_dimension_line_in_the_1_50_style() {
    // #2222: the 0.10 dimension of #1998 in the #2004 1:50 style, the text's top facing the
    // dimension line. From the style: DIMEXE 0.075 + 1.5 x DIMGAP 0.04 + one and a half text boxes
    // of 1.2 x 0.125 = 0.36 from the line, which is 0.30 from the points.
    let st = st_with(|s| {
        s.scale = 50.0;
        s.text_height = 0.0025;
        s.text_gap = 0.0008;
        s.arrow_size = 0.0015;
        // The style's DIMEXE: the moved text's distance includes it (#2513).
        s.ext_extend = 0.0015;
        s.text_above = 1;
        s.text_inside_horizontal = false;
        s.text_outside_horizontal = false;
        s.decimals = 2;
        s.text_move = 2;
    });
    let d = lin((0.0, 0.0), (0.0, 0.10), (0.30, 0.0), std::f64::consts::FRAC_PI_2);
    let g = dimension_geometry(&d, &st, 50.0);
    let clear = 0.30 + (0.0015 * 50.0 + 1.5 * 0.0008 * 50.0 + 1.5 * 1.2 * 0.0025 * 50.0);
    assert!(g.text_pos.dist(Vec2::new(clear, 0.05)) < 1e-9, "vertical: {:?}", g.text_pos);
    let d = lin((0.0, 0.0), (0.10, 0.0), (0.0, -0.30), 0.0);
    let g = dimension_geometry(&d, &st, 50.0);
    assert!(g.text_pos.dist(Vec2::new(0.05, -clear)) < 1e-9, "horizontal: {:?}", g.text_pos);
}

#[test]
fn dimtmove_2_text_distance_follows_dimexe_dimgap_and_dimtsz() {
    // #2513: the 0.10 dimension of #1998 in the #2004 1:50 style with ticks. The text's centre is
    // DIMEXE + 1.5 DIMGAP + half the text box (plus the whole box when the text's top faces the
    // dimension line) from the line, and at least 2 DIMTSZ; DIMASZ does not count. Every expected
    // distance below is worked out from the style's own values.
    let (scale, dimtxt, dimgap, dimexe) = (50.0, 0.0025, 0.0008, 0.0015);
    let style = |f: &dyn Fn(&mut DimStyle)| {
        st_with(|s| {
            s.scale = scale;
            s.text_height = dimtxt;
            s.text_gap = dimgap;
            s.arrow_size = 0.0015;
            s.arrow_block = "_ArchTick".into();
            s.ext_extend = dimexe;
            s.text_above = 1;
            s.text_inside_horizontal = false;
            s.text_outside_horizontal = false;
            s.decimals = 2;
            s.text_move = 2;
            f(s);
        })
    };
    // Distance from the dimension line with the text's top facing it (vertical, line right of
    // the points) and facing away (line left of them; horizontal, line above them).
    let distances = |st: &DimStyle| {
        let right = dimension_geometry(&lin((0.0, 0.0), (0.0, 0.10), (0.30, 0.0), std::f64::consts::FRAC_PI_2), st, 50.0);
        let left = dimension_geometry(&lin((0.0, 0.0), (0.0, 0.10), (-0.30, 0.0), std::f64::consts::FRAC_PI_2), st, 50.0);
        let above = dimension_geometry(&lin((0.0, 0.0), (0.10, 0.0), (0.0, 0.30), 0.0), st, 50.0);
        assert!((right.text_pos.y - 0.05).abs() < 1e-9 && (left.text_pos.y - 0.05).abs() < 1e-9, "over the middle of the line");
        assert!((above.text_pos.x - 0.05).abs() < 1e-9, "over the middle of the line");
        (right.text_pos.x - 0.30, -0.30 - left.text_pos.x, above.text_pos.y - 0.30)
    };
    // One line of text: a box of 1.2 text heights.
    let text_box = 1.2 * dimtxt * scale;
    let away_expected = dimexe * scale + 1.5 * dimgap * scale + text_box / 2.0;
    let facing_expected = away_expected + text_box;
    let same = |got: f64, expected: f64, case: &str| assert!((got - expected).abs() < 1e-9, "{case}: {got}, expected {expected}");

    let (facing, away, above) = distances(&style(&|_| {}));
    same(facing, facing_expected, "top facing the line");
    same(away, away_expected, "top facing away");
    same(above, away_expected, "horizontal, top facing away");
    assert!(away < facing - 0.1, "the text's own height lies between the line and a text facing it");

    let (facing2, away2, _) = distances(&style(&|s| s.arrow_size = 0.003));
    assert!((facing2 - facing).abs() < 1e-9 && (away2 - away).abs() < 1e-9, "DIMASZ does not move the text");

    let (facing2, _, above2) = distances(&style(&|s| s.ext_extend = 2.0 * dimexe));
    assert!((facing2 - facing - dimexe * scale).abs() < 1e-9 && (above2 - above - dimexe * scale).abs() < 1e-9, "DIMEXE adds itself");
    same(facing2, facing_expected + dimexe * scale, "DIMEXE x 2, top facing the line");
    same(above2, away_expected + dimexe * scale, "DIMEXE x 2, top facing away");

    // Twice DIMTSZ is a floor: 0.30 lifts only the text facing away, 0.60 lifts both.
    let (facing2, away2, _) = distances(&style(&|s| s.tick_size = 0.003));
    same(facing2, facing_expected, "DIMTSZ 0.003, top facing the line");
    same(away2, 2.0 * 0.003 * scale, "DIMTSZ 0.003, top facing away");
    let (facing2, away2, _) = distances(&style(&|s| s.tick_size = 0.006));
    same(facing2, 2.0 * 0.006 * scale, "DIMTSZ 0.006, top facing the line");
    same(away2, 2.0 * 0.006 * scale, "DIMTSZ 0.006, top facing away");
}

#[test]
fn dimtmove_2_split_text_keeps_its_distance_from_the_line() {
    // #2513: text moved off the line by DIMTMOVE 2 and turned so that its own up direction is
    // slanted to the line. `\X` moves text centred on the line above it; moved text is not
    // centred there and stays at its distance, at least 2 DIMTSZ, with the part below under the line.
    let st = st_with(|s| {
        s.scale = 1.0;
        s.text_height = 1.0;
        s.text_gap = 0.04;
        s.ext_extend = 0.0;
        s.tick_size = 0.4;
        s.arrow_size = 1.0;
        s.text_move = 2;
        s.fit = 0;
    });
    let d = Dimension { text: "1\\X2".into(), text_rotation: 0.6f64.acos(), ..lin((0.0, 0.0), (0.001, 0.0), (0.0, 3.0), 0.0) };
    let g = dimension_geometry(&d, &st, 1.0);
    let distance = g.text_pos.y - 3.0;
    assert!(distance >= 0.8 - 1e-9, "the text above: {distance} from the line, 2 DIMTSZ is 0.8");
    let below = g.below.as_ref().map(|(_, at)| at.y - 3.0);
    assert!(below.is_some_and(|b| b < 0.0), "the part below: {below:?}");
}

#[test]
fn text_that_does_not_fit_follows_dimtmove_1() {
    // Moved off the line with a leader from the middle of the dimension line.
    let d = lin((0.0, 0.0), (0.5, 0.0), (0.0, 5.0), 0.0);
    let g = dimension_geometry(&d, &st_with(|s| s.text_move = 1), 1.0);
    assert!(g.text_pos.y > 5.2, "{:?}", g.text_pos);
    let mid = Vec2::new(0.25, 5.0);
    assert!(g.lines_of(LineRole::Dim).any(|l| l.len() == 2 && l[0].dist(mid) < 1e-9 && l[1].y > 5.1), "leader");
    // Text placed with DIMTEDIT stays where it is.
    let mut placed = d.clone();
    placed.user_text_pos = true;
    placed.text_mid = Vec3::new(3.0, 7.0, 0.0);
    let g = dimension_geometry(&placed, &st_with(|s| s.text_move = 1), 1.0);
    assert!(g.text_pos.dist(Vec2::new(3.0, 7.0)) < 1e-9, "{:?}", g.text_pos);
}

#[test]
fn dimtmove_1_leader_lands_along_the_text() {
    // #2513: the 0.10 dimension of #1998 in the #2004 1:50 style, on every side of the points and
    // measured from either end. The leader's corner is as far from the dimension line as DIMTMOVE 2
    // puts the text and 0.3 of that along the way the text reads, whichever point is first; from
    // there it runs along the text.
    let gap = 0.0008 * 50.0;
    let text_box = 1.2 * 0.0025 * 50.0;
    let style = |text_move: u8, text_above: u8| {
        st_with(|s| {
            s.scale = 50.0;
            s.text_height = 0.0025;
            s.text_gap = 0.0008;
            s.arrow_size = 0.0015;
            s.arrow_block = "_ArchTick".into();
            s.ext_extend = 0.0015;
            s.text_above = text_above;
            s.text_inside_horizontal = false;
            s.text_outside_horizontal = false;
            s.decimals = 2;
            s.text_move = text_move;
        })
    };
    let up = std::f64::consts::FRAC_PI_2;
    let cases = [
        ("line right", (0.0, 0.10), (0.30, 0.0), up, Vec2::new(0.30, 0.05)),
        ("line left", (0.0, 0.10), (-0.30, 0.0), up, Vec2::new(-0.30, 0.05)),
        ("line below", (0.10, 0.0), (0.0, -0.30), 0.0, Vec2::new(0.05, -0.30)),
        ("line above", (0.10, 0.0), (0.0, 0.30), 0.0, Vec2::new(0.05, 0.30)),
    ];
    for (name, far, line, rotation, middle) in cases {
        for (order, p1, p2) in [("in order", (0.0, 0.0), far), ("swapped", far, (0.0, 0.0))] {
            for text_above in [0, 1] {
                let case = format!("{name}, points {order}, DIMTAD {text_above}");
                let d = lin(p1, p2, line, rotation);
                let over = dimension_geometry(&d, &style(2, text_above), 50.0).text_pos - middle;
                let g = dimension_geometry(&d, &style(1, text_above), 50.0);
                let reading = Vec2::from_angle(rotation);
                let top = reading.perp();
                let corner = middle + over + reading * (0.3 * over.len());
                let same =
                    |got: Vec2, expected: Vec2, what: &str| assert!(got.dist(expected) < 1e-9, "{case}, {what}: {got:?}, expected {expected:?}");
                // The pieces off the dimension line: the way out to the corner and the landing.
                let on_line = |p: &Vec2| (*p - middle).dot(over).abs() < 1e-9;
                let leader: Vec<_> = g.lines_of(LineRole::Dim).filter(|l| !l.iter().all(on_line)).collect();
                let [out, landing] = leader[..] else { panic!("{case}: a leader and its landing, not {leader:?}") };
                same(out[0], middle, "the leader's start");
                same(out[1], corner, "the leader's corner");
                same(landing[0], corner, "the landing's start");
                let ink = bbox(&g.text);
                let (starts, ends) = ((ink.min - landing[1]).dot(reading), (ink.max - landing[1]).dot(reading));
                if text_above == 0 {
                    same(landing[1], corner + reading * (2.0 * gap), "the landing's end");
                    assert!((g.text_pos - corner).dot(top).abs() < 1e-9 && starts > 0.0, "{case}: the text follows the landing: {:?}", g.text_pos);
                } else {
                    same(g.text_pos, landing[0].mid(landing[1]) + top * (gap + text_box / 2.0), "the text over the landing's middle");
                    assert!(ends < 0.0 && (ink.min - corner).dot(reading) > 0.0, "{case}: the landing runs under all of the text");
                }
                assert!(
                    g.lines_of(LineRole::Dim).flatten().all(|p| !on_line(p) || p.dist(middle) < 0.05 + 1e-9),
                    "{case}: nothing carries the line out"
                );
            }
        }
    }
}

#[test]
fn dimtmove_1_leader_lands_only_where_it_was_measured() {
    // #2513: with ticks on AutoCAD draws no such landing, and it was not measured for framed or
    // turned text. Their leader stays one piece.
    let plain = lin((0.0, 0.0), (0.5, 0.0), (0.0, 5.0), 0.0);
    let turned = Dimension { text_rotation: 0.6, ..plain.clone() };
    let mut inspected = plain.clone();
    inspected.marks.inspect = Some(Default::default());
    let style = |change: &dyn Fn(&mut DimStyle)| {
        st_with(|s| {
            s.text_move = 1;
            s.text_above = 1;
            change(s);
        })
    };
    let in_one_piece = |d: &Dimension, st: DimStyle| {
        let g = dimension_geometry(d, &st, 1.0);
        let from_line = |l: &&Vec<Vec2>| l.iter().any(|p| (p.y - 5.0).abs() > 1e-9) && g.text_leader.is_some_and(|(a, _)| l[0].dist(a) < 1e-9);
        let out: Vec<_> = g.lines_of(LineRole::Dim).filter(from_line).collect();
        assert_eq!(out.len(), 1, "one leader: {out:?}");
        g.text_leader.is_some_and(|(_, end)| out[0][1].dist(end) < 1e-9)
    };
    assert!(!in_one_piece(&plain, style(&|_| {})), "plain text has a landing after the leader's corner");
    assert!(in_one_piece(&plain, style(&|s| s.tick_size = 0.1)), "DIMTSZ");
    assert!(in_one_piece(&plain, style(&|s| s.text_gap = -s.text_gap)), "framed by DIMGAP");
    assert!(in_one_piece(&inspected, style(&|_| {})), "framed by DIMINSPECT");
    assert!(in_one_piece(&turned, style(&|_| {})), "turned text");
}

#[test]
fn tolerance_and_limits() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    let sym = dimension_geometry(
        &d,
        &st_with(|s| {
            s.tolerance = true;
            s.tol_plus = 0.05;
            s.tol_minus = 0.05;
            s.decimals = 2;
            s.tol_decimals = 2;
        }),
        1.0,
    );
    assert_eq!(sym.value, "10.00±0.05");
    let dev = dimension_geometry(
        &d,
        &st_with(|s| {
            s.tolerance = true;
            s.tol_plus = 0.1;
            s.tol_minus = 0.2;
            s.decimals = 2;
            s.tol_decimals = 1;
        }),
        1.0,
    );
    assert_eq!(dev.value, "10.00+0.1/-0.2");
    assert!(dev.mtext.contains("\\S+0.1^-0.2;"));
    // Stacked: the text extends above and below a single line of text.
    let plain = dimension_geometry(&d, &st_with(|s| s.decimals = 2), 1.0);
    assert!(bbox(&dev.text).height() > bbox(&plain.text).height() * 1.3);
    let lim = dimension_geometry(
        &d,
        &st_with(|s| {
            s.limits = true;
            s.tol_plus = 0.1;
            s.tol_minus = 0.2;
            s.decimals = 1;
        }),
        1.0,
    );
    assert_eq!(lim.value, "10.1/9.8");
}

#[test]
fn unit_formats_and_post() {
    let d = lin((0.0, 0.0), (18.5, 0.0), (0.0, 5.0), 0.0);
    let arch = dimension_geometry(&d, &st_with(|s| s.linear_unit = 4), 1.0);
    assert_eq!(arch.value, "1'-6 1/2\"");
    let frac = dimension_geometry(&d, &st_with(|s| s.linear_unit = 5), 1.0);
    assert_eq!(frac.value, "18 1/2");
    let sci = dimension_geometry(
        &d,
        &st_with(|s| {
            s.linear_unit = 1;
            s.decimals = 2;
        }),
        1.0,
    );
    assert_eq!(sci.value, "1.85E+01");
    let post = dimension_geometry(
        &d,
        &st_with(|s| {
            s.post = "<> mm".into();
            s.decimals = 1;
        }),
        1.0,
    );
    assert_eq!(post.value, "18.5 mm");
    let alt = dimension_geometry(
        &lin((0.0, 0.0), (1.0, 0.0), (0.0, 5.0), 0.0),
        &st_with(|s| {
            s.alt = true;
            s.decimals = 2;
        }),
        1.0,
    );
    assert_eq!(alt.value, "1.00 [25.40]");
}

#[test]
fn overrides_apply_per_dimension() {
    let mut d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    d.overrides.insert("DIMDEC".into(), serde_json::json!(1));
    d.overrides.insert("textAbove".into(), serde_json::json!(1));
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert_eq!(g.value, "10.0");
    assert!(g.text_pos.y > 5.0);
}

#[test]
fn radial_and_angular_text() {
    let mut d = lin((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 0.0);
    d.kind = DimKind::Radius;
    d.defpt = Vec3::new(0.0, 0.0, 0.0);
    d.p15 = Vec3::new(3.0, 0.0, 0.0);
    let g = dimension_geometry(&d, &st_with(|s| s.decimals = 1), 1.0);
    assert_eq!(g.value, "R3.0");
    d.kind = DimKind::Diameter;
    d.defpt = Vec3::new(-3.0, 0.0, 0.0);
    let g = dimension_geometry(&d, &st_with(|s| s.decimals = 1), 1.0);
    assert_eq!(g.value, "⌀6.0");
    assert_eq!(g.mtext_contents(), "%%c6.0", "the *D block's text (#1645)");
    let mut a = lin((10.0, 0.0), (0.0, 10.0), (3.0, 3.0), 0.0);
    a.kind = DimKind::Angular3P;
    a.p15 = Vec3::ZERO;
    let g = dimension_geometry(&a, &DimStyle::default(), 1.0);
    assert_eq!(g.value, "90°");
    let g = dimension_geometry(
        &a,
        &st_with(|s| {
            s.angular_unit = 3;
            s.angular_decimals = 2;
        }),
        1.0,
    );
    assert_eq!(g.value, "1.57r");
}

#[test]
fn radial_dimpost_replaces_only_automatic_radius_and_diameter_prefixes() {
    let linear = lin((0.0, 0.0), (5.0, 0.0), (0.0, 4.0), 0.0);
    let radius = Dimension { kind: DimKind::Radius, defpt: Vec3::ZERO, p15: Vec3::new(5.0, 0.0, 0.0), ..linear.clone() };
    let diameter = Dimension { kind: DimKind::Diameter, defpt: Vec3::new(-5.0, 0.0, 0.0), ..radius.clone() };
    let arc = Dimension {
        kind: DimKind::ArcLength,
        defpt: Vec3::new(4.0, 4.0, 0.0),
        p13: Vec3::new(5.0, 0.0, 0.0),
        p14: Vec3::new(0.0, 5.0, 0.0),
        ..linear.clone()
    };
    let arc_style = DimStyle { arc_symbol: 0, post: "ARC <>".into(), ..DimStyle::default() };
    assert!(dimension_geometry(&arc, &arc_style, 1.0).value.starts_with("ARC ⌒"));

    for (post, expected) in [
        ("", ["R5", "%%c10", "5"]),
        ("<> REF", ["R5 REF", "%%c10 REF", "5 REF"]),
        (" REF", ["R5 REF", "%%c10 REF", "5 REF"]),
        ("PAIR <>", ["PAIR 5", "PAIR 10", "PAIR 5"]),
        ("PAIR R<>", ["PAIR R5", "PAIR R10", "PAIR R5"]),
        ("%%c<>", ["%%c5", "%%c10", "%%c5"]),
    ] {
        let st = DimStyle { decimals: 0, post: post.into(), ..DimStyle::default() };
        for (d, want) in [&radius, &diameter, &linear].into_iter().zip(expected) {
            assert_eq!(dimension_geometry(d, &st, 1.0).mtext_contents(), want, "{:?}, DIMPOST {post:?}", d.kind);
        }
    }
}

#[test]
fn limits_keep_the_radius_diameter_and_arc_symbols() {
    let linear = lin((0.0, 0.0), (5.0, 0.0), (0.0, 4.0), 0.0);
    let radius = Dimension { kind: DimKind::Radius, defpt: Vec3::ZERO, p15: Vec3::new(5.0, 0.0, 0.0), ..linear.clone() };
    let diameter = Dimension { kind: DimKind::Diameter, defpt: Vec3::new(-5.0, 0.0, 0.0), ..radius.clone() };
    let arc = Dimension { kind: DimKind::ArcLength, p13: Vec3::new(5.0, 0.0, 0.0), p14: Vec3::new(0.0, 5.0, 0.0), ..linear.clone() };
    let st = DimStyle { limits: true, tol_plus: 0.1, tol_minus: 0.2, decimals: 1, arc_symbol: 0, ..DimStyle::default() };
    let value = |d: &Dimension, st: &DimStyle| dimension_geometry(d, st, 1.0).value;
    assert_eq!(value(&radius, &st), "R5.1/4.8");
    assert_eq!(value(&diameter, &st), "⌀10.1/9.8");
    assert!(value(&arc, &st).starts_with('⌒'));
    // As without limits, a DIMPOST prefix stands in for the automatic symbol.
    assert_eq!(value(&diameter, &DimStyle { post: "PAIR <>".into(), ..st }), "PAIR 10.1/9.8");
}

#[test]
fn radial_dimpost_keeps_jogged_radius_tolerances_and_alternate_units() {
    let mut d = lin((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 0.0);
    d.kind = DimKind::Radius;
    d.p15 = Vec3::new(5.0, 0.0, 0.0);
    d.marks.jogged = Some(cadcraft_doc::JoggedRadius { center: Vec3::new(0.0, -4.0, 0.0), jog: Vec3::new(2.5, -2.0, 0.0) });
    let st = DimStyle {
        post: "PAIR <> REF".into(),
        decimals: 1,
        tolerance: true,
        tol_plus: 0.1,
        tol_minus: 0.1,
        tol_decimals: 1,
        alt: true,
        alt_factor: 2.0,
        alt_decimals: 1,
        alt_post: "ALT <>".into(),
        ..DimStyle::default()
    };
    assert_eq!(dimension_geometry(&d, &st, 1.0).value, "PAIR 5.0 REF±0.1 REF [ALT 10.0]");
}

#[test]
fn hostile_styles_do_not_panic() {
    let d = lin((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), 0.0);
    for st in [
        st_with(|s| s.arrow_size = f64::NAN),
        st_with(|s| s.text_height = -1.0),
        st_with(|s| s.tick_size = f64::INFINITY),
        st_with(|s| s.text_just = 200),
        st_with(|s| s.text_above = 99),
        st_with(|s| s.scale = 0.0),
        st_with(|s| s.decimals = 255),
    ] {
        let _ = dimension_geometry(&d, &st, 1.0);
    }
    let z = lin((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 0.0);
    let _ = dimension_geometry(&z, &DimStyle::default(), 1.0);
}

#[test]
fn jogged_radius_with_nan_radius_draws_no_lines() {
    let mut d = lin((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 0.0);
    d.kind = DimKind::Radius;
    d.p15 = Vec3::new(10.0, 0.0, 0.0);
    d.marks.jogged = Some(cadcraft_doc::JoggedRadius { center: Vec3::new(0.0, -4.0, 0.0), jog: Vec3::new(5.0, -2.0, 0.0) });
    // Finite control: the jogged line runs from the arrowhead on the arc to the override centre.
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    let jog = g.lines.iter().find(|l| l.len() == 4).expect("jogged dimension line");
    assert!(jog[0].near(Vec2::new(10.0, 0.0), 1e-9) && jog[3].near(Vec2::new(0.0, -4.0), 1e-9));
    // A NaN in the tip makes the radius NaN: nothing usable to draw, and no panic.
    d.p15 = Vec3::new(f64::NAN, 0.0, 0.0);
    let g = dimension_geometry(&d, &DimStyle::default(), 1.0);
    assert!(g.lines.is_empty() && g.fills.is_empty(), "{:?}", g.lines);
}

/// #1645, #2854: the block's and EXPLODE's MTEXT contents are the formatted text the dimension
/// is drawn from, so stacks and height codes stay, with a typed diameter sign as `%%c` (no SHX
/// font has U+2300) and a lone `%` before it escaped. `%%` codes already there are kept, and the
/// contents read back as the text the dimension shows.
#[test]
fn mtext_contents_keep_the_formatting_and_write_the_diameter_sign_as_a_code() {
    let with = |m: &str| DimGeometry { mtext: m.into(), ..DimGeometry::default() };
    let shown = |m: &str| decode_value(&cadcraft_fonts::plain_mtext(m));
    for (mtext, contents) in [
        ("⌀60", "%%c60"),
        ("%%c60", "%%c60"),
        ("2x ⌀8.5 THRU", "2x %%c8.5 THRU"),
        ("R3.0", "R3.0"),
        ("36.9%%d %%p0.1", "36.9%%d %%p0.1"),
        ("50%", "50%"),
        ("5%⌀6", "5%%%%%c6"),
        ("%%%%%%", "%%%%%%"),
        ("%%⌀6", "%%%%%%%%c6"),
        // A `%` before a group that holds the sign: the group's braces go, so the `%` must not
        // meet the sign's `%%c` (it read `%c6`).
        ("%{⌀}6", "%%%{%%c}6"),
        ("%%{⌀}6", "%%%%%%{%%c}6"),
        ("5%{\\H0.7x;⌀}", "5%%%{\\H0.7x;%%c}"),
        // An escaped brace is text, not a group; a `%` before it or before a group that holds no
        // code or sign stays as it is.
        ("%\\{⌀", "%\\{%%c"),
        ("50%{\\H0.7x;6}", "50%{\\H0.7x;6}"),
        ("50%%", "50%%"),
        (r"10\S+0.1^-0.1;", r"10\S+0.1^-0.1;"),
        (r"2,81{\H0.7x;\S5^ ;}", r"2,81{\H0.7x;\S5^ ;}"),
        ("", ""),
    ] {
        let written = with(mtext).mtext_contents();
        assert_eq!(written, contents, "{mtext:?}");
        assert!(!written.contains('⌀'));
        assert_eq!(shown(&written), shown(mtext), "{mtext:?} reads back as the text shown");
    }
}

/// The codes read as `craft_dxf::mtext_tokens` reads them, as `plain_mtext` shows them: a stack's
/// argument is text, so a typed sign in it is written as a code, and an unknown code is shown as
/// typed, so a sign after it is still a sign; an argument code and the underline and overline codes
/// hide what they take, and the sign in an argument is not shown and not written.
#[test]
fn mtext_contents_reads_stacks_unknown_codes_and_hidden_arguments_as_the_tokenizer_does() {
    let with = |m: &str| DimGeometry { mtext: m.into(), ..DimGeometry::default() };
    let shown = |m: &str| decode_value(&cadcraft_fonts::plain_mtext(m));
    // `\H⌀2x;` hides its argument, so the sign in it is not shown and is kept as typed; only the
    // shown sign is written as `%%c`. The exact contents below pin that, so no sign-free check is
    // needed for it.
    for (mtext, contents) in [
        (r"\S⌀^ ;", r"\S%%c^ ;"),
        (r"\S⌀/;", r"\S%%c/;"),
        (r"\S%⌀;", r"\S%%%%%c;"),
        (r"\Z⌀", r"\Z%%c"),
        (r"\Z%⌀", r"\Z%%%%%c"),
        (r"\L⌀", r"\L%%c"),
        (r"\H⌀2x;⌀", r"\H⌀2x;%%c"),
    ] {
        let written = with(mtext).mtext_contents();
        assert_eq!(written, contents, "{mtext:?}");
        assert_eq!(shown(&written), shown(mtext), "{mtext:?} reads back as the text shown");
    }
}

/// A Unicode escape in a stack's argument is read as `plain_mtext` reads it (it decodes `\U+`
/// before tokenizing), so a sign written that way is a typed sign: `%%c`, and a `%` before it is
/// escaped as it is before a typed sign. Before, the escape's bytes were kept as text, so the sign
/// was not written as a code at all.
#[test]
fn a_unicode_escaped_sign_in_a_stack_is_written_as_a_code() {
    let with = |m: &str| DimGeometry { mtext: m.into(), ..DimGeometry::default() };
    let shown = |m: &str| decode_value(&cadcraft_fonts::plain_mtext(m));
    for (mtext, contents) in [
        (r"\U+2300", "%%c"),
        (r"%\U+2300", "%%%%%c"),
        (r"\S\U+2300;", r"\S%%c;"),
        (r"\S%\U+2300;", r"\S%%%%%c;"),
        (r"\S\U+0025\U+2300;", r"\S%%%%%c;"),
    ] {
        let written = with(mtext).mtext_contents();
        assert_eq!(written, contents, "{mtext:?}");
        assert_eq!(shown(&written), shown(mtext), "{mtext:?} reads back as the text shown");
    }
}

/// The part below the line is already decoded plain text: its MTEXT reads back as that text, with
/// `%%` sequences kept literal (`%%c6` is `%%%%c6` in the block, not the diameter sign).
#[test]
fn plain_mtext_code_reads_back_as_the_same_plain_text() {
    for plain in ["%%c6", "%%p", "%%%%%%p", "%%d", "⌀6", "%%⌀6", "5%⌀6", "50%%", "100%", ""] {
        let written = DimGeometry::plain_mtext_code(plain);
        assert!(!written.contains('⌀'), "{plain:?}: {written:?}");
        assert_eq!(decode_value(&cadcraft_fonts::plain_mtext(&written)), plain, "{plain:?} written as {written:?}");
    }
    assert_eq!(DimGeometry::plain_mtext_code("%%c6"), "%%%%c6");
}

#[test]
fn short_dimension_justification_stays_on_its_side_and_inside() {
    let d12 = lin((0.0, 0.0), (1.2, 0.0), (0.6, 1.0), 0.0);
    let left = dimension_geometry(
        &d12,
        &st_with(|s| {
            s.text_inside = true;
            s.text_just = 1;
        }),
        1.0,
    );
    let center = dimension_geometry(
        &d12,
        &st_with(|s| {
            s.text_inside = true;
            s.text_just = 0;
        }),
        1.0,
    );
    let right = dimension_geometry(
        &d12,
        &st_with(|s| {
            s.text_inside = true;
            s.text_just = 2;
        }),
        1.0,
    );
    let (lb, rb) = (bbox(&left.text), bbox(&right.text));
    assert!(left.text_pos.x < 0.6 && lb.min.x >= -1e-9 && lb.max.x <= 1.2 + 1e-9, "left: {:?} {lb:?}", left.text_pos);
    assert!(right.text_pos.x > 0.6 && rb.min.x >= -1e-9 && rb.max.x <= 1.2 + 1e-9, "right: {:?} {rb:?}", right.text_pos);
    assert!(left.text_pos.x < center.text_pos.x && center.text_pos.x < right.text_pos.x);

    let d10 = lin((0.0, 0.0), (1.0, 0.0), (0.5, 1.0), 0.0);
    let l10 = dimension_geometry(
        &d10,
        &st_with(|s| {
            s.text_inside = true;
            s.text_just = 1;
        }),
        1.0,
    );
    let r10 = dimension_geometry(
        &d10,
        &st_with(|s| {
            s.text_inside = true;
            s.text_just = 2;
        }),
        1.0,
    );
    assert!(l10.text_pos.x >= 0.0 && l10.text_pos.x <= 0.5 + 1e-9, "{:?}", l10.text_pos);
    assert!(r10.text_pos.x >= 0.5 - 1e-9 && r10.text_pos.x <= 1.0, "{:?}", r10.text_pos);
    assert!(l10.text_pos.x <= r10.text_pos.x + 1e-9);

    let d50 = lin((0.0, 0.0), (5.0, 0.0), (2.5, 1.0), 0.0);
    for just in [1, 2] {
        let g = dimension_geometry(
            &d50,
            &st_with(|s| {
                s.text_inside = true;
                s.text_height = 2.5;
                s.text_just = just;
            }),
            1.0,
        );
        assert!((g.text_pos.x - 2.5).abs() < 1e-9, "just={just}: {:?}", g.text_pos);
    }
}

#[test]
fn dimtmove_2_turned_split_text_rows_stay_apart() {
    // #2513 review: `\X` text moved off the line by DIMTMOVE 2 and turned a quarter turn, so its
    // rows run across the dimension line. The row above keeps its distance; the row below must
    // not land on it.
    let st = st_with(|s| {
        s.scale = 1.0;
        s.text_height = 1.0;
        s.text_gap = 0.04;
        s.ext_extend = 0.0;
        s.tick_size = 0.4;
        s.arrow_size = 1.0;
        s.text_move = 2;
        s.fit = 0;
    });
    let d = Dimension { text: "88888\\X88888".into(), text_rotation: std::f64::consts::FRAC_PI_2, ..lin((0.0, 0.0), (0.001, 0.0), (0.0, 3.0), 0.0) };
    let g = dimension_geometry(&d, &st, 1.0);
    // Both rows are the same text: the row below is laid out first, then the row above.
    let half = g.text.len() / 2;
    assert!(half > 0 && g.text.len() == 2 * half, "two rows of the same text: {} strokes", g.text.len());
    let (below, above) = (bbox(&g.text[..half]), bbox(&g.text[half..]));
    let apart = below.max.x < above.min.x || above.max.x < below.min.x || below.max.y < above.min.y || above.max.y < below.min.y;
    assert!(apart, "the rows overlap: above {above:?}, below {below:?}");
    let distance = g.text_pos.y - 3.0;
    assert!((distance - 2.26).abs() < 1e-9, "the text above stays at its distance: {distance}");
}

#[test]
fn a_tick_longer_than_the_dimension_line_leaves_the_part_below_by_the_line() {
    // #2513 review: a 0.10 dimension in the #2004 1:50 style with DIMTSZ 0.006, so each tick is
    // 2 x 0.006 x 50 = 0.60 long, six times the line. Text `<>\X2` that does not fit, moved off the
    // line (DIMTMOVE 1 and 2) to the side away from the points. The part below goes to the points'
    // side of the dimension line, over the foot of the text on it, DIMGAP (0.0008 x 50 = 0.04)
    // plus half its own height clear of it. None of that depends on the end marks, so it is where
    // the same dimension with arrowheads (DIMTSZ 0, whose longest piece is the line itself) puts
    // it; the ticks only move the text above. Its half height is under one text height
    // (0.0025 x 50 = 0.125): it is one line.
    let (gap, th) = (0.0008 * 50.0, 0.0025 * 50.0);
    let style = |text_move: u8, tick_size: f64| {
        st_with(|s| {
            s.scale = 50.0;
            s.text_height = 0.0025;
            s.text_gap = 0.0008;
            s.arrow_size = 0.0015;
            s.ext_extend = 0.0015;
            s.text_above = 1;
            s.text_inside_horizontal = false;
            s.text_outside_horizontal = false;
            s.decimals = 2;
            s.text_move = text_move;
            s.tick_size = tick_size;
        })
    };
    // Horizontal, line at y = -0.30 below the points; aligned on points (0, 0) and (0.06, 0.08),
    // line 0.30 to their right, so (0.24, -0.18) is on it and (-0.8, 0.6) points to the points.
    let horizontal = lin((0.0, 0.0), (0.10, 0.0), (0.0, -0.30), 0.0);
    let aligned = Dimension { kind: DimKind::Aligned, ..lin((0.0, 0.0), (0.06, 0.08), (0.24, -0.18), 0.0) };
    for (name, d, on, toward_points) in
        [("horizontal", horizontal, Vec2::new(0.0, -0.30), Vec2::new(0.0, 1.0)), ("aligned", aligned, Vec2::new(0.24, -0.18), Vec2::new(-0.8, 0.6))]
    {
        let along = toward_points.perp();
        let d = Dimension { text: "<>\\X2".into(), ..d };
        for text_move in [1, 2] {
            let ticks = dimension_geometry(&d, &style(text_move, 0.006), 50.0);
            let arrows = dimension_geometry(&d, &style(text_move, 0.0), 50.0);
            let case = format!("{name}, DIMTMOVE {text_move}");
            assert!((ticks.text_pos - on).dot(toward_points) < -gap, "{case}: the text above is on the far side: {:?}", ticks.text_pos);
            let Some(below) = ticks.below.as_ref().map(|(_, at)| *at) else { panic!("{case}: no part below") };
            let across = (below - on).dot(toward_points);
            assert!(across > gap && across < gap + th, "{case}: the part below is {across} on the points' side of the line: {below:?}");
            assert!((below - ticks.text_pos).dot(along).abs() < 1e-9, "{case}: the part below is under the text: {below:?}, {:?}", ticks.text_pos);
            let with_arrows = arrows.below.as_ref().map(|(_, at)| *at);
            assert!(with_arrows.is_some_and(|a| a.dist(below) < 1e-9), "{case}: {below:?}, with arrowheads {with_arrows:?}");
        }
    }
}
