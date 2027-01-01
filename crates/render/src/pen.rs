//! Plot style line ends, line joins and fill patterns ([`Pen`]).
//!
//! While a display list is built with a plot style table, every line and filled area records the
//! end, join and fill style of the style it prints with ([`crate::DisplayList::pens`]). [`apply`] then
//! turns them into plain geometry once the size on paper is known, so every writer (PDF, SVG,
//! PNG, the screen) draws them without knowing about plot styles:
//!
//! - a line wider than [`WIDE_MM`] on paper whose style sets an end or join style becomes the
//!   filled outline of the stroke, with butt, square, round or diamond ends and miter, bevel,
//!   round or diamond joins. "Use object" ends and joins stay round, as lines are drawn anyway;
//! - a filled area whose style sets a fill pattern is filled with that pattern instead.
//!
//! The patterns are CADCraft's own definitions, measured in millimetres on paper and anchored to
//! the paper origin. Layouts apply them while building (paper units are known); a model-space
//! plot applies them once its plot scale is known.
//!
//! This geometry is made after the build, outside its budgets, so the list stops at the build's
//! point limit, [`MAX_DISPLAY_POINTS`] (see [`apply`]).

use cadcraft_doc::{EndStyle, FillStyle, JoinStyle};
use cadcraft_geom::Vec2;

use crate::display::DPrim;
use crate::{DisplayList, Kind, MAX_DISPLAY_POINTS};

/// End, join and fill style a primitive prints with (all "use object" when no plot style table
/// is applied).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pen {
    pub end: EndStyle,
    pub join: JoinStyle,
    pub fill: FillStyle,
}

impl Pen {
    /// Pen of a plot style.
    pub fn of(s: &cadcraft_doc::PlotStyle) -> Pen {
        Pen { end: s.end, join: s.join, fill: s.fill }
    }
    /// Whether [`apply`] has nothing to do for this pen.
    pub fn is_object(&self) -> bool {
        *self == Pen::default()
    }
    /// End or join styles that change how a wide line is drawn.
    pub(crate) fn shapes_lines(&self) -> bool {
        self.end != EndStyle::Object || self.join != JoinStyle::Object
    }
    /// A fill pattern that replaces a solid fill.
    fn patterned(&self) -> bool {
        !matches!(self.fill, FillStyle::Object | FillStyle::Solid)
    }
}

/// Lines up to this width on paper (mm) are drawn as plain strokes: their ends and joins are too
/// small to see.
pub const WIDE_MM: f32 = 0.25;

/// Repeat distance of the fill patterns on paper (mm).
pub const PATTERN_MM: f64 = 1.0;

/// Pattern cells visited per display list; past it the remaining areas stay solid (huge areas at
/// a tiny plot scale would otherwise produce unbounded geometry).
pub const MAX_PATTERN_CELLS: usize = 2_000_000;

/// Miters longer than this many half widths are drawn bevelled (as PDF's default miter limit).
pub(crate) const MITER_LIMIT: f64 = 10.0;

/// Segments of a half circle (round ends and joins).
const ROUND_STEPS: usize = 12;

/// Turn the pens of `list` into geometry for output where one drawing unit is `mm_per_unit`
/// millimetres on paper. Lines with end or join styles become filled outlines and patterned
/// fills become the pattern's pieces. Each primitive stays one primitive (same order, handle and
/// colour) and the pens are used up, so applying twice changes nothing.
///
/// The build's budgets don't count this geometry, and a 2-point line with round ends becomes 78
/// triangle corners, so the list holds at most [`MAX_DISPLAY_POINTS`] points: from the first
/// primitive whose geometry doesn't fit, the primitives left keep their plain line or solid fill
/// and the list is marked truncated. A patterned fill that needs more than the [`MAX_PATTERN_CELLS`]
/// cells left stays solid and marks the list the same way. Without the limit a wide-line plot
/// style on a list near the budget made more points than the web build can allocate (#1603).
pub fn apply(list: &mut DisplayList, mm_per_unit: f64) {
    apply_within(list, mm_per_unit, MAX_DISPLAY_POINTS);
}

