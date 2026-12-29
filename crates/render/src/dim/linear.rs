use super::text::linear_text;
use super::{DimConfig, DimGeometry, DimKind, Dimension, LineRole, Vec2, ext_line, readable, split_below};
use cadcraft_geom::{Line, line_line};

struct LinearDimState {
    p1: Vec2,
    p2: Vec2,
    f1: Vec2,
    f2: Vec2,
    u: Vec2,
    n: Vec2,
    measurement: f64,
    text_width: f64,
    text_height: f64,
    has_text: bool,
    tick_like: bool,
    arrow_width: f64,
    arrows_inside: bool,
    text_outside: bool,
    just: u8,
    centred: bool,
    moved: bool,
    /// The text has a part below the dimension line (`\X`).
    split: bool,
    /// The leader of text that DIMTMOVE 1 moved, from the dimension line on.
    leader: Option<[Vec2; 3]>,
    outside_arrows: bool,
    angle: f64,
    half_extent: f64,
    along_center: Vec2,
    side_out: Vec2,
    text_axis: Vec2,
    offset: Vec2,
    text_mid: Vec2,
}

pub(super) struct LinearPlacement {
    origin: Vec2,
    direction: Vec2,
    offset: Vec2,
}

pub(super) fn draw_linear(config: &DimConfig<'_>, g: &mut DimGeometry, text_angle_out: &mut f64, text_mid_out: &mut Vec2) -> LinearPlacement {
    let mut state = prepare_linear(config, g, *text_mid_out);
    g.text_moved_off_line = position_linear_text(config, &mut state);
    draw_linear_lines(config, g, &state);
    *text_angle_out = state.angle;
    *text_mid_out = state.text_mid;
    // The feet can coincide. Keep the direction chosen by prepare_linear even then.
    LinearPlacement { origin: state.f1, direction: state.u, offset: state.offset }
}

// The renderer fills a glyph by nonzero winding. Overlapping components can
// wind twice in the same direction, while a counter winds the other way.
fn in_glyph(glyph: &[Vec<Vec2>], p: Vec2) -> bool {
    let mut winding = 0;
    for ring in glyph {
        let Some(mut a) = ring.last().copied() else { continue };
        for &b in ring {
            if a.y <= p.y && b.y > p.y && (b - a).cross(p - a) > 0.0 {
                winding += 1;
            } else if b.y <= p.y && a.y > p.y && (b - a).cross(p - a) < 0.0 {
                winding -= 1;
            }
            a = b;
        }
    }
    winding != 0
}

/// Test the visible line after suppression and DIMBREAK. A tolerance can extend
/// past the measured box, and a line between paragraphs can miss both rows.
pub(super) fn clear_placed_text(
    config: &DimConfig<'_>,
    g: &mut DimGeometry,
    mid: &mut Vec2,
    angle: f64,
    placement: LinearPlacement,
    layout: &cadcraft_fonts::MTextLayout,
    fill_glyphs: bool,
) {
    use cadcraft_geom::Bounds2;

    let LinearPlacement { origin: a, direction: u, offset: automatic } = placement;
    let n = u.perp();
    let height = (*mid - a).dot(n);
    let st = config.style;
    let mask = layout.bounds.expand(config.gap);
    let visible = |p| st.text_fill == 0 || !mask.contains(p);
    let axis = Vec2::from_angle(angle);
    let crossed = |at: Vec2| {
        let local = |p: Vec2| Vec2::new((p - at).dot(axis), (p - at).dot(axis.perp()));
        let mut hits = Bounds2::EMPTY;
        for line in g.lines_of(LineRole::Dim) {
            let [start, end] = line.as_slice() else { continue };
            if line.iter().any(|p| (*p - a).dot(n).abs() > 1e-3 * g.text_height) {
                continue;
            }
            let segment = Line::new(local(*start), local(*end));
            let tolerance = 1e-9 * g.text_height * segment.len();
            let crosses = |edge: &[Vec2]| {
                let stroke = Line::new(edge[0], edge[1]);
                if let Some(p) = line_line(&segment, &stroke) {
                    return visible(p);
                }
                // Parallel strokes can share a length. Clip the overlap to the
                // finite segment. The rectangular mask can hide either end.
                if segment.side(stroke.a).abs() > tolerance || segment.side(stroke.b).abs() > tolerance {
                    return false;
                }
                let (s, t) = (segment.param_of(stroke.a), segment.param_of(stroke.b));
                let (lo, hi) = (s.min(t).max(0.0), s.max(t).min(1.0));
                hi > lo && (visible(segment.at(lo)) || visible(segment.at(hi)))
            };
            for path in &layout.strokes {
                if path.windows(2).any(crosses) {
                    hits = hits.union(&Bounds2::from_points(path.iter().copied()));
                }
            }
            // A short segment can lie entirely in ink without crossing an edge.
            if !fill_glyphs {
                continue;
            }
            for glyph in layout.pieces.iter().flat_map(|piece| &piece.shaped.glyphs) {
                let in_ink = |p| visible(p) && in_glyph(glyph, p);
                if in_ink(segment.a) || in_ink(segment.b) {
                    hits = hits.union(&Bounds2::from_points(glyph.iter().flatten().copied()));
                }
            }
        }
        hits
    };
    let mut hits = crossed(*mid);
    if !hits.is_empty() && st.text_above == 1 && st.text_move != 1 {
        *mid += automatic - n * height;
        hits = crossed(*mid);
    }
    if hits.is_empty() {
        return;
    }
    // Include the rest of each crossed row, even a sign or decimal point
    // the line misses. A wider paragraph above or below needs no gap.
    let mut row = hits;
    for path in &layout.strokes {
        let bounds = Bounds2::from_points(path.iter().copied());
        if bounds.min.y <= hits.max.y && bounds.max.y >= hits.min.y {
            row = row.union(&bounds);
        }
    }
    let center = *mid + row.center().rotate(angle);
    if let Some((lo, hi)) = super::line_in_box(a, u, center, axis, row.width() + 2.0 * config.gap, row.height() + 2.0 * config.gap) {
        g.cut_axis(a, u, lo, hi);
    }
}

