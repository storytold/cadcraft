use std::ops::Range;

use super::common::T;
use super::{Color, EntityKind, Gradient, Handle, Hatch, HatchLoop, PolyVertex, Rgb, Spline, Tag, Vec2};

mod chain;

/// Upper bound on the points the elliptic and spline edges of one HATCH's boundary are sampled
/// into: the point budget the renderer gives one hatch's loops
/// ([`cadcraft_geom::MAX_TESSELLATED_POINTS`]).
const MAX_HATCH_CURVE_POINTS: usize = cadcraft_geom::MAX_TESSELLATED_POINTS;

/// Upper bound on the points the elliptic and spline edges of all HATCH boundaries in one file
/// are sampled into. Each such edge is a few groups in the file but up to about 4,000 points
/// (40 bytes each) once read, so a file of many small hatches could otherwise need hundreds of
/// gigabytes (#1922). 16 million points is 640 MB; a large real drawing (thousands of hatches
/// bounded by curves, a few hundred points an edge) is expected to sample a few million.
pub(super) const MAX_READ_CURVE_POINTS: usize = 16_000_000;

/// The curve-point allowance of one read, shared by every HATCH in it.
pub(super) struct CurvePoints {
    /// Points still to be sampled.
    pub(super) left: usize,
    /// Hatches with an edge read coarsely because the allowance was spent.
    pub(super) cut: usize,
    /// Points sampled to check a loop flagged as not closed that the check then left out, and
    /// given back to the allowance: the points the check sampled, all of them, not only what
    /// the allowance had left for them. At most [`MAX_READ_CURVE_POINTS`] are given back in a
    /// read, so a file of such loops can't make the reader sample without end; past that, a loop
    /// left out keeps what its check took.
    pub(super) given_back: usize,
}

impl Default for CurvePoints {
    fn default() -> Self {
        CurvePoints { left: MAX_READ_CURVE_POINTS, cut: 0, given_back: 0 }
    }
}

/// The allowance of the hatch being read: what is left of the file's, at most
/// [`MAX_HATCH_CURVE_POINTS`].
struct EdgeBudget {
    left: usize,
    /// An edge was read coarsely.
    cut: bool,
    /// Points sampled so far, also those past what was left.
    sampled: usize,
}

impl EdgeBudget {
    /// Whether an edge may still be sampled in full; when not, it is read coarsely, from its
    /// own groups only. Checked before each edge, so the last one sampled may pass the budget
    /// by that one edge's points.
    fn sample(&mut self) -> bool {
        self.cut |= self.left == 0;
        self.left > 0
    }
    fn spend(&mut self, n: usize) {
        self.left = self.left.saturating_sub(n);
        self.sampled = self.sampled.saturating_add(n);
    }
}