/// [`apply`] with the list holding at most `max_points` points (polyline vertices and triangle
/// corners): the build's own limit, less in tests.
pub(crate) fn apply_within(list: &mut DisplayList, mm_per_unit: f64, max_points: usize) {
    let pens = std::mem::take(&mut list.pens);
    let mut budget = MAX_PATTERN_CELLS;
    apply_pens(list, &pens, mm_per_unit, max_points, &mut budget);
}

/// [`apply_within`] with `pens` apart from the list (they are not taken from it), and `budget` the
/// pattern cells the list has left (see [`MAX_PATTERN_CELLS`]). Returns the primitives it
/// replaced, as they were, with their indices: their own points stay in the list.
pub(crate) fn apply_pens(list: &mut DisplayList, pens: &[Pen], mm_per_unit: f64, max_points: usize, budget: &mut usize) -> Vec<(usize, DPrim)> {
    let mut replaced = Vec::new();
    if !(mm_per_unit.is_finite() && mm_per_unit > 0.0) {
        return replaced;
    }
    for (i, pen) in pens.iter().enumerate() {
        let Some(p) = list.prims.get(i).copied() else { break };
        let room = max_points.saturating_sub(list.verts.len().saturating_add(list.tris.len()));
        let out = match geometry(list, &p, pen, mm_per_unit, budget, room) {
            Ok(out) => out,
            // The pattern takes more cells than are left: the fill stays solid, and the list says
            // its plot style detail is missing. A fill that can't be patterned at all (no usable
            // pitch) has no detail to lose.
            Err(Refused::Cells) => {
                list.truncated = true;
                list.left_out = true;
                continue;
            }
            Err(Refused::Input) => continue,
        };
        if out.full {
            list.truncated = true;
            list.left_out = true;
            break;
        }
        let tris = out.pts;
        let (Ok(start), Ok(len)) = (u32::try_from(list.tris.len()), u32::try_from(tris.len())) else { continue };
        if start.checked_add(len).is_none() {
            continue;
        }
        let Some(prim) = list.prims.get_mut(i) else { break };
        replaced.push((i, *prim));
        prim.kind = Kind::Tris;
        prim.start = start;
        prim.len = len;
        prim.lw = 0.0;
        list.tris.extend_from_slice(&tris);
    }
    replaced
}

/// The geometry `pen` draws primitive `p` of `list` with, as triangle corners, making at most
/// `max` of them (see [`Out`]): a wide line's outline with its ends and joins, or a fill's
/// pattern. [`Refused::Input`] when the pen draws `p` as it is, [`Refused::Cells`] when its
/// pattern would take more than the `budget` of cells left (drawn solid). `mm_per_unit` is finite
/// and positive.
pub(crate) fn geometry(list: &DisplayList, p: &DPrim, pen: &Pen, mm_per_unit: f64, budget: &mut usize, max: usize) -> Result<Out, Refused> {
    if !shapes(p, pen) {
        return Err(Refused::Input);
    }
    match p.kind {
        Kind::Polyline => {
            let hw = f64::from(p.lw) / 2.0 / mm_per_unit;
            Ok(stroke_within(list.points(p), hw, pen.end, pen.join, max))
        }
        Kind::Tris => pattern_within(list.points(p), pen.fill, PATTERN_MM / mm_per_unit, budget, max),
        _ => Err(Refused::Input),
    }
}

/// Whether `pen` draws primitive `p` with geometry of its own (see [`geometry`]): a line wider
/// than [`WIDE_MM`] whose style sets an end or join style, or a fill with a pattern.
pub(crate) fn shapes(p: &DPrim, pen: &Pen) -> bool {
    match p.kind {
        Kind::Polyline => pen.shapes_lines() && p.lw > WIDE_MM,
        Kind::Tris => pen.patterned(),
        _ => false,
    }
}

/// Triangle corners being made, at most `max` of them: a triangle past it is left out and `full`
/// set, and the caller keeps the primitive as it was.
pub(crate) struct Out {
    pub(crate) pts: Vec<Vec2>,
    max: usize,
    pub(crate) full: bool,
}

impl Out {
    fn within(max: usize) -> Out {
        Out { pts: Vec::new(), max, full: false }
    }
}