/// The projected length between the extension origins, before any oblique
/// extension lines move their feet or the style scales the number.
pub(super) fn measurement(d: &Dimension) -> (Vec2, f64) {
    let span = d.p14.xy() - d.p13.xy();
    let direction = match d.kind {
        DimKind::Linear { rotation } => Vec2::from_angle(rotation),
        _ => span.normalized(),
    };
    let direction = if direction == Vec2::ZERO || !direction.is_finite() { Vec2::X } else { direction };
    (direction, span.dot(direction).abs())
}

fn prepare_linear(config: &DimConfig<'_>, g: &mut DimGeometry, text_mid: Vec2) -> LinearDimState {
    let d = config.dimension;
    let st = config.style;
    let p1 = d.p13.xy();
    let p2 = d.p14.xy();
    let on = d.defpt.xy();
    let (direction, raw_measurement) = measurement(d);
    let oblique = d.marks.oblique.map(Vec2::from_angle).filter(|axis| axis.is_finite() && axis.cross(direction).abs() > 1e-6);
    let foot = |point: Vec2| match oblique {
        Some(axis) => point + axis * ((on - point).cross(direction) / axis.cross(direction)),
        None => on + direction * (point - on).dot(direction),
    };
    let (f1, f2) = (foot(p1), foot(p2));
    g.mtext = linear_text(raw_measurement, d, st, "");
    g.measurement = raw_measurement;
    let measurement = f1.dist(f2);
    if !st.suppress_ext1 {
        g.ext_n(ext_line(p1, f1, st, config.scale), false);
    }
    if !st.suppress_ext2 {
        g.ext_n(ext_line(p2, f2, st, config.scale), true);
    }
    let dimension_axis = (f2 - f1).normalized();
    let u = if dimension_axis == Vec2::ZERO || !dimension_axis.is_finite() { direction } else { dimension_axis };
    let n = u.perp();
    let (text_width, text_height) = config.measure(&g.mtext);
    let has_text = text_width > 0.0;
    let tick_like = config.ticks || (config.first_arrow.is_tick() && config.second_arrow.is_tick());
    let arrow_width = if tick_like { 0.0 } else { config.arrow_size };
    let arrows_fit = tick_like || measurement > 2.0 * config.arrow_size + 1e-9;
    let along_angle = readable(u.angle());
    let extent = |angle: f64| {
        let axis = Vec2::from_angle(angle);
        (text_width * axis.dot(u).abs() + text_height * axis.perp().dot(u).abs()) / 2.0
    };
    let inside_angle = text_angle(config, st.text_inside_horizontal, along_angle);
    let tvp = if st.text_above == 0 && st.text_vertical_pos.is_finite() { st.text_vertical_pos } else { 0.0 };
    let centred = st.text_above == 0 && tvp.abs() < 0.7;
    let text_need = if centred { 2.0 * (extent(inside_angle) + config.gap) } else { 2.0 * extent(inside_angle) };
    let fits = !has_text || measurement >= text_need + 2.0 * arrow_width;
    let text_fits = !has_text || measurement >= text_need;
    let just = st.text_just.min(4);
    let (text_inside, arrows_inside) = if d.user_text_pos || !has_text || just >= 3 {
        (true, arrows_fit)
    } else if fits {
        (true, true)
    } else if st.text_inside {
        (true, false)
    } else {
        match st.fit {
            0 => (false, false),
            1 => (text_fits, false),
            2 => (false, arrows_fit),
            _ if arrows_fit => (false, true),
            _ => (text_fits, false),
        }
    };
    let text_outside = !text_inside;
    LinearDimState {
        p1,
        p2,
        f1,
        f2,
        u,
        n,
        measurement,
        text_width,
        text_height,
        has_text,
        tick_like,
        arrow_width,
        arrows_inside,
        text_outside,
        just,
        centred,
        moved: text_outside && st.text_move != 0,
        split: split_below(&g.mtext).1.is_some(),
        leader: None,
        outside_arrows: !arrows_inside && !st.suppress_outside_arrows,
        angle: 0.0,
        half_extent: 0.0,
        along_center: f1.mid(f2),
        side_out: n,
        text_axis: Vec2::X,
        offset: Vec2::ZERO,
        text_mid,
    }
}