pub(super) fn hatch(tags: &[Tag], t: &T, curves: &mut CurvePoints) -> Option<EntityKind> {
    let (origin, background) = hatch_xdata(tags);
    let pattern = t.s(2).unwrap_or_else(|| "SOLID".into());
    let solid = t.i(70).unwrap_or(0) == 1;
    let n_loops = t.i(91).unwrap_or(0).clamp(0, 100_000) as usize;
    // A Derived (4) loop bit is only writable with the hatch's pixel size (group 47).
    let has_pixel = t.f(47).is_some_and(|size| size.is_finite() && size > 0.0);
    let mut budget = EdgeBudget { left: curves.left.min(MAX_HATCH_CURVE_POINTS), cut: false, sampled: 0 };
    let start_left = budget.left;
    let mut loops = Vec::new();
    // Walk the boundary data after the 91 tag.
    let start = tags.iter().position(|x| x.code == 91).map(|i| i + 1)?;
    let mut i = start;
    let get = |i: usize| tags.get(i);
    for _ in 0..n_loops {
        // 92: loop type flags.
        while get(i).is_some_and(|x| x.code != 92) {
            i += 1;
        }
        let flags = get(i)?.i64();
        i += 1;
        let outer = flags & 1 != 0;
        // Bit 32 marks a loop that isn't closed (ObjectARX `kNotClosed`), such as edges that
        // don't meet. It encloses nothing; joined into one polygon it would fill whatever lies
        // between its edges. Its data is still consumed, but its curves are read coarsely from
        // a spent allowance of their own, so they take nothing from the hatch's or the file's
        // and don't count as a coarse read. Files also set the bit on loops whose edges do meet,
        // and AutoCAD fills those (#4907): such a loop is read as any other.
        let mut not_closed = flags & 32 != 0;
        let mut discarded = EdgeBudget { left: 0, cut: false, sampled: 0 };
        let (mut verts, sampled_curve) = if flags & 2 != 0 {
            (polyline_boundary(tags, &mut i)?, false)
        } else {
            let from = i;
            let mut path = boundary_edges(tags, &mut i, if not_closed { &mut discarded } else { &mut budget })?;
            if not_closed {
                not_closed = !chain::closes(&path.points, &path.edges, &path.splines);
                // Its curves read in full: their coarse outline can reach far past them, and then
                // passes for closed over a gap that they leave open. A curve that the allowance
                // is too spent to sample can't show that, so the loop stays out then, as does one
                // the check leaves out: its points go back to the allowance for the loops kept.
                if !not_closed && path.sampled_curve {
                    i = from;
                    let (left, cut, sampled) = (budget.left, budget.cut, budget.sampled);
                    budget.cut = false;
                    path = boundary_edges(tags, &mut i, &mut budget)?;
                    not_closed = budget.cut || !chain::closes(&path.points, &path.edges, &path.splines);
                    if not_closed {
                        // What was sampled, not what the allowance dropped by: the last edge may
                        // pass what was left, and the allowance stops at 0.
                        let spent = budget.sampled.saturating_sub(sampled);
                        if curves.given_back.saturating_add(spent) <= MAX_READ_CURVE_POINTS {
                            curves.given_back += spent;
                            budget.left = left;
                        }
                    }
                    budget.cut = cut;
                }
            }
            let sampled_curve = path.sampled_curve;
            (if not_closed { Vec::new() } else { chain::chain(&path.points, &path.edges) }, sampled_curve)
        };
        if verts.len() > 1 && verts.first().map(|f| f.p).zip(verts.last().map(|l| l.p)).is_some_and(|(a, b)| a.near(b, 1e-9)) {
            verts.pop();
        }
        let sources = boundary_sources(tags, &mut i);
        if not_closed {
            continue;
        }
        // Stored as read (#4061), except Derived (4) cleared when the hatch brought
        // no pixel size (group 47) with it — AutoCAD rejects the bit without one
        // (observed, #3664), and the writer clears it too (#3972).
        let stored = if has_pixel { flags } else { flags & !4 };
        // Kept, the loop is closed.
        let stored = stored & !32;
        // An elliptic or spline edge was read as sampled points, not as the exact curve.
        let stored = if sampled_curve { stored | HatchLoop::SAMPLED_CURVE } else { stored };
        loops.push(HatchLoop { vertices: verts, outer, boundary_flags: Some(stored), sources });
    }
    curves.left = curves.left.saturating_sub(start_left.saturating_sub(budget.left));
    if budget.cut {
        curves.cut = curves.cut.saturating_add(1);
    }
    let solid = solid || pattern.eq_ignore_ascii_case("SOLID");
    // Solid fills carry no angle or scale on write (AutoCAD rejects groups 52/41 there), so
    // hold the defaults at read instead of showing the file's values and flipping on save.
    let (scale, angle) = if solid { (1.0, 0.0) } else { (t.fd(41, 1.0), t.fd(52, 0.0).to_radians()) };
    // Keep the file's definition lines even for a name the library knows: the library's versions
    // of some patterns (AR-CONC) only approximate AutoCAD's, and drawing them at the file's scale
    // could be hundreds of times denser than the hatch the author saw.
    let pattern_lines = if solid {
        Vec::new()
    } else {
        let lines = pattern_definition(tags, scale, angle, origin);
        // A file that lists no definition lines for a user-defined hatch (AutoCAD writes its own
        // with 78 = 0) means its angle, spacing and double flag; build the families from those.
        if lines.is_empty() && cadcraft_doc::library::is_user_pattern(&pattern) {
            cadcraft_doc::library::user_defined_lines(t.i(77).unwrap_or(0) != 0)
        } else {
            lines
        }
    };
    Some(EntityKind::Hatch(Hatch {
        pattern: pattern.to_ascii_uppercase(),
        solid,
        loops,
        scale,
        angle,
        associative: t.i(71).unwrap_or(0) != 0,
        style: t.i(75).unwrap_or(0) as u8,
        // The first 30 is the elevation point's z (boundary points are 2D).
        elevation: t.f(30).filter(|z| z.is_finite()).unwrap_or(0.0),
        gradient: gradient(tags),
        origin,
        background,
        pattern_lines,
        // A positive pixel size is what lets a derived path (92 bit 4) be written back (#3972).
        // Zero, negative and non-finite sizes are dropped, so the bit stays off (#3664).
        pixel_size: t.f(47).filter(|size| size.is_finite() && *size > 0.0),
    }))
}