/// Push triangle `a b c` counter-clockwise (so overlapping pieces fill as a union under the
/// non-zero rule); degenerate ones are dropped.
fn tri(out: &mut Out, a: Vec2, b: Vec2, c: Vec2) {
    let area = (b - a).cross(c - a);
    if !area.is_finite() || area.abs() <= 1e-300 {
        return;
    }
    if out.pts.len().saturating_add(3) > out.max {
        out.full = true;
    } else if area > 0.0 {
        out.pts.extend_from_slice(&[a, b, c]);
    } else {
        out.pts.extend_from_slice(&[a, c, b]);
    }
}

/// Fan of the arc around `c` from `from` to `to` (radius `r`), turning the short way.
fn round_fan(out: &mut Out, c: Vec2, r: f64, from: Vec2, to: Vec2) {
    let a0 = from.y.atan2(from.x);
    let mut sweep = to.y.atan2(to.x) - a0;
    while sweep > std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    }
    while sweep < -std::f64::consts::PI {
        sweep += std::f64::consts::TAU;
    }
    let steps = ((sweep.abs() / std::f64::consts::PI * ROUND_STEPS as f64).ceil() as usize).clamp(1, ROUND_STEPS * 2);
    let mut prev = c + Vec2::from_angle(a0) * r;
    for k in 1..=steps {
        let q = c + Vec2::from_angle(a0 + sweep * k as f64 / steps as f64) * r;
        tri(out, c, prev, q);
        prev = q;
    }
}

/// Triangles of the outline of a line through `pts`, `hw` half width, with `end` caps and `join`
/// corners ("use object" = round). A polyline whose last point is its first is closed: joins all
/// round, no ends.
pub fn stroke(pts: &[Vec2], hw: f64, end: EndStyle, join: JoinStyle) -> Vec<Vec2> {
    stroke_within(pts, hw, end, join, usize::MAX).pts
}

/// [`stroke`], making at most `max` triangle corners (see [`Out`]).
fn stroke_within(pts: &[Vec2], hw: f64, end: EndStyle, join: JoinStyle, max: usize) -> Out {
    let mut out = Out::within(max);
    if !(hw.is_finite() && hw > 0.0) {
        return out;
    }
    let eps = hw * 1e-9;
    let mut v: Vec<Vec2> = Vec::with_capacity(pts.len());
    for p in pts.iter().filter(|p| p.is_finite()) {
        if v.last().is_none_or(|l| !l.near(*p, eps)) {
            v.push(*p);
        }
    }
    let closed = v.len() > 2 && v.first().zip(v.last()).is_some_and(|(a, b)| a.near(*b, eps));
    if closed {
        v.pop();
    }
    let n = v.len();
    let Some(first) = v.first().copied() else { return out };
    if n == 1 {
        // A dot: both ends' caps back to back.
        cap(&mut out, first, Vec2::X, hw, end);
        cap(&mut out, first, -Vec2::X, hw, end);
        return out;
    }
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let (Some(a), Some(b)) = (v.get(i).copied(), v.get((i + 1) % n).copied()) else { continue };
        let nrm = (b - a).normalized().perp() * hw;
        tri(&mut out, a + nrm, a - nrm, b - nrm);
        tri(&mut out, a + nrm, b - nrm, b + nrm);
    }
    let corners = if closed { 0..n } else { 1..n - 1 };
    for i in corners {
        let (Some(p), Some(c), Some(q)) = (v.get((i + n - 1) % n).copied(), v.get(i).copied(), v.get((i + 1) % n).copied()) else {
            continue;
        };
        corner(&mut out, c, (c - p).normalized(), (q - c).normalized(), hw, join);
    }
    if !closed && let (Some(a), Some(a1), Some(b0), Some(b)) = (v.first(), v.get(1), v.get(n - 2), v.last()) {
        cap(&mut out, *a, (*a - *a1).normalized(), hw, end);
        cap(&mut out, *b, (*b - *b0).normalized(), hw, end);
    }
    out
}