/// The text's angle: an explicit text rotation (DIMTEDIT Angle, the Properties palette's Text
/// rotation) turns it, so the dimension line leaves room for the text as turned; otherwise
/// horizontal (DIMTIH inside, DIMTOH outside) or `along` the line.
fn text_angle(config: &DimConfig<'_>, horizontal: bool, along: f64) -> f64 {
    let rotation = config.dimension.text_rotation;
    if rotation != 0.0 && rotation.is_finite() {
        rotation
    } else if horizontal {
        0.0
    } else {
        along
    }
}

/// Places the text; true when DIMTMOVE 2 moved it off the dimension line.
fn position_linear_text(config: &DimConfig<'_>, state: &mut LinearDimState) -> bool {
    let st = config.style;
    let along_angle = readable(state.u.angle());
    let extent = |angle: f64| {
        let axis = Vec2::from_angle(angle);
        (state.text_width * axis.dot(state.u).abs() + state.text_height * axis.perp().dot(state.u).abs()) / 2.0
    };
    let inside_angle = text_angle(config, st.text_inside_horizontal, along_angle);
    state.angle = if state.text_outside { text_angle(config, st.text_outside_horizontal, along_angle) } else { inside_angle };
    state.half_extent = extent(state.angle);
    state.along_center = if state.text_outside {
        state.f2 + state.u * (2.0 * config.arrow_size.max(config.tick_size) + config.gap + state.half_extent)
    } else {
        let arrow_space = if state.arrows_inside { (state.arrow_width + config.arrow_size).max(0.0) } else { 0.0 };
        let inset = (arrow_space + config.gap + state.half_extent).min(state.measurement / 2.0);
        match state.just {
            1 => state.f1 + state.u * inset,
            2 => state.f2 - state.u * inset,
            _ => state.f1.mid(state.f2),
        }
    };
    state.side_out = if (config.dimension.defpt.xy() - state.p1).dot(state.n) >= 0.0 { state.n } else { -state.n };
    state.text_axis = Vec2::from_angle(state.angle);
    let clearance = |axis: Vec2, across: f64| {
        config.gap + state.text_width * state.text_axis.dot(axis).abs() / 2.0 + state.text_height * state.text_axis.perp().dot(axis).abs() * across
    };
    // Empirical #2004 match: 0.595× height with SHX and 0.601× with TrueType.
    let off_along = |axis: Vec2| clearance(axis, if st.text_above == 1 { 0.6 } else { 0.5 });
    let above = if state.angle.abs() < 1e-12 && state.n.y.abs() > 1e-9 {
        if state.n.y > 0.0 { state.n } else { -state.n }
    } else if state.angle.abs() < 1e-12 {
        if state.n.x < 0.0 { state.n } else { -state.n }
    } else if state.text_axis.perp().dot(state.n) >= 0.0 {
        state.n
    } else {
        -state.n
    };
    state.offset = match st.text_above {
        0 => above * (if st.text_vertical_pos.is_finite() { st.text_vertical_pos } else { 0.0 } * config.text_height),
        2 => state.side_out * off_along(state.side_out),
        4 => -above * off_along(-above),
        _ => above * off_along(above),
    };
    if state.just >= 3 && !config.dimension.user_text_pos && state.has_text {
        let (point, foot) = if state.just == 3 { (state.p1, state.f1) } else { (state.p2, state.f2) };
        let extension_axis = (foot - point).normalized();
        let extension_axis = if extension_axis == Vec2::ZERO { state.side_out } else { extension_axis };
        state.angle = readable(extension_axis.angle());
        let outward = if state.just == 3 { -state.u } else { state.u };
        state.text_mid = foot
            + extension_axis * (st.ext_extend * config.scale + config.gap + state.text_width / 2.0)
            + outward * (config.gap + state.text_height / 2.0);
    } else if state.moved {
        let mid = state.f1.mid(state.f2);
        if let Some((leader, text_mid)) = landed_text(config, state) {
            state.leader = Some(leader);
            state.text_mid = text_mid;
        } else if st.text_move == 1 {
            // Half the text height either way, whatever DIMTAD says (#2222).
            let lift = clearance(state.side_out, 0.5) + 2.0 * config.arrow_size.max(config.tick_size);
            state.text_mid = mid + state.side_out * lift + state.u * state.half_extent;
        } else {
            state.text_mid = mid + state.side_out * moved_text_distance(config, state);
            return true;
        }
    } else if !config.dimension.user_text_pos {
        state.text_mid = state.along_center + state.offset;
    }
    false
}