/// The boundary loops of a HATCH record made of edges of which some are elliptic or spline
/// (edge type 3 or 4): the loop's index and its groups from the edge count (93) on, up to the
/// source-object count. The record is walked as [`hatch`] walks it, with no curve sampled; a
/// walk that cannot finish every loop keeps none. Nor is a loop kept unless the model holds all
/// of it: the walk read every group up to the source count, and every edge is in the model's
/// vertices.
pub(crate) fn edge_loops(tags: &[Tag]) -> Vec<(usize, Vec<Tag>)> {
    let mut out = Vec::new();
    let Some(at) = tags.iter().position(|x| x.code == 91) else { return out };
    let count = tags.get(at).map(Tag::i64).unwrap_or(0).clamp(0, 100_000) as usize;
    let mut i = at + 1;
    let mut budget = EdgeBudget { left: 0, cut: false, sampled: 0 };
    for k in 0..count {
        seek_code(tags, &mut i, 92);
        let Some(flags) = tags.get(i).map(Tag::i64) else { return Vec::new() };
        i += 1;
        // A loop flagged as not closed (bit 32) may be left out of the model, and the loops are
        // told apart by their place: such a hatch keeps no edges and is written from the model.
        if flags & 32 != 0 {
            return Vec::new();
        }
        if flags & 2 != 0 {
            if polyline_boundary(tags, &mut i).is_none() {
                return Vec::new();
            }
        } else {
            let from = i;
            if boundary_edges(tags, &mut i, &mut budget).is_none() {
                return Vec::new();
            }
            // The last spline edge's tangents (12/22, 13/23) come after its fit points.
            let mut to = i;
            while tags.get(to).is_some_and(|x| matches!(x.code, 12 | 22 | 13 | 23)) {
                to += 1;
            }
            let body = tags.get(from..to).unwrap_or(&[]);
            // The loop's source count comes next: else an edge took it, or left groups unread.
            let ends_whole = body.first().is_some_and(|x| x.code == 93) && tags.get(to).is_some_and(|x| x.code == 97);
            if ends_whole && body.iter().any(|x| x.code == 72 && matches!(x.i64(), 3 | 4)) && edges_whole(tags, from, &mut budget) {
                out.push((k, body.to_vec()));
            }
        }
        boundary_sources(tags, &mut i);
    }
    out
}

fn seek_code(tags: &[Tag], index: &mut usize, code: i32) {
    while tags.get(*index).is_some_and(|tag| tag.code != code) {
        *index += 1;
    }
}

fn polyline_boundary(tags: &[Tag], index: &mut usize) -> Option<Vec<PolyVertex>> {
    let get = |i: usize| tags.get(i);
    let has_bulge = get(*index).filter(|tag| tag.code == 72).map(Tag::i64).unwrap_or(0) != 0;
    seek_code(tags, index, 93);
    let count = get(*index)?.i64().clamp(0, 1_000_000) as usize;
    *index += 1;
    let mut vertices = Vec::new();
    for _ in 0..count {
        let x = get(*index).filter(|tag| tag.code == 10)?.f64();
        let y = get(*index + 1).filter(|tag| tag.code == 20)?.f64();
        *index += 2;
        let mut bulge = 0.0;
        if has_bulge && get(*index).is_some_and(|tag| tag.code == 42) {
            bulge = get(*index)?.f64();
            *index += 1;
        }
        vertices.push(PolyVertex::with_bulge(Vec2::new(x, y), bulge));
    }
    Some(vertices)
}

/// The edges of an edge path, each read on its own: their points back to back, where each edge's
/// are, and whether an elliptic or spline edge is among them. [`chain::chain`] joins them.
struct EdgePath {
    points: Vec<PolyVertex>,
    edges: Vec<Range<usize>>,
    /// Each edge's number: for a spline edge the [`spline_number`] of its definition, the same
    /// whichever end it is listed from; 0 for the others. A spline read coarsely is its control
    /// points, so two splines with the same ones can be different curves, which this tells apart.
    splines: Vec<u64>,
    sampled_curve: bool,
}

fn boundary_edges(tags: &[Tag], index: &mut usize, budget: &mut EdgeBudget) -> Option<EdgePath> {
    let get = |i: usize| tags.get(i);
    seek_code(tags, index, 93);
    let count = get(*index)?.i64().clamp(0, 1_000_000) as usize;
    *index += 1;
    let (mut points, mut edges, mut splines) = (Vec::new(), Vec::new(), Vec::new());
    let mut edge = Vec::new();
    let mut sampled_curve = false;
    for _ in 0..count {
        seek_code(tags, index, 72);
        let kind = get(*index)?.i64();
        *index += 1;
        let mut number = 0;
        match kind {
            1 => line_edge(tags, index, &mut edge),
            2 => circular_edge(tags, index, &mut edge),
            3 => elliptic_edge(tags, index, &mut edge, budget),
            4 => number = spline_edge(tags, index, &mut edge, budget),
            _ => {}
        }
        sampled_curve |= matches!(kind, 3 | 4) && !edge.is_empty();
        if !edge.is_empty() {
            let start = points.len();
            points.append(&mut edge);
            edges.push(start..points.len());
            splines.push(number);
        }
    }
    Some(EdgePath { points, edges, splines, sampled_curve })
}