/// The cap at end point `p` of a line leaving it in unit direction `out_dir`.
fn cap(out: &mut Out, p: Vec2, out_dir: Vec2, hw: f64, end: EndStyle) {
    let n = out_dir.perp() * hw;
    match end {
        EndStyle::Butt => {}
        EndStyle::Square => {
            let f = out_dir * hw;
            tri(out, p + n, p - n, p - n + f);
            tri(out, p + n, p - n + f, p + n + f);
        }
        EndStyle::Diamond => tri(out, p + n, p - n, p + out_dir * hw),
        EndStyle::Round | EndStyle::Object => round_fan(out, p, hw, n, -n),
    }
}

/// The corner at `c` between a segment arriving in direction `d0` and one leaving in `d1`.
fn corner(out: &mut Out, c: Vec2, d0: Vec2, d1: Vec2, hw: f64, join: JoinStyle) {
    let turn = d0.cross(d1);
    if turn.abs() <= 1e-12 && d0.dot(d1) > 0.0 {
        return; // straight on
    }
    // The outer side of the turn: right of a left turn, left of a right turn.
    let side = if turn > 0.0 { -1.0 } else { 1.0 };
    let n0 = d0.perp() * (hw * side);
    let n1 = d1.perp() * (hw * side);
    let (o0, o1) = (c + n0, c + n1);
    let bis = (n0 + n1).normalized();
    // Distance from the corner to the miter tip, in half widths.
    let cos_half = bis.dot(n0) / hw;
    let miter = if cos_half > 1e-9 { 1.0 / cos_half } else { f64::INFINITY };
    match join {
        JoinStyle::Bevel => tri(out, c, o0, o1),
        JoinStyle::Miter if miter <= MITER_LIMIT => {
            let tip = c + bis * (hw * miter);
            tri(out, c, o0, tip);
            tri(out, c, tip, o1);
        }
        JoinStyle::Miter => tri(out, c, o0, o1),
        JoinStyle::Diamond => {
            // A point one half width out along the bisector, like a diamond end.
            tri(out, c, o0, o1);
            tri(out, o0, c + bis * hw, o1);
        }
        JoinStyle::Round | JoinStyle::Object => round_fan(out, c, hw, n0, n1),
    }
}

/// A family of pattern cells: bands across `a` (`width` wide every `pitch`), crossed with bands
/// across `b` when given; `checker` keeps every other cell of the grid.
struct Grid {
    a: Vec2,
    b: Option<Vec2>,
    pitch: f64,
    width: f64,
    checker: bool,
}

/// The cell families of a fill pattern with repeat distance `p` (drawing units).
fn grids(fill: FillStyle, p: f64) -> Vec<Grid> {
    let g = |a: Vec2, b: Option<Vec2>, pitch: f64, width: f64| Grid { a, b, pitch, width, checker: false };
    let r = std::f64::consts::FRAC_1_SQRT_2;
    match fill {
        FillStyle::Object | FillStyle::Solid => Vec::new(),
        FillStyle::HorizontalBars => vec![g(Vec2::Y, None, p, p / 3.0)],
        FillStyle::VerticalBars => vec![g(Vec2::X, None, p, p / 3.0)],
        // Bands across (1, -1) run like `/`, across (1, 1) like `\`.
        FillStyle::SlantRight => vec![g(Vec2::new(r, -r), None, p, p / 3.0)],
        FillStyle::SlantLeft => vec![g(Vec2::new(r, r), None, p, p / 3.0)],
        FillStyle::Crosshatch => vec![g(Vec2::Y, None, p, p / 5.0), g(Vec2::X, None, p, p / 5.0)],
        FillStyle::SquareDots => vec![g(Vec2::X, Some(Vec2::Y), p / 2.0, p / 5.0)],
        FillStyle::Checkerboard => vec![Grid { checker: true, ..g(Vec2::X, Some(Vec2::Y), p / 2.0, p / 2.0) }],
        FillStyle::Diamonds => vec![g(Vec2::new(r, r), Some(Vec2::new(r, -r)), p * 0.7, p * 0.35)],
    }
}

/// Keep the part of convex polygon `poly` where `dot(n, p) >= c`.
fn clip_half(poly: &[Vec2], n: Vec2, c: f64) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    let Some(mut prev) = poly.last().copied() else { return out };
    let mut dp = n.dot(prev) - c;
    for &q in poly {
        let dq = n.dot(q) - c;
        if (dp >= 0.0) != (dq >= 0.0) {
            let t = dp / (dp - dq);
            out.push(prev + (q - prev) * t);
        }
        if dq >= 0.0 {
            out.push(q);
        }
        prev = q;
        dp = dq;
    }
    out
}