/// How far DIMTMOVE 2 puts the text's centre, and DIMTMOVE 1 its leader's corner, from the
/// dimension line (#2513): DIMEXE, one and a half DIMGAP and half the text box across the line,
/// plus the box height again when the text's top faces the line; at least twice DIMTSZ. DIMASZ
/// does not count.
///
/// Observed by the reporter of #2513 on dimensions AutoCAD 2026 drew; not from a published source.
/// Measured only for linear dimensions with DIMTAD 1, DIMSCALE 50, one line of text along the
/// dimension line in the simplex font and DIMTSZ up to 0.006. Not measured, so not known to follow
/// this: other DIMTAD values, DIMTIH and DIMTOH on, `\X` text turned away from the line, text of two
/// or more lines (its measured height is used) and other fonts.
fn moved_text_distance(config: &DimConfig<'_>, state: &LinearDimState) -> f64 {
    let box_height = text_box_height(config, state);
    let top = state.text_axis.perp();
    let half_across = (state.text_width * state.text_axis.dot(state.side_out).abs() + box_height * top.dot(state.side_out).abs()) / 2.0;
    let top_toward_line = (-top.dot(state.side_out)).max(0.0);
    let extension = (config.style.ext_extend * config.scale).max(0.0);
    let distance = extension + 1.5 * config.gap + half_across + box_height * top_toward_line;
    distance.max(2.0 * config.tick_size)
}

/// DIMTMOVE 1's leader and text centre (#2513). The leader goes from the middle of the dimension
/// line to a corner as far from it as DIMTMOVE 2 puts text and 0.3 of that along the way the text
/// reads, then lands along the text: under all of it, or with DIMTAD 0 up to it.
///
/// Observed by the reporter of #2513 on dimensions AutoCAD 2026 drew, not from a published source,
/// with the settings [`moved_text_distance`] lists, and once with DIMTAD 0. DIMTAD 2 to 4 follow
/// DIMTAD 1 and DIMTVP follows DIMTAD 0, all unmeasured. None for what is known to differ (DIMTSZ
/// on) or was not measured and has a place of its own already: text not along the dimension line,
/// framed text and `\X` text.
fn landed_text(config: &DimConfig<'_>, state: &LinearDimState) -> Option<([Vec2; 3], Vec2)> {
    let reading = state.text_axis;
    let framed = config.style.text_gap < 0.0 || config.dimension.marks.inspect.is_some();
    if config.style.text_move != 1 || config.tick_size > 0.0 || state.split || framed || reading.cross(state.u).abs() > 1e-6 {
        return None;
    }
    let distance = moved_text_distance(config, state);
    let middle = state.f1.mid(state.f2);
    let corner = middle + state.side_out * distance + reading * (0.3 * distance);
    let (landing, text_mid) = if config.style.text_above == 0 {
        (2.0 * config.gap, corner + reading * (3.0 * config.gap + state.text_width / 2.0))
    } else {
        let lift = config.gap + text_box_height(config, state) / 2.0;
        (state.text_width + 2.0 * config.gap, corner + reading * (config.gap + state.text_width / 2.0) + reading.perp() * lift)
    };
    Some(([middle, corner, corner + reading * landing], text_mid))
}