/// Whether [`boundary_edges`] takes in all the edge path at `index` (its 93 on) holds. It does not
/// when a group is passed over on the way to an edge (other than a spline's tangents, which the
/// model has no use for), the edge count is past the cap, an edge is of an unknown type or has
/// no points, or an edge is left out when the edges are joined. The same walk, edge by edge.
fn edges_whole(tags: &[Tag], mut index: usize, budget: &mut EdgeBudget) -> bool {
    let index = &mut index;
    seek_code(tags, index, 93);
    let Some(declared) = tags.get(*index).map(Tag::i64) else { return false };
    let count = declared.clamp(0, 1_000_000) as usize;
    if usize::try_from(declared) != Ok(count) {
        return false;
    }
    *index += 1;
    let (mut points, mut edges) = (Vec::new(), Vec::new());
    let mut edge = Vec::new();
    for _ in 0..count {
        let from = *index;
        seek_code(tags, index, 72);
        if tags.get(from..*index).unwrap_or(&[]).iter().any(|x| !matches!(x.code, 12 | 22 | 13 | 23)) {
            return false;
        }
        let Some(kind) = tags.get(*index).map(Tag::i64) else { return false };
        *index += 1;
        match kind {
            1 => line_edge(tags, index, &mut edge),
            2 => circular_edge(tags, index, &mut edge),
            3 => elliptic_edge(tags, index, &mut edge, budget),
            4 => {
                // Its number only matters for telling loops' edges apart, not here.
                spline_edge(tags, index, &mut edge, budget);
            }
            _ => return false,
        }
        if edge.is_empty() {
            return false;
        }
        let start = points.len();
        points.append(&mut edge);
        edges.push(start..points.len());
    }
    let mut left_out = false;
    chain::chain_noting(&points, &edges, &mut left_out);
    !left_out
}

fn edge_value(tags: &[Tag], index: usize) -> f64 {
    tags.get(index).map(Tag::f64).unwrap_or(0.0)
}

fn line_edge(tags: &[Tag], index: &mut usize, vertices: &mut Vec<PolyVertex>) {
    let start = Vec2::new(edge_value(tags, *index), edge_value(tags, *index + 1));
    let end = Vec2::new(edge_value(tags, *index + 2), edge_value(tags, *index + 3));
    *index += 4;
    if vertices.last().is_none_or(|last| !last.p.near(start, 1e-9)) {
        vertices.push(PolyVertex::new(start));
    }
    vertices.push(PolyVertex::new(end));
}

fn circular_edge(tags: &[Tag], index: &mut usize, vertices: &mut Vec<PolyVertex>) {
    let center = Vec2::new(edge_value(tags, *index), edge_value(tags, *index + 1));
    let radius = edge_value(tags, *index + 2);
    let start_angle = edge_value(tags, *index + 3).to_radians();
    let end_angle = edge_value(tags, *index + 4).to_radians();
    let ccw = tags.get(*index + 5).map(Tag::i64).unwrap_or(1) != 0;
    *index += 6;
    let (start, end) = if ccw { (start_angle, end_angle) } else { (-start_angle, -end_angle) };
    let start_point = Vec2::polar(center, radius, start);
    let end_point = Vec2::polar(center, radius, end);
    let sweep = if ccw { cadcraft_geom::ccw_sweep(start, end) } else { -cadcraft_geom::ccw_sweep(end, start) };
    if vertices.last().is_none_or(|last| !last.p.near(start_point, 1e-9)) {
        vertices.push(PolyVertex::new(start_point));
    }
    // A full circle needs two bulges because one bulge cannot span coincident endpoints.
    let full = (sweep.abs() - std::f64::consts::TAU).abs() < 1e-9;
    let bulge = cadcraft_geom::arc_to_bulge(if full { sweep / 2.0 } else { sweep });
    if let Some(last) = vertices.last_mut() {
        last.bulge = bulge;
    }
    if full {
        vertices.push(PolyVertex::with_bulge(Vec2::polar(center, radius, start + sweep / 2.0), bulge));
    }
    vertices.push(PolyVertex::new(end_point));
}

/// Most points an elliptic edge is read as once the curve-point allowance is spent: about as many
/// as the edge has groups.
const COARSE_ELLIPSE_POINTS: u32 = 8;

/// HATCH groups 50/51 are circular ray angles; an ellipse uses eccentric parameters.
/// Keep the same revolution so full turns and negative angles retain their sweep.
fn ellipse_parameter(angle: f64, ratio: f64) -> f64 {
    if ratio == 1.0 || !(ratio > 0.0 && ratio.is_finite() && angle.is_finite()) {
        return angle;
    }
    let param = angle.sin().atan2(ratio * angle.cos());
    param + ((angle - param) / std::f64::consts::TAU).round() * std::f64::consts::TAU
}