/// Range of band indices across `axis` that a triangle can touch.
fn band_range(t: &[Vec2; 3], axis: Vec2, pitch: f64) -> Option<(f64, f64)> {
    let (lo, hi) = t.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(axis.dot(*p)), hi.max(axis.dot(*p))));
    let (a, b) = ((lo / pitch).floor() - 1.0, (hi / pitch).floor());
    (a.is_finite() && b.is_finite()).then_some((a, b))
}

/// The pieces of the triangles `tris` covered by `fill`'s pattern at repeat distance `pitch`, or
/// `None` (draw solid) when the pattern would take more than the remaining `budget` of cells.
pub fn pattern(tris: &[Vec2], fill: FillStyle, pitch: f64, budget: &mut usize) -> Option<Vec<Vec2>> {
    pattern_within(tris, fill, pitch, budget, usize::MAX).ok().map(|out| out.pts)
}

/// Why there is no pen geometry (see [`geometry`]), and the primitive stays as it is.
pub(crate) enum Refused {
    /// The fill pattern would take more than the cells left.
    Cells,
    /// The pen draws the primitive as it is, or the pattern's pitch is not a positive finite
    /// number.
    Input,
}

/// [`pattern`], making at most `max` triangle corners (see [`Out`]). Once a triangle doesn't fit,
/// it stops with `full` set, before a later triangle can run out of cells and return `Refused::Cells`.
fn pattern_within(tris: &[Vec2], fill: FillStyle, pitch: f64, budget: &mut usize, max: usize) -> Result<Out, Refused> {
    if !(pitch.is_finite() && pitch > 0.0) {
        return Err(Refused::Input);
    }
    let families = grids(fill, pitch);
    let mut out = Out::within(max);
    for t in tris.as_chunks::<3>().0 {
        if t.iter().any(|p| !p.is_finite()) {
            continue;
        }
        let [a, b, c] = *t;
        let base: Vec<Vec2> = if (b - a).cross(c - a) >= 0.0 { vec![a, b, c] } else { vec![a, c, b] };
        for g in &families {
            let (i0, i1) = band_range(t, g.a, g.pitch).ok_or(Refused::Cells)?;
            let (j0, j1) = match g.b {
                Some(axis) => band_range(t, axis, g.pitch).ok_or(Refused::Cells)?,
                None => (0.0, 0.0),
            };
            let cells = (i1 - i0 + 1.0) * (j1 - j0 + 1.0);
            if !(cells.is_finite() && cells <= *budget as f64) {
                return Err(Refused::Cells);
            }
            *budget = budget.saturating_sub(cells as usize);
            // Counted loops: at huge coordinates `i + 1.0` may not move.
            for ki in 0..=(i1 - i0) as usize {
                let i = i0 + ki as f64;
                let s = i * g.pitch;
                let band = clip_half(&clip_half(&base, g.a, s), -g.a, -(s + g.width));
                if band.len() < 3 {
                    continue;
                }
                // Past the point limit: say so now, before the cells left are worked out. Running
                // out of cells later would keep the fill solid, and applying would go on to the
                // pens after it.
                let Some(axis) = g.b else {
                    fan(&mut out, &band);
                    if out.full {
                        return Ok(out);
                    }
                    continue;
                };
                for kj in 0..=(j1 - j0) as usize {
                    let j = j0 + kj as f64;
                    if g.checker && !(ki + kj + (i0 + j0).rem_euclid(2.0) as usize).is_multiple_of(2) {
                        continue;
                    }
                    let s = j * g.pitch;
                    fan(&mut out, &clip_half(&clip_half(&band, axis, s), -axis, -(s + g.width)));
                    if out.full {
                        return Ok(out);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Triangle fan of a convex polygon.
fn fan(out: &mut Out, poly: &[Vec2]) {
    let Some(first) = poly.first().copied() else { return };
    for w in poly.get(1..).unwrap_or(&[]).windows(2) {
        if let [b, c] = w {
            tri(out, first, *b, *c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(tris: &[Vec2]) -> f64 {
        tris.as_chunks::<3>().0.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a) / 2.0).sum()
    }

    #[test]
    fn caps_change_the_outline_length() {
        let line = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
        let butt = area(&stroke(&line, 1.0, EndStyle::Butt, JoinStyle::Miter));
        let square = area(&stroke(&line, 1.0, EndStyle::Square, JoinStyle::Miter));
        let diamond = area(&stroke(&line, 1.0, EndStyle::Diamond, JoinStyle::Miter));
        let round = area(&stroke(&line, 1.0, EndStyle::Round, JoinStyle::Miter));
        assert!((butt - 20.0).abs() < 1e-9, "{butt}");
        assert!((square - 24.0).abs() < 1e-9, "{square}");
        assert!((diamond - 22.0).abs() < 1e-9, "{diamond}");
        assert!(round > 23.0 && round < 20.0 + std::f64::consts::PI, "{round}");
    }

    #[test]
    fn pattern_is_bounded() {
        let big = [Vec2::new(0.0, 0.0), Vec2::new(1e9, 0.0), Vec2::new(0.0, 1e9)];
        let mut budget = 1000;
        assert!(pattern(&big, FillStyle::Checkerboard, 1.0, &mut budget).is_none());
        let mut budget = MAX_PATTERN_CELLS;
        assert!(pattern(&big, FillStyle::Checkerboard, f64::NAN, &mut budget).is_none());
        assert!(stroke(&[Vec2::new(f64::NAN, 0.0)], 1.0, EndStyle::Round, JoinStyle::Round).is_empty());
    }

    /// Three 10-unit lines and a filled triangle 0.5 mm wide at 1 mm per unit, printed with `pens`.
    fn styled(pens: [Pen; 4]) -> DisplayList {
        let prim = |kind, start, len| crate::DPrim {
            handle: cadcraft_doc::Handle(1),
            color: cadcraft_color::Rgb(255, 0, 0),
            aci7: false,
            lw: 0.5,
            transparency: 0,
            kind,
            start,
            len,
        };
        DisplayList {
            verts: (0..3).flat_map(|k| [Vec2::new(0.0, 5.0 * f64::from(k)), Vec2::new(10.0, 5.0 * f64::from(k))]).collect(),
            tris: vec![Vec2::new(0.0, 20.0), Vec2::new(10.0, 20.0), Vec2::new(0.0, 30.0)],
            prims: vec![prim(Kind::Polyline, 0, 2), prim(Kind::Polyline, 2, 2), prim(Kind::Polyline, 4, 2), prim(Kind::Tris, 0, 3)],
            pens: pens.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn styled_geometry_stops_at_the_lists_point_limit_and_says_so() {
        // Made after the build, outside its budgets: a 2-point line with round ends becomes 78
        // triangle corners, so a list near the point budget passed it (#1603).
        let points = |l: &DisplayList| l.verts.len() + l.tris.len();
        let round = Pen { end: EndStyle::Round, ..Pen::default() };
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let built = styled([round, round, butt, Pen::default()]);
        let mut all = built.clone();
        apply_within(&mut all, 1.0, usize::MAX);
        assert!(all.prims.iter().all(|p| p.kind == Kind::Tris) && all.prims[..3] != built.prims[..3] && !all.truncated);
        let first = all.points(&all.prims[0]).len();
        let last = all.points(&all.prims[2]).len();
        assert!(last < first, "the butt-ended line is the smaller outline");
        // Room for the first round-ended outline, and then none, or enough for the butt-ended third
        // line's outline only: the second doesn't fit, so it and every primitive after it, the
        // third included, keep their plain line.
        for extra in [0, last] {
            let max = points(&built) + first + extra;
            let mut cut = built.clone();
            apply_within(&mut cut, 1.0, max);
            assert!(cut.truncated && points(&cut) <= max, "{extra}: {} points", points(&cut));
            assert_eq!(cut.prims[0], all.prims[0], "{extra}: the outline that fits is drawn");
            assert_eq!(cut.prims[1..], built.prims[1..], "{extra}");
            assert!(cut.pens.is_empty(), "{extra}: the pens are used up");
        }
        // A fill pattern without room stays a solid fill.
        let checker = Pen { fill: FillStyle::Checkerboard, ..Pen::default() };
        let built = styled([Pen::default(), Pen::default(), Pen::default(), checker]);
        let mut all = built.clone();
        apply_within(&mut all, 1.0, usize::MAX);
        assert!(points(&all) > points(&built) + 3 && all.prims[3] != built.prims[3] && !all.truncated);
        let mut cut = built.clone();
        apply_within(&mut cut, 1.0, points(&built) + 3);
        assert!(cut.truncated && cut.prims == built.prims && points(&cut) == points(&built));
    }

    #[test]
    fn a_fill_past_the_point_limit_says_so_though_a_later_triangle_runs_out_of_cells() {
        // A fill whose pattern passes the point limit on one triangle is refused for that: the
        // list is marked and applying stops, even when a later triangle would take more pattern
        // cells than are left. So the butt-ended line after it keeps its plain line, though its
        // outline would fit. Patterns of cells and of bands alike.
        let points = |l: &DisplayList| l.verts.len() + l.tris.len();
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let mut lines = styled([Pen::default(), Pen::default(), butt, Pen::default()]);
        apply_within(&mut lines, 1.0, usize::MAX);
        let outline = lines.points(&lines.prims[2]).len();
        for fill in [FillStyle::Checkerboard, FillStyle::HorizontalBars] {
            // The fill moved before the third line, with a second triangle far too large to pattern.
            let mut built = styled([Pen::default(), Pen::default(), Pen { fill, ..Pen::default() }, butt]);
            built.prims.swap(2, 3);
            built.tris.extend([Vec2::new(0.0, 0.0), Vec2::new(1e9, 0.0), Vec2::new(0.0, 1e9)]);
            built.prims[2].len = 6;
            let mut cells = MAX_PATTERN_CELLS;
            assert!(pattern(&built.tris[..3], fill, PATTERN_MM, &mut cells).is_some_and(|p| p.len() > outline), "{fill:?}");
            assert!(pattern(&built.tris[3..], fill, PATTERN_MM, &mut cells).is_none(), "{fill:?}");
            let max = points(&built) + outline;
            let mut cut = built.clone();
            apply_within(&mut cut, 1.0, max);
            assert!(cut.truncated, "{fill:?}: the fill past the limit marks the list");
            assert_eq!(cut.prims, built.prims, "{fill:?}: the fill stays solid and the line after it plain");
            assert!(points(&cut) == points(&built) && cut.pens.is_empty(), "{fill:?}");
            // The cells running out first keeps the fill solid and marks the list (its pattern is
            // missing), and the line after it is drawn with its ends.
            let mut first = built.clone();
            first.tris.rotate_left(3);
            apply_within(&mut first, 1.0, max);
            assert!(first.truncated && first.left_out && first.prims[2] == built.prims[2] && first.prims[3].kind == Kind::Tris, "{fill:?}");
        }
    }

    #[test]
    fn a_pattern_over_the_cell_budget_says_so_and_a_fill_that_takes_none_does_not() {
        // A checkerboard triangle 1000 units wide at 1 mm per unit needs far more than the cells there are.
        let big = [Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0), Vec2::new(0.0, 1000.0)];
        let checker = Pen { fill: FillStyle::Checkerboard, ..Pen::default() };
        let mut built = styled([Pen::default(), Pen::default(), Pen::default(), checker]);
        built.tris = big.to_vec();
        let mut over = built.clone();
        apply_within(&mut over, 1.0, usize::MAX);
        assert!(over.truncated && over.left_out && over.prims == built.prims, "solid, and said");
        // A scale that gives the pattern no pitch (it overflows) has no detail to lose.
        let mut none = built.clone();
        apply_within(&mut none, 5e-324, usize::MAX);
        assert!(!none.truncated && !none.left_out);
        // A small fill that fits is patterned and marks nothing.
        let mut small = styled([Pen::default(), Pen::default(), Pen::default(), checker]);
        apply_within(&mut small, 1.0, usize::MAX);
        assert!(!small.truncated && !small.left_out && small.prims[3].len > 3);
    }
}