/// The height of the text's box: at least one line with room below the baseline, about 1.2 text
/// heights, the same allowance as DIMTAD 1 (#2004).
fn text_box_height(config: &DimConfig<'_>, state: &LinearDimState) -> f64 {
    state.text_height.max(1.2 * config.text_height)
}

fn draw_linear_lines(config: &DimConfig<'_>, g: &mut DimGeometry, state: &LinearDimState) {
    let d = config.dimension;
    let st = config.style;
    let (u, n) = (state.u, state.n);
    let dle = if state.tick_like { st.dim_line_extend * config.scale } else { 0.0 };
    let lo = if st.suppress_dim1 { state.measurement / 2.0 } else { f64::NEG_INFINITY };
    let hi = if st.suppress_dim2 { state.measurement / 2.0 } else { f64::INFINITY };
    g.dim_axis = Some((state.f1, state.f2));
    let seg = |geometry: &mut DimGeometry, a: Vec2, b: Vec2| {
        let (ta, tb) = ((a - state.f1).dot(u), (b - state.f1).dot(u));
        let (t0, t1) = (ta.min(tb).max(lo), ta.max(tb).min(hi));
        if t1 > t0 + 1e-12 {
            geometry.dim(vec![state.f1 + u * t0, state.f1 + u * t1]);
        }
    };
    let inner = |geometry: &mut DimGeometry, a: Vec2, b: Vec2| {
        if state.centred && state.has_text && !state.text_outside && state.just <= 2 && !d.user_text_pos {
            let half = state.half_extent + config.gap;
            let (t0, t1) = ((state.along_center - u * half - state.f1).dot(u), (state.along_center + u * half - state.f1).dot(u));
            if t0 > (a - state.f1).dot(u) + 1e-9 {
                seg(geometry, a, state.f1 + u * t0);
            }
            if t1 < (b - state.f1).dot(u) - 1e-9 {
                seg(geometry, state.f1 + u * t1, b);
            }
        } else {
            seg(geometry, a, b);
        }
    };
    let to_text = |geometry: &mut DimGeometry, from: Vec2| {
        let to = state.text_mid - state.offset - u * (state.half_extent + config.gap);
        if state.text_outside && !state.moved && (to - from).dot(u) > 0.0 {
            seg(geometry, from, from + u * (to - from).dot(u));
        }
    };
    if state.arrows_inside {
        let first_inset = if st.suppress_dim1 { 0.0 } else { config.end(g, config.first_arrow, state.f1, -u) };
        let second_inset = if st.suppress_dim2 { 0.0 } else { config.end(g, config.second_arrow, state.f2, u) };
        inner(g, state.f1 - u * dle + u * first_inset, state.f2 + u * dle - u * second_inset);
        to_text(g, state.f2);
    } else {
        let stub = config.arrow_size * 2.0;
        if state.outside_arrows {
            if !st.suppress_dim1 {
                config.end(g, config.first_arrow, state.f1, u);
            }
            if !st.suppress_dim2 {
                config.end(g, config.second_arrow, state.f2, -u);
            }
            seg(g, state.f1 - u * stub, state.f1);
            seg(g, state.f2, state.f2 + u * stub);
        }
        if st.force_line_inside {
            inner(g, state.f1, state.f2);
        }
        to_text(g, if state.outside_arrows { state.f2 + u * stub } else { state.f2 });
    }
    if let Some([from, corner, end]) = state.leader {
        g.text_leader = Some((from, end));
        g.dim(vec![from, corner]);
        if corner.dist(end) > cadcraft_geom::EPS {
            g.dim(vec![corner, end]);
        }
    } else if (d.user_text_pos || state.moved) && st.text_move == 1 && state.has_text {
        let base = state.f1.mid(state.f2);
        let offset = (state.text_mid - base).dot(n).abs();
        if offset > state.text_height / 2.0 + config.gap + 1e-9 {
            let side = if (base - state.text_mid).dot(state.text_axis) >= 0.0 { state.text_axis } else { -state.text_axis };
            let end = state.text_mid + side * (state.text_width / 2.0 + config.gap);
            g.text_leader = Some((base, end));
            g.dim(vec![base, end]);
        }
    }
    if let Some(jog) = d.marks.jog_line {
        let at = state.f1 + u * (jog.xy() - state.f1).dot(u);
        let height = 1.5 * config.text_height;
        if at.is_finite() && height > 0.0 {
            let radius = height / 2.0;
            g.cut(at, radius, Some(LineRole::Dim));
            g.dim(vec![at - u * radius, at - u * (radius / 4.0) + n * (height / 2.0), at + u * (radius / 4.0) - n * (height / 2.0), at + u * radius]);
        }
    }
}