fn elliptic_edge(tags: &[Tag], index: &mut usize, vertices: &mut Vec<PolyVertex>, budget: &mut EdgeBudget) {
    let center = Vec2::new(edge_value(tags, *index), edge_value(tags, *index + 1));
    let major = Vec2::new(edge_value(tags, *index + 2), edge_value(tags, *index + 3));
    let ratio = edge_value(tags, *index + 4);
    let start_angle = ellipse_parameter(edge_value(tags, *index + 5).to_radians(), ratio);
    let end_angle = ellipse_parameter(edge_value(tags, *index + 6).to_radians(), ratio);
    let ccw = tags.get(*index + 7).filter(|tag| tag.code == 73).map(Tag::i64).unwrap_or(1) != 0;
    *index += 8;
    let (start, end) = if ccw { (start_angle, end_angle) } else { (-end_angle, -start_angle) };
    let ellipse = cadcraft_geom::Ellipse { center, major, ratio, start, end };
    let mut points = Vec::new();
    if budget.sample() {
        ellipse.tessellate(major.len() * 1e-3, &mut points);
        budget.spend(points.len());
    } else {
        let sweep = ellipse.sweep();
        points.extend((0..=COARSE_ELLIPSE_POINTS).map(|k| ellipse.at_param(start + sweep * f64::from(k) / f64::from(COARSE_ELLIPSE_POINTS))));
    }
    if !ccw {
        points.reverse();
    }
    let skip = usize::from(vertices.last().zip(points.first()).is_some_and(|(last, point)| last.p.near(*point, 1e-9)));
    vertices.extend(points.into_iter().skip(skip).map(PolyVertex::new));
}

/// Reads a spline edge into `vertices`; its number is that of [`spline_number`].
fn spline_edge(tags: &[Tag], index: &mut usize, vertices: &mut Vec<PolyVertex>, budget: &mut EdgeBudget) -> u64 {
    let get = |i: usize| tags.get(i);
    let mut degree = 3;
    let (mut knot_count, mut control_count) = (0, 0);
    while let Some(tag) = get(*index).filter(|tag| matches!(tag.code, 94 | 73 | 74 | 95 | 96)) {
        let count = tag.i64().clamp(0, 100_000) as usize;
        match tag.code {
            94 => degree = count.clamp(1, 10),
            95 => knot_count = count,
            96 => control_count = count,
            _ => {}
        }
        *index += 1;
    }
    let mut knots = Vec::new();
    while knots.len() < knot_count && get(*index).is_some_and(|tag| tag.code == 40) {
        knots.push(edge_value(tags, *index));
        *index += 1;
    }
    let (mut control, mut weights) = (Vec::new(), Vec::new());
    while control.len() < control_count && get(*index).is_some_and(|tag| tag.code == 10) {
        control.push(Vec2::new(edge_value(tags, *index), edge_value(tags, *index + 1)));
        *index += 2;
        if get(*index).is_some_and(|tag| tag.code == 42) {
            weights.push(edge_value(tags, *index));
            *index += 1;
        }
    }
    // Fit points are counted by a 97 only when 11-groups follow it (DXF 2010+).
    // Before that the first 97 after the control points is the boundary-source
    // count read by [`boundary_sources`]: consuming it here would lose the
    // loop's sources (and with them, through the DWG bridge, its associativity).
    // Followed by the next edge (72) or a tangent (12, 13), it is a fit count of 0.
    let mut fit = Vec::new();
    let is_fit_count = get(*index).is_some_and(|tag| tag.code == 97) && matches!(get(*index + 1).map(|tag| tag.code), Some(11 | 12 | 13 | 72 | 97));
    if is_fit_count {
        let count = get(*index).map(Tag::i64).unwrap_or(0).clamp(0, 100_000) as usize;
        *index += 1;
        while fit.len() < count && get(*index).is_some_and(|tag| tag.code == 11) {
            fit.push(Vec2::new(edge_value(tags, *index), edge_value(tags, *index + 1)));
            *index += 2;
        }
    }
    if weights.len() != control.len() {
        weights.clear();
    }
    let number = spline_number(degree, &knots, &control, &weights, &fit);
    let spline = Spline { degree, knots, control, weights, ..Spline::default() };
    // Past the allowance the edge is its control polygon (or fit points): no more points than
    // the file gives. Its ends are the curve's own, which an unclamped knot vector takes off the
    // first and last control point: whether the loop closes depends on them.
    if !budget.sample() {
        let ends = spline.is_valid().then(|| spline.domain()).map(|(from, to)| (spline.eval(from), spline.eval(to)));
        let mut points = if spline.control.is_empty() { fit } else { spline.control };
        if let Some((start, end)) = ends {
            if let Some(first) = points.first_mut() {
                *first = start;
            }
            if let Some(last) = points.last_mut() {
                *last = end;
            }
        }
        let skip = usize::from(vertices.last().zip(points.first()).is_some_and(|(last, point)| last.p.near(*point, 1e-9)));
        vertices.extend(points.into_iter().skip(skip).map(PolyVertex::new));
        return number;
    }
    let spline = if spline.is_valid() {
        spline
    } else if spline.control.is_empty() && fit.len() > 1 {
        Spline::from_fit_points(&fit)
    } else {
        Spline::from_control(spline.control, degree)
    };
    let points = spline.tessellate(1e-3);
    budget.spend(points.len());
    let skip = usize::from(vertices.last().zip(points.first()).is_some_and(|(last, point)| last.p.near(*point, 1e-9)));
    vertices.extend(points.into_iter().skip(skip).map(PolyVertex::new));
    number
}

/// A number for a spline's definition (degree, knots, control points, weights, fit points) that
/// is the same listed from either end: the definition of the same curve turned around (its
/// points, weights and fit points in reverse order, its knots mirrored) has the same number.
/// Two definitions with other weights or knots have different numbers. It is never 0, which is
/// what an edge that is no spline has.
///
/// A knot is taken as its place in the curve's own parameter range (from the knot as many in as
/// the degree to the one as many from the end), to a billionth of it. A file that lists a curve
/// from its other end rounds its mirrored knots, so they are not the same bits, and a knot far
/// outside the range can't blur the others: they are compared where the curve is.
fn spline_number(degree: usize, knots: &[f64], control: &[Vec2], weights: &[f64], fit: &[Vec2]) -> u64 {
    // Adding 0 makes one zero of 0 and -0.
    let bits = |v: f64| (v + 0.0).to_bits();
    let (low, high) = (knots.first().copied().unwrap_or(0.0), knots.last().copied().unwrap_or(0.0));
    let (from, to) = match (knots.get(degree), knots.len().checked_sub(degree + 1).and_then(|last| knots.get(last))) {
        (Some(&from), Some(&to)) if to > from => (from, to),
        _ => (low, high),
    };
    let span = to - from;
    let place = |knot: f64, turned: bool| {
        let at = if span.is_finite() && span > 0.0 { (knot - from) / span } else { knot };
        let at = if turned { 1.0 - at } else { at };
        // Saturates for a knot far outside the range, and a NaN is 0.
        (at * 1e9).round() as i64 as u64
    };
    let sequence = |turned: bool| {
        let each = |len: usize| -> Vec<usize> { if turned { (0..len).rev().collect() } else { (0..len).collect() } };
        let mut out = vec![degree as u64];
        out.extend(each(knots.len()).into_iter().map(|k| place(knots[k], turned)));
        for points in [control, fit] {
            out.push(points.len() as u64);
            out.extend(each(points.len()).into_iter().flat_map(|p| [bits(points[p].x), bits(points[p].y)]));
        }
        out.push(weights.len() as u64);
        out.extend(each(weights.len()).into_iter().map(|w| bits(weights[w])));
        out
    };
    let number = sequence(false).min(sequence(true)).into_iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, v| (hash ^ v).wrapping_mul(0x0100_0000_01b3));
    number.max(1)
}

fn boundary_sources(tags: &[Tag], index: &mut usize) -> Vec<Handle> {
    let get = |i: usize| tags.get(i);
    let mut sources = Vec::new();
    for _ in 0..2 {
        while get(*index).is_some_and(|tag| !matches!(tag.code, 97 | 92 | 75)) {
            *index += 1;
        }
        if get(*index).is_none_or(|tag| tag.code != 97) {
            break;
        }
        let count = get(*index).map(Tag::i64).unwrap_or(0).clamp(0, MAX_HATCH_SOURCES as i64) as usize;
        *index += 1;
        if get(*index).is_some_and(|tag| !matches!(tag.code, 330 | 92 | 75)) {
            continue;
        }
        while sources.len() < count
            && let Some(tag) = get(*index).filter(|tag| tag.code == 330)
        {
            sources.extend(Handle::parse_hex(&tag.str()).filter(|handle| handle.0 != 0));
            *index += 1;
        }
        break;
    }
    sources
}

/// Upper bound on the source boundary objects of one HATCH loop.
const MAX_HATCH_SOURCES: usize = 4096;

/// Upper bounds on a HATCH's pattern definition lines and on the dashes of one line.
const MAX_PATTERN_LINES: usize = 1024;

const MAX_PATTERN_DASHES: usize = 256;

/// The pattern definition lines of a HATCH (groups 78, then per line 53 angle, 43/44 base
/// point, 45/46 offset, 79 dash count, 49 dash lengths). A file holds them as drawn: scaled,
/// rotated with the hatch and the offset as a world vector. They are kept the library's way
/// (unit scale, no hatch rotation, base point relative to the hatch origin, offset as shift
/// along the line and spacing), which the writer and the renderer turn back. Lines with
/// non-finite values are skipped.
fn pattern_definition(tags: &[Tag], scale: f64, angle: f64, origin: Vec2) -> Vec<cadcraft_doc::library::PatternLine> {
    let Some(at) = tags.iter().position(|x| x.code == 78) else { return Vec::new() };
    let scale = cadcraft_doc::library::effective_hatch_pattern_scale(scale);
    let angle = if angle.is_finite() { angle } else { 0.0 };
    // Raw lines: angle (degrees), base, offset, dashes.
    let mut raw: Vec<(f64, Vec2, Vec2, Vec<f64>)> = Vec::new();
    for x in tags.iter().skip(at + 1) {
        let cur = raw.last_mut();
        match (x.code, cur) {
            (53, _) => {
                if raw.len() >= MAX_PATTERN_LINES {
                    break;
                }
                raw.push((x.f64(), Vec2::ZERO, Vec2::ZERO, Vec::new()));
            }
            (43, Some(l)) => l.1.x = x.f64(),
            (44, Some(l)) => l.1.y = x.f64(),
            (45, Some(l)) => l.2.x = x.f64(),
            (46, Some(l)) => l.2.y = x.f64(),
            (79, Some(_)) => {}
            (49, Some(l)) => {
                if l.3.len() < MAX_PATTERN_DASHES {
                    l.3.push(x.f64());
                }
            }
            _ => break,
        }
    }
    raw.into_iter()
        .filter(|(a, b, o, d)| a.is_finite() && b.is_finite() && o.is_finite() && d.iter().all(|v| v.is_finite()))
        .map(|(a, base, offset, dashes)| {
            let local = (base - origin).rotate(-angle) * (1.0 / scale);
            let delta = offset.rotate(-a.to_radians()) * (1.0 / scale);
            let derived_dashes: Vec<f64> = dashes.iter().map(|d| d / scale).collect();
            let derived = (a - angle.to_degrees(), (local.x, local.y), (delta.x, delta.y), derived_dashes.clone());
            // Remember the file's own numbers (#4586). A mirrored-OCS hatch mirrors them with its
            // lines after this (`mirror_pattern_lines`).
            let file = cadcraft_doc::library::FileLine {
                angle_deg: a,
                base: (base.x, base.y),
                offset: (offset.x, offset.y),
                dashes,
                derived: derived.clone(),
                hatch_angle: angle,
                hatch_scale: scale,
                hatch_origin: (origin.x, origin.y),
            };
            cadcraft_doc::library::PatternLine { angle: derived.0, origin: derived.1, delta: derived.2, dashes: derived_dashes, file: Some(file) }
        })
        .collect()
}

/// The pattern lines of a hatch read in a mirrored OCS (extrusion (0,0,-1)) turned into the world
/// frame its boundary was mirrored into: each line as the file drew it (angle, base point and
/// offset at hatch angle `ocs_angle`) is mirrored in x, then kept the library's way for the
/// mirrored hatch angle `world_angle`. Without this, lines at an angle other than the hatch's
/// kept their unmirrored direction and position against a mirrored boundary (issue #3120).
/// The file's own numbers are mirrored too (angle 180 - a, x negated; only the angle's subtraction
/// rounds), so an unedited line writes back what was read, not numbers worked out again, which
/// drift in the last digit (#5697).
pub(super) fn mirror_pattern_lines(lines: &mut [cadcraft_doc::library::PatternLine], origin: Vec2, scale: f64, ocs_angle: f64, world_angle: f64) {
    // The same fallbacks as `pattern_definition` used when it stored the lines.
    let scale = if scale.is_finite() && scale > 1e-9 { scale } else { 1.0 };
    let ocs_angle = if ocs_angle.is_finite() { ocs_angle } else { 0.0 };
    let world_angle = if world_angle.is_finite() { world_angle } else { 0.0 };
    let mirror = |v: Vec2| Vec2::new(-v.x, v.y);
    for line in lines {
        let file_angle = line.angle.to_radians() + ocs_angle;
        let base = mirror(origin + Vec2::new(line.origin.0, line.origin.1).rotate(ocs_angle) * scale);
        let offset = mirror(Vec2::new(line.delta.0, line.delta.1).rotate(file_angle) * scale);
        let angle = std::f64::consts::PI - file_angle;
        let local = (base - origin).rotate(-world_angle) * (1.0 / scale);
        let delta = offset.rotate(-angle) * (1.0 / scale);
        line.angle = (angle - world_angle).to_degrees();
        line.origin = (local.x, local.y);
        line.delta = (delta.x, delta.y);
        line.file = line.file.take().map(|f| cadcraft_doc::library::FileLine {
            angle_deg: 180.0 - f.angle_deg,
            base: (-f.base.0, f.base.1),
            offset: (-f.offset.0, f.offset.1),
            derived: (line.angle, line.origin, line.delta, line.dashes.clone()),
            hatch_angle: world_angle,
            ..f
        });
    }
}

/// Hatch origin and background colour from `CADCRAFT` xdata: `1000 HATCH`, `1011` origin,
/// `1000` background colour name (empty for none). Defaults when absent.
fn hatch_xdata(tags: &[Tag]) -> (Vec2, Option<Color>) {
    let x = crate::dxf_ext::xdata(tags, crate::dxf_ext::APP);
    let Some(at) = x.windows(2).position(|w| matches!(w, [m, o] if m.code == 1000 && m.str() == "HATCH" && o.code == 1011)) else {
        return (Vec2::ZERO, None);
    };
    let val = |k: usize, code: i32| x.get(at + k).filter(|t| t.code == code);
    let coord = |k: usize, code: i32| val(k, code).map(Tag::f64).filter(|v| v.is_finite()).unwrap_or(0.0);
    let origin = Vec2::new(coord(1, 1011), coord(2, 1021));
    (origin, val(4, 1000).and_then(|t| Color::parse(&t.str())))
}

/// Gradient values missing from a file fall back to the GRADIENT command's defaults.
fn default_gradient() -> Gradient {
    Gradient { name: "LINEAR".into(), color1: Color::Index(5), color2: Color::Index(7), angle: 0.0, centered: true }
}

/// A hatch's gradient fill: the native groups when present (another program may have edited
/// them), otherwise CADCraft's `GRADIENT` xdata (kept by R2000 files and DWG conversions).
fn gradient(tags: &[Tag]) -> Option<Gradient> {
    if tags.iter().any(|x| x.code == 450) { native_gradient(tags) } else { xdata_gradient(tags) }
}

/// `CADCRAFT` xdata: `1000 GRADIENT`, then name, 1040 angle, 1070 centered, colour 1 and 2 names.
fn xdata_gradient(tags: &[Tag]) -> Option<Gradient> {
    let x = crate::dxf_ext::xdata(tags, crate::dxf_ext::APP);
    let at = x.iter().position(|t| t.code == 1000 && t.str() == "GRADIENT")?;
    let o = x.get(at + 1..).unwrap_or(&[]);
    let d = default_gradient();
    let strs: Vec<String> = o.iter().filter(|t| t.code == 1000).take(3).map(Tag::str).collect();
    let color = |i: usize, d: Color| strs.get(i).and_then(|s| Color::parse(s)).unwrap_or(d);
    Some(Gradient {
        name: strs.first().cloned().unwrap_or(d.name),
        color1: color(1, d.color1),
        color2: color(2, d.color2),
        angle: o.iter().find(|t| t.code == 1040).map(Tag::f64).filter(|a| a.is_finite()).unwrap_or(d.angle),
        centered: o.iter().find(|t| t.code == 1070).map_or(d.centered, |t| t.i64() != 0),
    })
}

/// DXF Reference HATCH groups 450–470, when 450 says gradient. Each 463 starts a colour record
/// whose 63 (ACI) and 421 (true colour) groups follow.
fn native_gradient(tags: &[Tag]) -> Option<Gradient> {
    let start = tags.iter().position(|x| x.code == 450)?;
    if tags.get(start)?.i64() != 1 {
        return None;
    }
    let mut g = default_gradient();
    // Per colour record: (ACI, true colour); a true colour wins over its ACI fallback.
    let mut colors: [(Option<Color>, Option<Rgb>); 2] = [(None, None); 2];
    let mut slot: Option<usize> = None;
    for x in tags.iter().skip(start + 1).take_while(|x| x.code != 1001) {
        let rec = slot.and_then(|s| colors.get_mut(s));
        match x.code {
            460 => g.angle = Some(x.f64()).filter(|a| a.is_finite()).unwrap_or(0.0),
            461 => g.centered = x.f64().abs() < 1e-9,
            463 => slot = Some(slot.map_or(0, |s| s.saturating_add(1))),
            63 => {
                if let Some(r) = rec {
                    r.0 = Some(Color::from_aci(i16::try_from(x.i64()).unwrap_or(256)));
                }
            }
            421 => {
                if let Some(r) = rec {
                    r.1 = Some(Rgb::from_u32(u32::try_from(x.i64() & 0xff_ffff).unwrap_or(0)));
                }
            }
            470 => g.name = x.str(),
            _ => {}
        }
    }
    let [c1, c2] = colors;
    let pick = |(aci, rgb): (Option<Color>, Option<Rgb>), d: Color| rgb.map(Color::True).or(aci).unwrap_or(d);
    g.color1 = pick(c1, g.color1);
    g.color2 = pick(c2, g.color2);
    Some(g)
}
