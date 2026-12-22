//! Clipping against axis-aligned rectangles (viewport contents, plot sheets) and against
//! arbitrary polygons (clipped viewports, [`PolyClip`]).

use cadcraft_doc::EntityKind;
use cadcraft_geom::{Bounds2, Polyline, Vec2};

use crate::work::WorkBudget;

/// Work one piece spends in [`PolyClip::clip_triangles_bounded`]'s wholly-inside probe: three
/// point tests and three crossing scans over the outline. The caller's charge is built from the
/// same constants, so a composition only runs within the work counted for it.
pub(crate) const CLIP_PROBE_WORK: usize = 16;

/// Work one point test spends besides its band scan: the finite and bounds check.
const CONTAINS_TEST_WORK: usize = 1;

/// Work clipping one piece against one region triangle: the convex clip and its fan of kept
/// triangles, before the per-vertex append charge.
pub(crate) const CLIP_CLIP_WORK: usize = 30;

/// Work one region triangle may cost in the caller's charge: its bounds test, the clip against
/// it, and the most vertices one fan appends (four triangles).
pub(crate) const CLIP_REGION_WORK: usize = 1 + CLIP_CLIP_WORK + 12;

/// Distance to an image's ordinary selection triangles, with every clip operation charged to
/// `budget`. These can contain zero-area spurs: they remain ordinary targets, never painted-edge
/// controls. Additional regions are the image's ancestor clips in the same order as drawing.
pub fn image_hit_distance_bounded<'a>(
    image: &crate::DImage,
    point: Vec2,
    regions: impl IntoIterator<Item = &'a PolyClip>,
    budget: &mut WorkBudget,
) -> Option<f64> {
    if !budget.keep(6, 6) {
        return None;
    }
    let [a, b, c, d] = image.corners();
    let mut tris = vec![a, b, c, a, c, d];
    for outline in &image.clips {
        let Some(clip) = PolyClip::new_bounded(outline, budget)? else {
            return Some(f64::INFINITY);
        };
        tris = clip.clip_triangles_bounded(&tris, budget)?;
    }
    for region in regions {
        if !region.tris_whole {
            return None;
        }
        tris = region.clip_triangles_bounded(&tris, budget)?;
    }
    if !budget.spend(tris.len().saturating_mul(3)) {
        return None;
    }
    let mut distance = f64::INFINITY;
    for &[a, b, c] in tris.as_chunks::<3>().0 {
        for (a, b) in [(a, b), (b, c), (c, a)] {
            distance = distance.min(cadcraft_geom::Line::new(a, b).dist(point));
        }
    }
    Some(distance)
}

/// The part of `image` its clips leave showing, as triangles (three points each), with every
/// region construction and triangle cut charged to `budget` before it runs. `None` once the work
/// is refused: the caller must not use a partial painted area. A clip with no outline is the same
/// whole-image answer as the ordinary helper. The triangles match
/// [`image_hit_distance_bounded`]'s and the ordinary `shown_image_tris` within budget.
pub fn image_triangles_bounded(image: &crate::DImage, budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
    if !budget.keep(6, 6) {
        return None;
    }
    let [a, b, c, d] = image.corners();
    let mut tris = vec![a, b, c, a, c, d];
    for outline in &image.clips {
        let clip = match PolyClip::new_bounded(outline, budget)? {
            Some(clip) => clip,
            None => return Some(Vec::new()),
        };
        tris = clip.clip_triangles_bounded(&tris, budget)?;
        if tris.is_empty() {
            break;
        }
    }
    Some(tris)
}

/// Clip the segment `a`→`b` to `r` (Liang–Barsky). Returns the parameter range kept.
fn clip_params(a: Vec2, d: Vec2, r: &Bounds2, mut t0: f64, mut t1: f64) -> Option<(f64, f64)> {
    for (p, q) in [(-d.x, a.x - r.min.x), (d.x, r.max.x - a.x), (-d.y, a.y - r.min.y), (d.y, r.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return None;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    (t0 <= t1 && t0.is_finite() && t1.is_finite()).then_some((t0, t1))
}

/// Clip a segment to `r`.
pub fn clip_segment(a: Vec2, b: Vec2, r: &Bounds2) -> Option<(Vec2, Vec2)> {
    if r.is_empty() || !a.is_finite() || !b.is_finite() {
        return None;
    }
    let d = b - a;
    let (t0, t1) = clip_params(a, d, r, 0.0, 1.0)?;
    Some((a + d * t0, a + d * t1))
}

/// Clip an infinite line (or a ray when `ray`) through `base` along `dir` to `r`.
pub fn clip_infinite(base: Vec2, dir: Vec2, ray: bool, r: &Bounds2) -> Option<(Vec2, Vec2)> {
    if r.is_empty() || !base.is_finite() || !dir.is_finite() || dir == Vec2::ZERO {
        return None;
    }
    let far = (r.width() + r.height() + (base - r.center()).len()) * 2.0 / dir.len().max(1e-300);
    let (t0, t1) = clip_params(base, dir, r, if ray { 0.0 } else { -far }, far)?;
    Some((base + dir * t0, base + dir * t1))
}

/// Most a clip may produce: points in all, and pieces (each one primitive). Clipping can cut one
/// primitive into many pieces with more points than it had; a clip within a cap stops at it and
/// says so, so it never builds more than the list it goes into has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    pub points: usize,
    pub pieces: usize,
}

impl Cap {
    /// No cap.
    pub const NONE: Cap = Cap { points: usize::MAX, pieces: usize::MAX };
}

/// The pieces of a clipped polyline, built up to a [`Cap`].
struct Pieces {
    out: Vec<Vec<Vec2>>,
    cur: Vec<Vec2>,
    /// The points in `out` and `cur`.
    points: usize,
    cap: Cap,
    /// Whether the cap stopped the pieces.
    cut: bool,
}

impl Pieces {
    fn new(cap: Cap) -> Pieces {
        Pieces { out: Vec::new(), cur: Vec::new(), points: 0, cap, cut: false }
    }
    /// End the current piece: kept when it has two points or more. (A piece is started only when
    /// the cap has room for it, and has fewer points only once the cap refused one, and then
    /// nothing more is added.)
    fn end(&mut self) {
        let cur = std::mem::take(&mut self.cur);
        if cur.len() >= 2 {
            self.out.push(cur);
        }
    }
    /// Add `p` to the current piece, unless the cap has no room for it (the pieces are then cut).
    fn point(&mut self, p: Vec2) {
        if self.points >= self.cap.points {
            self.cut = true;
        } else {
            self.points += 1;
            self.cur.push(p);
        }
    }
    /// Add the segment `p`→`q`: to the current piece when it starts where that one ends, else as
    /// a new piece. With no piece left in the cap, the pieces are cut there: the new piece is not
    /// started, so its points are not copied only to be dropped.
    fn segment(&mut self, p: Vec2, q: Vec2) {
        if !self.cur.last().is_some_and(|l| l.near(p, 1e-12)) {
            self.end();
            if self.out.len() >= self.cap.pieces {
                self.cut = true;
                return;
            }
            self.point(p);
        }
        self.point(q);
    }
    /// The pieces, and whether they are all there (the cap did not stop them). Cut pieces are a
    /// prefix: the last one may end early.
    fn finish(mut self) -> (Vec<Vec<Vec2>>, bool) {
        self.end();
        (self.out, !self.cut)
    }
}

/// Clip a polyline to `r`; returns the visible pieces (each with at least two points).
pub fn clip_polyline(pts: &[Vec2], r: &Bounds2) -> Vec<Vec<Vec2>> {
    clip_polyline_within(pts, r, Cap::NONE).0
}

/// [`clip_polyline`] within `cap`; false with the pieces when the cap stopped them.
pub fn clip_polyline_within(pts: &[Vec2], r: &Bounds2, cap: Cap) -> (Vec<Vec<Vec2>>, bool) {
    if r.is_empty() {
        return (Vec::new(), true);
    }
    // Fast path: everything inside.
    if pts.len() <= cap.points && cap.pieces > 0 && pts.iter().all(|p| r.contains(*p)) {
        return (if pts.len() >= 2 { vec![pts.to_vec()] } else { Vec::new() }, true);
    }
    let mut out = Pieces::new(cap);
    for w in pts.windows(2) {
        if out.cut {
            break;
        }
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        match clip_segment(*a, *b, r) {
            Some((p, q)) => {
                out.segment(p, q);
                // Leaving the rectangle ends the piece.
                if !q.near(*b, 1e-12) {
                    out.end();
                }
            }
            None => out.end(),
        }
    }
    out.finish()
}

/// Clip a convex polygon to `r` (Sutherland–Hodgman).
pub fn clip_polygon(poly: &[Vec2], r: &Bounds2) -> Vec<Vec2> {
    if r.is_empty() {
        return Vec::new();
    }
    let mut cur: Vec<Vec2> = poly.to_vec();
    // Each edge: inside test and intersection with the boundary line.
    let edges: [(u8, f64); 4] = [(0, r.min.x), (1, r.max.x), (2, r.min.y), (3, r.max.y)];
    for (side, v) in edges {
        let inside = |p: &Vec2| match side {
            0 => p.x >= v,
            1 => p.x <= v,
            2 => p.y >= v,
            _ => p.y <= v,
        };
        let cross = |a: Vec2, b: Vec2| -> Vec2 {
            let t = match side {
                0 | 1 => (v - a.x) / (b.x - a.x),
                _ => (v - a.y) / (b.y - a.y),
            };
            let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
            a + (b - a) * t
        };
        let mut next = Vec::with_capacity(cur.len() + 2);
        let n = cur.len();
        for i in 0..n {
            let (Some(a), Some(b)) = (cur.get(i).copied(), cur.get((i + 1) % n).copied()) else { continue };
            match (inside(&a), inside(&b)) {
                (true, true) => next.push(b),
                (true, false) => next.push(cross(a, b)),
                (false, true) => {
                    next.push(cross(a, b));
                    next.push(b);
                }
                (false, false) => {}
            }
        }
        cur = next;
        if cur.is_empty() {
            break;
        }
    }
    cur
}

/// Clip a triangle list (three vertices per triangle) to `r`, re-triangulating as fans.
pub fn clip_triangles(tris: &[Vec2], r: &Bounds2) -> Vec<Vec2> {
    clip_triangles_within(tris, r, usize::MAX).0
}

/// [`clip_triangles`] up to `max` points; false with the triangles that fit when it stopped there.
pub fn clip_triangles_within(tris: &[Vec2], r: &Bounds2, max: usize) -> (Vec<Vec2>, bool) {
    let mut out = Vec::new();
    for t in tris.as_chunks::<3>().0 {
        let fits = if t.iter().all(|p| r.contains(*p)) { push_triangle(&mut out, *t, max) } else { push_fan(&mut out, &clip_polygon(t, r), max) };
        if !fits {
            return (out, false);
        }
    }
    (out, true)
}

/// Append triangle `t` to `out` when that keeps it within `max` points.
fn push_triangle(out: &mut Vec<Vec2>, t: [Vec2; 3], max: usize) -> bool {
    if out.len().saturating_add(3) > max {
        return false;
    }
    out.extend_from_slice(&t);
    true
}

/// Append the convex polygon `poly` to `out` as a fan of triangles, while they fit within `max`
/// points; false at the first that doesn't.
fn push_fan(out: &mut Vec<Vec2>, poly: &[Vec2], max: usize) -> bool {
    let Some(first) = poly.first().copied() else { return true };
    poly.get(1..).unwrap_or(&[]).windows(2).all(|w| match (w.first(), w.get(1)) {
        (Some(b), Some(c)) => push_triangle(out, [first, *b, *c], max),
        _ => true,
    })
}

/// Most vertices a clip boundary keeps (denser outlines are thinned; hostile files).
pub const MAX_CLIP_POINTS: usize = 4096;
/// Horizontal bands the clip polygon's edges are bucketed into.
const BANDS: usize = 64;

/// The outline of a closed paper-space entity as a polygon, for a viewport clip boundary:
/// a closed polyline (arcs tessellated), circle, full ellipse or closed spline. `None` for
/// anything else, an open shape or one without area. At most [`MAX_CLIP_POINTS`] vertices.
pub fn boundary_polygon(k: &EntityKind) -> Option<Vec<Vec2>> {
    let closed_ends = |a: Option<&Vec2>, b: Option<&Vec2>| a.zip(b).is_some_and(|(a, b)| a.near(*b, 1e-9));
    let mut pts: Vec<Vec2> = Vec::new();
    // Chords within about a thousandth of the shape's size.
    let tol_for = |b: Bounds2| (b.width().max(b.height()) * 1e-3).max(1e-9);
    match k {
        EntityKind::LwPolyline(p) => {
            if p.vertices.len() > 1_000_000 {
                return None;
            }
            let pl = Polyline { vertices: p.vertices.clone(), closed: true };
            let ends = closed_ends(p.vertices.first().map(|v| &v.p), p.vertices.last().map(|v| &v.p));
            if !p.closed && !ends {
                return None;
            }
            pts = pl.tessellate(tol_for(pl.bounds()));
        }
        EntityKind::Polyline3d(p) => {
            let ends = closed_ends(p.points.first().map(|v| v.xy()).as_ref(), p.points.last().map(|v| v.xy()).as_ref());
            if !p.closed && !ends {
                return None;
            }
            pts.extend(p.points.iter().take(1_000_000).map(|v| v.xy()));
        }
        EntityKind::Circle(c) => {
            let g = cadcraft_geom::Circle::new(c.center.xy(), c.radius);
            if !(c.radius.is_finite() && c.radius > 0.0) {
                return None;
            }
            g.tessellate(c.radius * 2e-3, &mut pts);
        }
        EntityKind::Ellipse(e) => {
            let g = cadcraft_geom::Ellipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end };
            let r = g.major.len();
            if !g.is_full() || !(r.is_finite() && r > 0.0 && e.ratio.is_finite() && e.ratio > 0.0) {
                return None;
            }
            g.tessellate(r * e.ratio.min(1.0) * 2e-3, &mut pts);
        }
        EntityKind::Spline(s) => {
            if s.control.len() > 100_000 || s.knots.len() > 100_000 || s.degree > cadcraft_geom::MAX_SPLINE_DEGREE {
                return None;
            }
            pts = s.tessellate(tol_for(Bounds2::from_points(s.control.iter().copied())));
            if !s.closed && !closed_ends(pts.first(), pts.last()) {
                return None;
            }
        }
        _ => return None,
    }
    clean_polygon(pts)
}

/// Finite points without repeats or the closing duplicate, thinned to [`MAX_CLIP_POINTS`];
/// `None` without at least three points and some area.
fn clean_polygon(pts: Vec<Vec2>) -> Option<Vec<Vec2>> {
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len().min(MAX_CLIP_POINTS));
    let stride = pts.len().div_ceil(MAX_CLIP_POINTS).max(1);
    for p in pts.into_iter().step_by(stride) {
        if p.is_finite() && !out.last().is_some_and(|l| l.near(p, 1e-12)) {
            out.push(p);
        }
    }
    while out.len() > 1 && out.first().zip(out.last()).is_some_and(|(a, b)| a.near(*b, 1e-12)) {
        out.pop();
    }
    let b = Bounds2::from_points(out.iter().copied());
    (out.len() >= 3 && b.width() > 1e-12 && b.height() > 1e-12 && cadcraft_geom::shoelace(&out).abs() > 1e-18).then_some(out)
}

/// A clip region bounded by a polygon (even-odd, so self-touching outlines work), with its
/// edges bucketed into horizontal bands to keep tests fast on large display lists.
#[derive(Clone, Debug)]
pub struct PolyClip {
    poly: Vec<Vec2>,
    bounds: Bounds2,
    /// Edge indices whose y range meets each band.
    bands: Vec<Vec<u32>>,
    band_h: f64,
    /// The region as triangles (for clipping fills), with each triangle's bounds.
    tris: Vec<([Vec2; 3], Bounds2)>,
    /// Whether `tris` cover the whole region: false when they stopped at the fill cap (#3636).
    tris_whole: bool,
}

/// Whether `p` lies strictly inside the non-degenerate triangle `t` (not on an edge).
fn strictly_in_triangle(p: Vec2, t: &[Vec2; 3]) -> bool {
    let [a, b, c] = *t;
    let area = (b - a).cross(c - a);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let s1 = (b - a).cross(p - a);
    let s2 = (c - b).cross(p - b);
    let s3 = (a - c).cross(p - c);
    if area > 0.0 { s1 > 0.0 && s2 > 0.0 && s3 > 0.0 } else { s1 < 0.0 && s2 < 0.0 && s3 < 0.0 }
}

/// Most (input triangle, region triangle) pairs one clip examines: a crafted file can hold millions of
/// each, and pairs that clip to nothing never grow the output (#4268).
const MAX_CLIP_PAIRS: usize = 64_000_000;

impl PolyClip {
    /// A clip region for `poly` (see [`clean_polygon`]); `None` for a degenerate outline.
    pub fn new(poly: &[Vec2]) -> Option<PolyClip> {
        let poly = clean_polygon(poly.to_vec())?;
        let (tris, whole) = crate::fill::triangulate_evenodd_whole(std::slice::from_ref(&poly));
        Some(Self::from_triangles(poly, tris, whole))
    }

    fn from_triangles(poly: Vec<Vec2>, tris: Vec<Vec2>, whole: bool) -> PolyClip {
        let bounds = Bounds2::from_points(poly.iter().copied());
        let band_h = bounds.height() / BANDS as f64;
        let mut bands: Vec<Vec<u32>> = vec![Vec::new(); BANDS];
        let n = poly.len();
        let mut clip = PolyClip { poly: Vec::new(), bounds, bands: Vec::new(), band_h, tris: Vec::new(), tris_whole: true };
        for i in 0..n {
            let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % n)) else { continue };
            let (lo, hi) = (clip.band(a.y.min(b.y)), clip.band(a.y.max(b.y)));
            for band in bands.iter_mut().take(hi + 1).skip(lo) {
                band.push(i as u32);
            }
        }
        clip.tris_whole = whole;
        clip.tris = tris
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| (*t, Bounds2::from_points(t.iter().copied())))
            .filter(|(_, b)| b.width() > 0.0 && b.height() > 0.0)
            .collect();
        clip.poly = poly;
        clip.bands = bands;
        clip
    }

    /// Build the region within a geometry budget. Outer `None` means the budget refused the
    /// build. Inner `None` means the outline does not make a region.
    pub fn new_bounded(poly: &[Vec2], budget: &mut WorkBudget) -> Option<Option<PolyClip>> {
        if !budget.keep(poly.len(), poly.len().saturating_mul(3)) {
            return None;
        }
        let Some(poly) = clean_polygon(poly.to_vec()) else {
            return Some(None);
        };
        if !budget.spend(poly.len().saturating_mul(BANDS + 8)) {
            return None;
        }
        let tris = crate::fill::triangulate_evenodd_bounded(std::slice::from_ref(&poly), budget)?;
        if !budget.spend(tris.len().saturating_mul(4)) {
            return None;
        }
        Some(Some(Self::from_triangles(poly, tris, true)))
    }
    /// The outline's vertices.
    pub fn polygon(&self) -> &[Vec2] {
        &self.poly
    }
    /// The region's own fill decomposition, in triangles. The caller sizes its work charge from
    /// it: clipping a piece tests it against each of these.
    pub(crate) fn tri_count(&self) -> usize {
        self.tris.len()
    }
    pub fn bounds(&self) -> Bounds2 {
        self.bounds
    }
    /// Whether [`PolyClip::clip_triangles`] may leave out part of fill `tris` (three corners each)
    /// that lies inside the region: the region's own triangles stopped at the fill cap (a hostile
    /// outline, #3636), and one of `tris` is not wholly inside, so it is cut against triangles
    /// that may stop short of it. Its parts past them are then left out: a fill cut to such a
    /// region is drawn too little, never past the outline. It errs towards true: a triangle within
    /// the region's bounds but outside its outline is cut against the triangles too, and counts.
    pub fn may_leave_out(&self, tris: &[Vec2]) -> bool {
        !self.tris_whole
            && tris.as_chunks::<3>().0.iter().any(|&[a, b, c]| {
                // As clip_triangles: one it can't keep whole is cut against the triangles.
                let inside =
                    || [a, b, c].iter().all(|p| self.contains(*p)) && [(a, b), (b, c), (c, a)].iter().all(|(p, q)| self.crossings(*p, *q).is_empty());
                Bounds2::from_points([a, b, c]).intersects(&self.bounds) && !inside()
            })
    }
    fn band(&self, y: f64) -> usize {
        let k = (y - self.bounds.min.y) / self.band_h;
        if k.is_finite() && k > 0.0 { (k as usize).min(BANDS - 1) } else { 0 }
    }
    fn edge(&self, i: u32) -> Option<(Vec2, Vec2)> {
        let i = i as usize;
        Some((*self.poly.get(i)?, *self.poly.get((i + 1) % self.poly.len().max(1))?))
    }
    /// Even-odd point-in-polygon test.
    pub fn contains(&self, p: Vec2) -> bool {
        if !p.is_finite() || !self.bounds.contains(p) {
            return false;
        }
        let mut inside = false;
        for &i in self.bands.get(self.band(p.y)).map(Vec::as_slice).unwrap_or(&[]) {
            let Some((a, b)) = self.edge(i) else { continue };
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }
    /// [`PolyClip::contains`] spending `budget` before the band it reads: one unit for the test and
    /// one for every outline edge in that band. `None` once the budget is spent, so a caller refuses
    /// the whole region instead of using a test its scan could not pay for — the same answer as
    /// [`PolyClip::contains`] within the budget.
    pub fn contains_bounded(&self, p: Vec2, budget: &mut WorkBudget) -> Option<bool> {
        if !budget.spend(CONTAINS_TEST_WORK) {
            return None;
        }
        if !p.is_finite() || !self.bounds.contains(p) {
            return Some(false);
        }
        let band = self.bands.get(self.band(p.y)).map(Vec::as_slice).unwrap_or(&[]);
        if !budget.spend(band.len()) {
            return None;
        }
        let mut inside = false;
        for &i in band {
            let Some((a, b)) = self.edge(i) else { continue };
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        Some(inside)
    }
    /// Parameters along `a`→`b` (0..1) where the segment crosses the outline, sorted.
    fn crossings(&self, a: Vec2, b: Vec2) -> Vec<f64> {
        let d = b - a;
        let (lo, hi) = (self.band(a.y.min(b.y)), self.band(a.y.max(b.y)));
        let mut ts = Vec::new();
        for band in self.bands.iter().take(hi + 1).skip(lo) {
            for &i in band {
                let Some((p, q)) = self.edge(i) else { continue };
                let e = q - p;
                let den = d.cross(e);
                if den.abs() < 1e-300 {
                    continue;
                }
                let t = (p - a).cross(e) / den;
                let u = (p - a).cross(d) / den;
                if t > 0.0 && t < 1.0 && (-1e-12..=1.0 + 1e-12).contains(&u) {
                    ts.push(t);
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
        ts
    }
    /// [`PolyClip::crossings`] spending `budget` before every scan it makes: each band it reads is
    /// charged by its edge count before the scan, every entry is charged before it joins the
    /// crossing buffer (which is also held to the budget's list cap), and the sort and dedup scan
    /// are charged before they run. `None` once any of that is refused, so the caller never gets a
    /// partial parameter list. A comb whose bands hold far more edges than its outline is refused
    /// whole rather than scanned past the charge.
    fn crossings_bounded(&self, a: Vec2, b: Vec2, budget: &mut WorkBudget) -> Option<Vec<f64>> {
        let d = b - a;
        let (lo, hi) = (self.band(a.y.min(b.y)), self.band(a.y.max(b.y)));
        let bands = self.bands.iter().take(hi + 1).skip(lo);
        // The whole scan is charged before it starts: every edge of every band the segment meets.
        let mut scanned = 0usize;
        for band in bands.clone() {
            scanned = scanned.saturating_add(band.len());
        }
        if !budget.spend(scanned) {
            return None;
        }
        let mut ts = Vec::new();
        for band in bands {
            for &i in band {
                let Some((p, q)) = self.edge(i) else { continue };
                let e = q - p;
                let den = d.cross(e);
                if den.abs() < 1e-300 {
                    continue;
                }
                let t = (p - a).cross(e) / den;
                let u = (p - a).cross(d) / den;
                if t > 0.0 && t < 1.0 && (-1e-12..=1.0 + 1e-12).contains(&u) {
                    if !budget.keep(ts.len().saturating_add(1), 1) {
                        return None;
                    }
                    ts.push(t);
                }
            }
        }
        if !budget.spend(crate::fill::sort_cost(ts.len()).saturating_add(ts.len())) {
            return None;
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
        Some(ts)
    }
    /// The work one wholly-inside probe of a piece no larger than `boxed` may spend on this
    /// region's bands, charged to the composition before it scans them: three point tests (each one
    /// band) and three segment scans (each the bands the piece spans, plus the sort and dedup of a
    /// buffer no longer than that scan). A caller's charge covers a probe whose bands are as dense
    /// as the outline spreads them; a boundary whose bands hold far more edges than that (a comb)
    /// spends more and is refused whole.
    pub(crate) fn probe_band_work(&self, boxed: &Bounds2) -> usize {
        let (lo, hi) = (self.band(boxed.min.y), self.band(boxed.max.y));
        let mut scanned = 0usize;
        let mut widest = 0usize;
        for band in self.bands.iter().take(hi + 1).skip(lo) {
            scanned = scanned.saturating_add(band.len());
            widest = widest.max(band.len());
        }
        let point_tests = 3usize.saturating_mul(widest.saturating_add(CONTAINS_TEST_WORK));
        let segment_scans = 3usize.saturating_mul(scanned.saturating_add(crate::fill::sort_cost(scanned)));
        point_tests.saturating_add(segment_scans)
    }
    /// [`PolyClip::clip_triangles_outside`] with every point test, crossing scan and append charged
    /// to `budget`; `None` once the work is refused, so an inverted XCLIP is never applied from a
    /// partial cut. The kept triangles match [`PolyClip::clip_triangles_outside`] within budget.
    pub(crate) fn clip_triangles_outside_bounded(&self, tris: &[Vec2], budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
        let mut out = Vec::new();
        for t in tris.as_chunks::<3>().0 {
            if !budget.spend(3) {
                return None;
            }
            let tb = Bounds2::from_points(t.iter().copied());
            if !tb.intersects(&self.bounds) {
                if !budget.keep(out.len().saturating_add(3), 3) {
                    return None;
                }
                out.extend_from_slice(t);
                continue;
            }
            if !budget.spend(CLIP_PROBE_WORK) {
                return None;
            }
            let mut inside = true;
            for p in t {
                if !self.contains_bounded(*p, budget)? {
                    inside = false;
                    break;
                }
            }
            if inside {
                for i in 0..3 {
                    if !self.crossings_bounded(t[i], t[(i + 1) % 3], budget)?.is_empty() {
                        inside = false;
                        break;
                    }
                }
            }
            if inside {
                if !budget.spend(self.poly.len()) {
                    return None;
                }
                inside = !self.poly.iter().any(|p| strictly_in_triangle(*p, t));
            }
            if !inside {
                if !budget.keep(out.len().saturating_add(3), 3) {
                    return None;
                }
                out.extend_from_slice(t);
            }
        }
        Some(out)
    }
    /// Clip an infinite line (or a ray when `ray`) to the region, charged before its band scans;
    /// `None` once the budget is spent.
    pub(crate) fn clip_infinite_bounded(&self, base: Vec2, dir: Vec2, ray: bool, budget: &mut WorkBudget) -> Option<Vec<Vec<Vec2>>> {
        let Some((a, b)) = clip_infinite(base, dir, ray, &self.bounds) else { return Some(Vec::new()) };
        self.clip_polylines_bounded(&[vec![a, b]], false, budget)
    }
    /// Clip an infinite line (or a ray) to outside the region, charged before its band scans;
    /// `None` once the budget is spent.
    pub(crate) fn clip_infinite_outside_bounded(&self, base: Vec2, dir: Vec2, ray: bool, budget: &mut WorkBudget) -> Option<Vec<Vec<Vec2>>> {
        let len = dir.len();
        if !base.is_finite() || !dir.is_finite() || len < 1e-300 {
            return Some(Vec::new());
        }
        let u = dir * (1.0 / len);
        let far = (self.bounds.width() + self.bounds.height() + (base - self.bounds.center()).len()) * 4.0 + 1e6;
        let a = if ray { base } else { base - u * far };
        self.clip_polylines_bounded(&[vec![a, base + u * far]], true, budget)
    }
    /// Clip a segment: the pieces inside the region.
    fn clip_segment(&self, a: Vec2, b: Vec2, out: &mut Vec<(Vec2, Vec2)>) {
        if !a.is_finite() || !b.is_finite() || clip_segment(a, b, &self.bounds).is_none() {
            return;
        }
        let d = b - a;
        let mut prev = 0.0;
        for t in self.crossings(a, b).into_iter().chain(std::iter::once(1.0)) {
            if t - prev > 1e-12 && self.contains(a + d * ((prev + t) / 2.0)) {
                out.push((a + d * prev, a + d * t));
            }
            prev = t;
        }
    }
    /// Clip a polyline; returns the visible pieces (each with at least two points).
    pub fn clip_polyline(&self, pts: &[Vec2]) -> Vec<Vec<Vec2>> {
        self.clip_polyline_within(pts, Cap::NONE).0
    }
    /// [`PolyClip::clip_polyline`] within `cap`; false with the pieces when the cap stopped them.
    /// A segment can cross the outline at each of its edges, so the pieces can have far more
    /// points than the polyline.
    pub fn clip_polyline_within(&self, pts: &[Vec2], cap: Cap) -> (Vec<Vec<Vec2>>, bool) {
        self.cut_polyline(pts, cap, PolyClip::clip_segment)
    }
    /// The pieces of polyline `pts` that `segment` keeps of each of its segments, joined where
    /// they meet, within `cap`.
    fn cut_polyline(&self, pts: &[Vec2], cap: Cap, segment: fn(&PolyClip, Vec2, Vec2, &mut Vec<(Vec2, Vec2)>)) -> (Vec<Vec<Vec2>>, bool) {
        let mut out = Pieces::new(cap);
        let mut pieces = Vec::new();
        for w in pts.windows(2) {
            if out.cut {
                break;
            }
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            pieces.clear();
            segment(self, *a, *b, &mut pieces);
            if pieces.is_empty() {
                out.end();
            }
            for (p, q) in pieces.drain(..) {
                out.segment(p, q);
            }
        }
        out.finish()
    }

    /// Clip polylines inside this region, or outside it when `inverted`, with one shared work
    /// allowance. Charge scans, crossing scratch, sorting, containment, copied points and emitted
    /// pieces before they run or grow. The budget's list cap also bounds the aggregate output
    /// vertices, not just each piece. `None` refuses the whole result; accepted geometry and order
    /// match [`PolyClip::clip_polyline`] / [`PolyClip::clip_polyline_outside`]. Reuse `budget` for
    /// every subsequent region so each cut spends the query's remaining allowance.
    pub fn clip_polylines_bounded(&self, polylines: &[Vec<Vec2>], inverted: bool, budget: &mut WorkBudget) -> Option<Vec<Vec<Vec2>>> {
        if !budget.spend(polylines.len()) {
            return None;
        }
        let mut out = Vec::new();
        let mut emitted = 0usize;
        for pts in polylines {
            self.cut_polyline_bounded(pts, inverted, &mut out, &mut emitted, budget)?;
        }
        Some(out)
    }

    /// [`PolyClip::clip_polylines_bounded`] for one polyline already borrowed from its source, so
    /// a clipped append reads the source's points without copying them first. `emitted` carries
    /// the aggregate output count across every polyline of one composition.
    pub(crate) fn clip_polyline_bounded(&self, pts: &[Vec2], inverted: bool, budget: &mut WorkBudget) -> Option<Vec<Vec<Vec2>>> {
        let mut out = Vec::new();
        let mut emitted = 0usize;
        self.cut_polyline_bounded(pts, inverted, &mut out, &mut emitted, budget)?;
        Some(out)
    }

    fn cut_polyline_bounded(
        &self,
        pts: &[Vec2],
        inverted: bool,
        out: &mut Vec<Vec<Vec2>>,
        emitted: &mut usize,
        budget: &mut WorkBudget,
    ) -> Option<()> {
        if !budget.spend(pts.len()) {
            return None;
        }
        let mut cur: Vec<Vec2> = Vec::new();
        for w in pts.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let pieces = self.clip_segment_bounded(*a, *b, inverted, budget)?;
            if pieces.is_empty() {
                Self::finish_polyline_piece(out, &mut cur, emitted, budget)?;
            }
            for (p, q) in pieces {
                if !budget.spend(1) {
                    return None;
                }
                if !cur.last().is_some_and(|l| l.near(p, 1e-12)) {
                    Self::finish_polyline_piece(out, &mut cur, emitted, budget)?;
                    if !budget.keep(emitted.saturating_add(1), 1) {
                        return None;
                    }
                    cur.push(p);
                }
                if !budget.keep(emitted.saturating_add(cur.len()).saturating_add(1), 1) {
                    return None;
                }
                cur.push(q);
            }
        }
        Self::finish_polyline_piece(out, &mut cur, emitted, budget)
    }

    fn finish_polyline_piece(out: &mut Vec<Vec<Vec2>>, cur: &mut Vec<Vec2>, emitted: &mut usize, budget: &mut WorkBudget) -> Option<()> {
        if cur.len() >= 2 {
            if !budget.keep(out.len().saturating_add(1), 1) {
                return None;
            }
            *emitted = emitted.checked_add(cur.len())?;
            out.push(std::mem::take(cur));
        }
        cur.clear();
        Some(())
    }

    /// The normal and inverted segment paths share exactly the same bounded crossing dataflow.
    /// Scratch holds two points per kept interval, charged before either point is appended.
    fn clip_segment_bounded(&self, a: Vec2, b: Vec2, inverted: bool, budget: &mut WorkBudget) -> Option<Vec<(Vec2, Vec2)>> {
        if !budget.spend(1) {
            return None;
        }
        let mut out = Vec::new();
        if !a.is_finite() || !b.is_finite() {
            return Some(out);
        }
        if clip_segment(a, b, &self.bounds).is_none() {
            if inverted {
                if !budget.keep(2, 2) {
                    return None;
                }
                out.push((a, b));
            }
            return Some(out);
        }
        let d = b - a;
        let mut prev = 0.0;
        for t in self.crossings_bounded(a, b, budget)?.into_iter().chain(std::iter::once(1.0)) {
            if !budget.spend(1) {
                return None;
            }
            if t - prev > 1e-12 && self.contains_bounded(a + d * ((prev + t) / 2.0), budget)? != inverted {
                if !budget.keep(out.len().saturating_add(1).saturating_mul(2), 2) {
                    return None;
                }
                out.push((a + d * prev, a + d * t));
            }
            prev = t;
        }
        Some(out)
    }
    /// Clip an infinite line (or a ray when `ray`) to the region.
    pub fn clip_infinite(&self, base: Vec2, dir: Vec2, ray: bool) -> Vec<Vec<Vec2>> {
        match clip_infinite(base, dir, ray, &self.bounds) {
            Some((a, b)) => self.clip_polyline(&[a, b]),
            None => Vec::new(),
        }
    }
    /// Clip a triangle list (three vertices per triangle) to the region, re-triangulating as fans.
    pub fn clip_triangles(&self, tris: &[Vec2]) -> Vec<Vec2> {
        self.clip_triangles_within(tris, usize::MAX).0
    }
    /// [`PolyClip::clip_triangles`] up to `max` points; false with the triangles that fit when it
    /// stopped there (or past 6,000,000 points or `MAX_CLIP_PAIRS` triangle pairs, for hostile files).
    pub fn clip_triangles_within(&self, tris: &[Vec2], max: usize) -> (Vec<Vec2>, bool) {
        self.clip_triangles_budget(tris, max, MAX_CLIP_PAIRS)
    }
    /// [`PolyClip::clip_triangles_within`] that also stops (false) once more than `budget`
    /// (input triangle, region triangle) pairs were examined, however little each one yields.
    fn clip_triangles_budget(&self, tris: &[Vec2], max: usize, budget: usize) -> (Vec<Vec2>, bool) {
        let mut out = Vec::new();
        let mut pairs = 0usize;
        for t in tris.as_chunks::<3>().0 {
            let tb = Bounds2::from_points(t.iter().copied());
            if !tb.intersects(&self.bounds) {
                continue;
            }
            // Wholly inside: no outline edge crosses it, and no boundary vertex lies strictly
            // inside the triangle. Vertices alone do not prove the outline simple (a bridge can
            // join two distinct points on an edge), so this check runs for every outline.
            if t.iter().all(|p| self.contains(*p))
                && (0..3).all(|i| self.crossings(t[i], t[(i + 1) % 3]).is_empty())
                && !self.poly.iter().any(|p| strictly_in_triangle(*p, t))
            {
                if !push_triangle(&mut out, *t, max) {
                    return (out, false);
                }
                continue;
            }
            pairs = pairs.saturating_add(self.tris.len());
            if pairs > budget {
                return (out, false);
            }
            for (c, cb) in &self.tris {
                if !cb.intersects(&tb) {
                    continue;
                }
                if !push_fan(&mut out, &clip_convex(t, c), max) || out.len() > 6_000_000 {
                    return (out, false);
                }
            }
        }
        (out, true)
    }

    /// Clip a triangle list (three vertices per triangle) to the region, re-triangulating as fans,
    /// spending `budget` before every scan, clip and append. `None` once the work or the output
    /// cap is spent, so the caller refuses the whole composed region instead of using a partial
    /// one. The result is the same as [`PolyClip::clip_triangles`] within that budget.
    pub(crate) fn clip_triangles_bounded(&self, tris: &[Vec2], budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
        let mut out = Vec::new();
        for t in tris.as_chunks::<3>().0 {
            if !budget.spend(3) {
                return None;
            }
            let tb = Bounds2::from_points(t.iter().copied());
            if !tb.intersects(&self.bounds) {
                continue;
            }
            if !budget.spend(CLIP_PROBE_WORK) {
                return None;
            }
            // Wholly inside: no outline edge crosses it. Each point test and each segment scan
            // spends the bands it reads before it reads them, so a comb cannot be probed for the
            // price of its outline alone.
            let mut wholly_inside = true;
            for p in t {
                if !self.contains_bounded(*p, budget)? {
                    wholly_inside = false;
                    break;
                }
            }
            let mut uncut = wholly_inside;
            for i in 0..3 {
                if !uncut {
                    break;
                }
                uncut = self.crossings_bounded(t[i], t[(i + 1) % 3], budget)?.is_empty();
            }
            if uncut {
                if !budget.spend(self.poly.len()) {
                    return None;
                }
                uncut = !self.poly.iter().any(|p| strictly_in_triangle(*p, t));
            }
            if uncut {
                if !budget.keep(out.len().saturating_add(3), 3) {
                    return None;
                }
                out.extend_from_slice(t);
                continue;
            }
            for (c, cb) in &self.tris {
                if !budget.spend(1) {
                    return None;
                }
                if !cb.intersects(&tb) {
                    continue;
                }
                if !budget.spend(CLIP_CLIP_WORK) {
                    return None;
                }
                let poly = clip_convex(t, c);
                if let Some(first) = poly.first().copied() {
                    for w in poly.get(1..).unwrap_or(&[]).windows(2) {
                        if let (Some(b), Some(c)) = (w.first(), w.get(1)) {
                            if !budget.keep(out.len().saturating_add(3), 3) {
                                return None;
                            }
                            out.extend_from_slice(&[first, *b, *c]);
                        }
                    }
                }
            }
        }
        Some(out)
    }

    /// Clip a segment the other way round (an inverted XCLIP): the pieces outside the region.
    fn clip_segment_outside(&self, a: Vec2, b: Vec2, out: &mut Vec<(Vec2, Vec2)>) {
        if !a.is_finite() || !b.is_finite() {
            return;
        }
        if clip_segment(a, b, &self.bounds).is_none() {
            out.push((a, b));
            return;
        }
        let d = b - a;
        let mut prev = 0.0;
        for t in self.crossings(a, b).into_iter().chain(std::iter::once(1.0)) {
            if t - prev > 1e-12 && !self.contains(a + d * ((prev + t) / 2.0)) {
                out.push((a + d * prev, a + d * t));
            }
            prev = t;
        }
    }
    /// Clip a polyline to outside the region (an inverted XCLIP); the visible pieces.
    pub fn clip_polyline_outside(&self, pts: &[Vec2]) -> Vec<Vec<Vec2>> {
        self.clip_polyline_outside_within(pts, Cap::NONE).0
    }
    /// [`PolyClip::clip_polyline_outside`] within `cap`; false with the pieces when the cap
    /// stopped them.
    pub fn clip_polyline_outside_within(&self, pts: &[Vec2], cap: Cap) -> (Vec<Vec<Vec2>>, bool) {
        self.cut_polyline(pts, cap, PolyClip::clip_segment_outside)
    }
    /// Clip an infinite line (or a ray) to outside the region: the line cut where it crosses.
    pub fn clip_infinite_outside(&self, base: Vec2, dir: Vec2, ray: bool) -> Vec<Vec<Vec2>> {
        let len = dir.len();
        if !base.is_finite() || !dir.is_finite() || len < 1e-300 {
            return Vec::new();
        }
        let u = dir * (1.0 / len);
        // Far enough past the region and the base point that the cut pieces reach the view.
        let far = (self.bounds.width() + self.bounds.height() + (base - self.bounds.center()).len()) * 4.0 + 1e6;
        let a = if ray { base } else { base - u * far };
        self.clip_polyline_outside(&[a, base + u * far])
    }
    /// Fill triangles outside the region (an inverted XCLIP). A triangle wholly inside goes; one
    /// the outline crosses stays whole (fills are not cut against the outside).
    pub fn clip_triangles_outside(&self, tris: &[Vec2]) -> Vec<Vec2> {
        self.clip_triangles_outside_within(tris, usize::MAX).0
    }
    /// [`PolyClip::clip_triangles_outside`] up to `max` points; false with the triangles that fit
    /// when it stopped there.
    pub fn clip_triangles_outside_within(&self, tris: &[Vec2], max: usize) -> (Vec<Vec2>, bool) {
        let mut out = Vec::new();
        for t in tris.as_chunks::<3>().0 {
            let inside = t.iter().all(|p| self.contains(*p))
                && (0..3).all(|i| self.crossings(t[i], t[(i + 1) % 3]).is_empty())
                && !self.poly.iter().any(|p| strictly_in_triangle(*p, t));
            if !inside && !push_triangle(&mut out, *t, max) {
                return (out, false);
            }
        }
        (out, true)
    }
}

/// Clip a polygon to a triangle (Sutherland–Hodgman; the triangle is convex).
fn clip_convex(poly: &[Vec2], tri: &[Vec2; 3]) -> Vec<Vec2> {
    let [a, b, c] = *tri;
    let ccw = (b - a).cross(c - a) >= 0.0;
    let mut cur: Vec<Vec2> = poly.to_vec();
    for (p, q) in [(a, b), (b, c), (c, a)] {
        let (p, q) = if ccw { (p, q) } else { (q, p) };
        let e = q - p;
        let side = |x: Vec2| e.cross(x - p);
        let mut next = Vec::with_capacity(cur.len() + 2);
        let n = cur.len();
        for i in 0..n {
            let (Some(s), Some(t)) = (cur.get(i).copied(), cur.get((i + 1) % n).copied()) else { continue };
            let (ds, dt) = (side(s), side(t));
            if ds >= 0.0 {
                next.push(s);
            }
            if (ds >= 0.0) != (dt >= 0.0) {
                let k = ds / (ds - dt);
                if k.is_finite() {
                    next.push(s + (t - s) * k);
                }
            }
        }
        cur = next;
        if cur.len() < 3 {
            return Vec::new();
        }
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r() -> Bounds2 {
        Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0))
    }

    #[test]
    fn segments_and_polylines() {
        let (a, b) = clip_segment(Vec2::new(-5.0, 5.0), Vec2::new(15.0, 5.0), &r()).unwrap();
        assert!(a.near(Vec2::new(0.0, 5.0), 1e-9) && b.near(Vec2::new(10.0, 5.0), 1e-9));
        assert!(clip_segment(Vec2::new(-5.0, -5.0), Vec2::new(-1.0, 20.0), &r()).is_none());
        // In, out, back in: two pieces.
        let pieces = clip_polyline(&[Vec2::new(5.0, 5.0), Vec2::new(15.0, 5.0), Vec2::new(15.0, 8.0), Vec2::new(5.0, 8.0)], &r());
        assert_eq!(pieces.len(), 2);
        let (a, b) = clip_infinite(Vec2::new(5.0, 5.0), Vec2::new(1.0, 0.0), false, &r()).unwrap();
        assert!(a.near(Vec2::new(0.0, 5.0), 1e-9) && b.near(Vec2::new(10.0, 5.0), 1e-9));
        let (a, _) = clip_infinite(Vec2::new(5.0, 5.0), Vec2::new(1.0, 0.0), true, &r()).unwrap();
        assert!(a.near(Vec2::new(5.0, 5.0), 1e-9));
        assert!(clip_segment(Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, 1.0), &r()).is_none());
    }

    fn notched() -> PolyClip {
        // A concave "L": the square 0..10 without its top-right quarter.
        PolyClip::new(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(5.0, 10.0),
            Vec2::new(0.0, 10.0),
        ])
        .unwrap()
    }

    #[test]
    fn polygon_clip_lines_points_and_fills() {
        let c = notched();
        assert!(c.contains(Vec2::new(2.0, 8.0)) && !c.contains(Vec2::new(8.0, 8.0)));
        // A horizontal line through the notch keeps only the part left of x = 5.
        let pieces = c.clip_polyline(&[Vec2::new(-5.0, 8.0), Vec2::new(15.0, 8.0)]);
        assert_eq!(pieces.len(), 1);
        let p = &pieces[0];
        assert!(p[0].near(Vec2::new(0.0, 8.0), 1e-9) && p[1].near(Vec2::new(5.0, 8.0), 1e-9), "{p:?}");
        // Through the lower part: the whole width.
        let pieces = c.clip_polyline(&[Vec2::new(-5.0, 2.0), Vec2::new(15.0, 2.0)]);
        assert!(pieces[0][1].near(Vec2::new(10.0, 2.0), 1e-9));
        // An infinite line along the diagonal crosses the notch corner.
        assert!(!c.clip_infinite(Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), false).is_empty());
        // A fill over the whole square loses the notch: three quarters of the area.
        let fill =
            [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        let t = c.clip_triangles(&fill);
        let area: f64 = t.as_chunks::<3>().0.iter().map(|t| cadcraft_geom::shoelace(t).abs()).sum();
        assert!((area - 75.0).abs() < 1e-6, "{area}");
        assert!(t.iter().all(|p| !(p.x > 5.0 + 1e-9 && p.y > 5.0 + 1e-9)));
    }

    #[test]
    fn degenerate_and_hostile_outlines() {
        assert!(PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)]).is_none());
        assert!(PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 2.0)]).is_none());
        assert!(PolyClip::new(&[Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, f64::INFINITY), Vec2::new(2.0, 2.0)]).is_none());
        // Very dense outlines are thinned.
        let many: Vec<Vec2> = (0..100_000).map(|i| Vec2::polar(Vec2::ZERO, 5.0, i as f64 * std::f64::consts::TAU / 100_000.0)).collect();
        let c = PolyClip::new(&many).unwrap();
        assert!(c.polygon().len() <= MAX_CLIP_POINTS);
        assert!(c.contains(Vec2::ZERO));
        assert!(c.clip_polyline(&[Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, 1.0)]).is_empty());
    }

    /// A region whose triangles stop at the fill cap (#3636): a fill cut against them may lose
    /// what lies past them, and says so; one wholly inside, or away from the region, is not cut
    /// against them and says nothing. Nothing is drawn past the outline.
    #[test]
    fn a_region_past_the_fill_cap_says_which_fills_it_may_cut_short() {
        let square = |x: f64, y: f64, s: f64| {
            let (a, b, c, d) = (Vec2::new(x, y), Vec2::new(x + s, y), Vec2::new(x + s, y + s), Vec2::new(x, y + s));
            vec![a, b, c, a, c, d]
        };
        // Strips leaning each way, all crossing: the first leaning right runs from 0 <= x <= 0.5
        // at the bottom to 1024 <= x <= 1024.5 at the top, and the others cross it below y = 512.
        let strips = PolyClip::new(&crate::fill::tests::lattice(512)).unwrap();
        // Inside the first strip, near the bottom.
        let inside = square(0.3, 0.1, 0.1);
        assert!(!strips.may_leave_out(&inside) && strips.clip_triangles(&inside) == inside);
        // Across its left edge near the top, above where the region's triangles stop.
        let top = square(999.9, 1000.0, 0.2);
        assert!(strips.may_leave_out(&top) && strips.clip_triangles(&top).is_empty());
        // Corners inside it but edges across the strips crossing it: cut against the triangles too.
        let far = Vec2::new(600.25, 600.0);
        assert!(strips.contains(far) && strips.may_leave_out(&[Vec2::new(0.3, 0.1), Vec2::new(0.4, 0.1), far]));
        assert!(!strips.may_leave_out(&square(3000.0, 0.0, 1.0)));
        // A region filled whole leaves nothing out.
        let whole = PolyClip::new(&crate::fill::tests::lattice(21)).unwrap();
        assert!(!whole.may_leave_out(&top) && !whole.clip_triangles(&top).is_empty());
    }

    #[test]
    fn clips_stop_at_their_cap_and_say_so() {
        // A zigzag across the rectangle's top edge: a piece for each dip below it.
        let zig: Vec<Vec2> = (0..41).map(|i| Vec2::new(0.25 * f64::from(i), if i % 2 == 0 { 9.0 } else { 11.0 })).collect();
        let all = clip_polyline(&zig, &r());
        let n: usize = all.iter().map(Vec::len).sum();
        assert!(all.len() > 10 && n > all.len() * 2, "{} pieces, {n} points", all.len());
        assert_eq!(clip_polyline_within(&zig, &r(), Cap { points: n, pieces: all.len() }), (all.clone(), true));
        // Cut by points: a prefix of the pieces, the last of which may end early.
        let (cut, whole) = clip_polyline_within(&zig, &r(), Cap { points: n - 2, pieces: usize::MAX });
        assert!(!whole && cut.iter().map(Vec::len).sum::<usize>() <= n - 2);
        let last = cut.len() - 1;
        assert!(cut[..last] == all[..last] && all[last].starts_with(&cut[last]), "{cut:?}");
        // Cut by pieces.
        assert_eq!(clip_polyline_within(&zig, &r(), Cap { points: usize::MAX, pieces: 3 }), (all[..3].to_vec(), false));
        // Wholly inside but past the cap: not copied whole.
        let inside = [Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(3.0, 1.0), Vec2::new(4.0, 1.0)];
        assert_eq!(clip_polyline_within(&inside, &r(), Cap { points: 3, pieces: 1 }), (vec![inside[..3].to_vec()], false));

        // A comb of 1,000 teeth: a line across it is cut into 1,000 pieces, so the pieces of a
        // polyline can have about 1,000 times its points.
        let teeth = 1000;
        let mut comb = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0 * f64::from(teeth) - 1.0, 0.0)];
        for k in (0..teeth).rev() {
            let x = 2.0 * f64::from(k);
            comb.extend([Vec2::new(x + 1.0, 10.0), Vec2::new(x, 10.0)]);
            if k > 0 {
                comb.extend([Vec2::new(x, 1.0), Vec2::new(x - 1.0, 1.0)]);
            }
        }
        let c = PolyClip::new(&comb).unwrap();
        let line = [Vec2::new(-1.0, 5.0), Vec2::new(2.0 * f64::from(teeth), 5.0)];
        assert_eq!(c.clip_polyline(&line).len(), 1000);
        let (cut, whole) = c.clip_polyline_within(&line, Cap { points: 101, pieces: usize::MAX });
        assert!(!whole && cut.len() == 50 && cut.iter().all(|p| p.len() == 2), "{}", cut.len());
        assert_eq!(c.clip_polyline_within(&line, Cap { points: usize::MAX, pieces: 10 }).0.len(), 10);
        // Outside it: the gaps between the teeth and both ends.
        assert_eq!(c.clip_polyline_outside(&line).len(), 1001);
        let (cut, whole) = c.clip_polyline_outside_within(&line, Cap { points: usize::MAX, pieces: 10 });
        assert!(!whole && cut.len() == 10);

        // Triangles over the rectangle's corner: each becomes a fan of three.
        let corner = [Vec2::new(-0.5, -0.5), Vec2::new(1.5, 0.5), Vec2::new(0.5, 1.5)];
        let tris: Vec<Vec2> = corner.iter().copied().cycle().take(300).collect();
        let all = clip_triangles(&tris, &r());
        assert_eq!(all.len(), 900);
        assert_eq!(clip_triangles_within(&tris, &r(), 900), (all.clone(), true));
        assert_eq!(clip_triangles_within(&tris, &r(), 100), (all[..99].to_vec(), false));
        let c = notched();
        let all = c.clip_triangles(&tris);
        let (cut, whole) = c.clip_triangles_within(&tris, 30);
        assert!(!whole && cut.len() == 30 && all.len() > 30 && all.starts_with(&cut), "{} of {}", cut.len(), all.len());
        assert_eq!(c.clip_triangles_within(&tris, all.len()), (all, true));
        // Triangles wholly inside are kept whole, up to the cap too.
        let inside: Vec<Vec2> = [Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(1.0, 2.0)].iter().copied().cycle().take(30).collect();
        assert_eq!(c.clip_triangles_within(&inside, 10), (inside[..9].to_vec(), false));
        assert_eq!(c.clip_triangles_within(&inside, 30), (inside.clone(), true));
        // Outside the notched square, triangles away from it are kept whole.
        let away: Vec<Vec2> = [Vec2::new(20.0, 20.0), Vec2::new(21.0, 20.0), Vec2::new(20.0, 21.0)].iter().copied().cycle().take(30).collect();
        assert_eq!(c.clip_triangles_outside_within(&away, 10), (away[..9].to_vec(), false));
        assert_eq!(c.clip_triangles_outside_within(&away, 30), (away.clone(), true));
    }

    #[test]
    fn clip_triangles_stops_at_the_pair_budget() {
        // Triangles that cross the outline reach the region triangles; every pair counts, even empty ones.
        let c = notched();
        let tri = [Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0)];
        let tris: Vec<Vec2> = tri.iter().copied().cycle().take(3 * 1000).collect();
        let (_, whole) = c.clip_triangles_budget(&tris, usize::MAX, c.tris.len() * 999);
        assert!(!whole);
        let (out, whole) = c.clip_triangles_budget(&tris, usize::MAX, c.tris.len() * 1000);
        assert!(whole && !out.is_empty());
        assert_eq!(c.clip_triangles_within(&tris, usize::MAX), (out, true));
    }

    #[test]
    fn a_piece_the_cap_has_no_room_for_is_not_built() {
        // One piece fits the cap; the next one stops the pieces before any of its points are
        // copied.
        let mut pieces = Pieces::new(Cap { points: 1_000, pieces: 1 });
        pieces.segment(Vec2::new(1.0, 1.0), Vec2::new(10.0, 1.0));
        pieces.end();
        pieces.segment(Vec2::new(10.0, 2.0), Vec2::new(1.0, 2.0));
        assert!(pieces.cut && pieces.cur.is_empty() && pieces.points == 2, "{} points", pieces.points);
        // Through the rectangle: out past its right edge, back in, and on inside for 1,000 points.
        let back: Vec<Vec2> = [Vec2::new(1.0, 1.0), Vec2::new(11.0, 1.0), Vec2::new(11.0, 2.0), Vec2::new(1.0, 2.0)]
            .into_iter()
            .chain((0..1000).map(|i| Vec2::new(1.0 + f64::from(i % 2), 3.0 + f64::from(i) * 0.005)))
            .collect();
        let first = vec![Vec2::new(1.0, 1.0), Vec2::new(10.0, 1.0)];
        assert_eq!(clip_polyline_within(&back, &r(), Cap { points: usize::MAX, pieces: 1 }), (vec![first.clone()], false));
        // A piece that fits exactly, with nothing visible after it, is whole.
        assert_eq!(clip_polyline_within(&back[..3], &r(), Cap { points: 2, pieces: 1 }), (vec![first], true));
    }

    #[test]
    fn triangles() {
        let t = clip_triangles(&[Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0)], &r());
        assert!(!t.is_empty() && t.len().is_multiple_of(3));
        assert!(t.iter().all(|p| p.x >= -1e-9));
    }

    /// A mask with a bridged hole keeps the whole-triangle fast path only when no hole boundary
    /// lies inside that triangle. The hole here is [7,8] x [7,8], inside the image triangle
    /// (0,10), (10,10), (10,0), and its retraced bridge passes through the triangle's (10,10)
    /// corner where the crossing scan ignores the endpoint.
    #[test]
    fn a_triangle_over_an_enclosed_mask_hole_is_not_kept_whole() {
        let mask = [
            Vec2::new(-2.0, -2.0),
            Vec2::new(12.0, -2.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(8.0, 7.0),
            Vec2::new(7.0, 7.0),
            Vec2::new(7.0, 8.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(-2.0, 12.0),
        ];
        let c = PolyClip::new(&mask).expect("the mask has area");
        let tri = [Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)];
        let hole = Vec2::new(7.5, 7.5);
        assert!(tri.iter().all(|p| c.contains(*p)), "the triangle corners lie in the mask");
        assert!(!c.contains(hole), "the hole is not painted");
        let covers = |tris: &[Vec2]| tris.as_chunks::<3>().0.iter().any(|t| cadcraft_geom::point_in_polygon(&[t[0], t[1], t[2]], hole));
        let unbounded = c.clip_triangles(&tri);
        assert!(!unbounded.is_empty() && !covers(&unbounded), "the clipped triangle must not cover the hole: {unbounded:?}");
        let mut budget = WorkBudget::new(1_000_000, 3072);
        let bounded = c.clip_triangles_bounded(&tri, &mut budget).expect("the generous budget finishes");
        assert!(!covers(&bounded), "the bounded clip must not cover the hole either: {bounded:?}");
        assert_eq!(bounded, unbounded, "bounded and ordinary clips agree");
        // A simple mask containing the same triangle keeps the whole triangle unchanged.
        let square = PolyClip::new(&[Vec2::new(-1.0, -1.0), Vec2::new(11.0, -1.0), Vec2::new(11.0, 11.0), Vec2::new(-1.0, 11.0)]).unwrap();
        assert_eq!(square.clip_triangles(&tri), tri.to_vec());
        let mut budget = WorkBudget::new(1_000_000, 3072);
        assert_eq!(square.clip_triangles_bounded(&tri, &mut budget).expect("a simple inside triangle finishes"), tri.to_vec());
    }

    /// A bridge can enter and leave an enclosed hole at distinct vertices on the same edge, so
    /// distinct vertices do not prove a simple outline. No whole-triangle shortcut may cover the
    /// hole, in either clipping direction or either bounded/unbounded path.
    #[test]
    fn a_triangle_over_a_distinct_vertex_mask_hole_is_not_kept_whole() {
        let mask = [
            Vec2::new(-2.0, -2.0),
            Vec2::new(12.0, -2.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(8.0, 7.0),
            Vec2::new(7.0, 7.0),
            Vec2::new(7.0, 8.0),
            Vec2::new(8.5, 8.5),
            Vec2::new(13.0, 13.0),
            Vec2::new(-2.0, 13.0),
        ];
        assert_eq!(
            mask.iter().map(|p| (p.x.to_bits(), p.y.to_bits())).collect::<std::collections::HashSet<_>>().len(),
            mask.len(),
            "the fixture has distinct vertices"
        );
        let c = PolyClip::new(&mask).expect("the mask has area");
        let tri = [Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)];
        let hole = Vec2::new(7.5, 7.5);
        assert!(!c.contains(hole), "the hole is not painted");
        let covers = |tris: &[Vec2]| tris.as_chunks::<3>().0.iter().any(|t| cadcraft_geom::point_in_polygon(&[t[0], t[1], t[2]], hole));
        let unbounded = c.clip_triangles(&tri);
        assert!(!unbounded.is_empty() && !covers(&unbounded), "the clipped triangle must not cover the hole: {unbounded:?}");
        let mut budget = WorkBudget::new(1_000_000, 3072);
        let bounded = c.clip_triangles_bounded(&tri, &mut budget).expect("the generous budget finishes");
        assert!(!covers(&bounded), "the bounded clip must not cover the hole either: {bounded:?}");
        assert_eq!(bounded, unbounded, "bounded and ordinary clips agree");
        // The inverted clip keeps a triangle that covers part of the hole outside the region.
        assert!(!c.clip_triangles_outside(&tri).is_empty(), "an inside-looking triangle over the hole is not wholly inside");
        let mut budget = WorkBudget::new(1_000_000, 3072);
        let outside = c.clip_triangles_outside_bounded(&tri, &mut budget).expect("the inverted bounded clip finishes");
        assert!(!outside.is_empty(), "the bounded inverted clip keeps the triangle");
        let image = crate::DImage {
            raster: std::sync::Arc::new(cadcraft_doc::Raster::new(10, 10, vec![255; 400]).unwrap()),
            origin: Vec2::new(0.0, 10.0),
            right: Vec2::new(1.0, 0.0),
            down: Vec2::new(0.0, -1.0),
            clips: vec![mask.to_vec()],
            fade: 0,
        };
        let mut budget = WorkBudget::new(1_000_000, 3072);
        let image_tris = image_triangles_bounded(&image, &mut budget).expect("the image clip finishes");
        assert!(!covers(&image_tris), "the image's own clip must not cover its hole: {image_tris:?}");
    }

    #[test]
    fn a_bounded_clip_spends_its_work_and_stops_whole() {
        let c = notched();
        let fill =
            [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        let unbounded = c.clip_triangles(&fill);
        let mut enough = WorkBudget::new(100_000, usize::MAX);
        assert_eq!(c.clip_triangles_bounded(&fill, &mut enough).expect("a generous budget finishes the clip"), unbounded);
        assert!(enough.spent() > 0, "the bounded clip records its work");
        let spent = enough.spent();
        let mut short = WorkBudget::new(spent.saturating_sub(1), usize::MAX);
        assert!(c.clip_triangles_bounded(&fill, &mut short).is_none(), "a budget one unit short returns no partial clip");
        let mut capped = WorkBudget::new(100_000, 3);
        assert!(c.clip_triangles_bounded(&fill, &mut capped).is_none(), "a clip past the output cap is refused");
        assert!(capped.peak() > capped.out_cap(), "the attempted list is recorded before the refusal");
    }

    #[test]
    fn bounded_clip_charges_the_band_scans_before_its_inside_fast_path() {
        // A moderate comb has many vertical edges in band0. The small triangle sits in the
        // base strip below every notch: its result is unchanged, but checking it still scans
        // the band for contains/crossings. A fixed16-unit probe cannot pay for those scans.
        let mut poly = vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 10.0)];
        for x in (1..100).rev() {
            let x = f64::from(x);
            poly.push(Vec2::new(x, 10.0));
            poly.push(Vec2::new(x, 0.1));
            poly.push(Vec2::new(x - 0.5, 0.1));
            poly.push(Vec2::new(x - 0.5, 10.0));
        }
        poly.push(Vec2::new(0.0, 10.0));
        let region = PolyClip::new(&poly).unwrap();
        let tri = [Vec2::new(2.0, 0.01), Vec2::new(98.0, 0.01), Vec2::new(50.0, 0.05)];
        assert!(tri.iter().all(|p| region.contains(*p)), "the whole small triangle lies in the kept base strip");
        assert!(region.bands[region.band(0.01)].len() > 64, "the display band really contains more edge visits than the probe budget");
        let mut budget = WorkBudget::new(64, 3072);
        assert!(
            region.clip_triangles_bounded(&tri, &mut budget).is_none(),
            "the band scans must spend work before the inside fast path can return a triangle"
        );
    }

    #[test]
    fn a_repeated_band_crossing_buffer_is_held_to_its_cap() {
        // Forty slits in one slab: a segment along the slab meets both edges of every slit, so the
        // crossing buffer would hold eighty parameters. The output cap refuses the whole query
        // instead of letting the buffer grow first and deduplicating later, and the same query
        // within its cap is the unbounded answer.
        let mut pts = vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 10.0), Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0)];
        for i in 0..40 {
            let x = 1.0 + f64::from(i) * 2.0;
            pts.extend([Vec2::new(x, 2.0), Vec2::new(x, 8.0), Vec2::new(x + 0.5, 8.0), Vec2::new(x + 0.5, 2.0), Vec2::new(x, 2.0)]);
        }
        let region = PolyClip::new(&pts).unwrap();
        assert!(region.contains(Vec2::new(0.5, 5.0)), "the slab outside the slits is inside");
        assert!(!region.contains(Vec2::new(1.2, 5.0)), "a slit is an even-odd hole");
        let tri = [Vec2::new(0.5, 5.0), Vec2::new(99.0, 5.0), Vec2::new(0.5, 4.0)];
        let ordinary = region.clip_triangles(&tri);
        assert!(!ordinary.is_empty(), "the unbounded query returns the kept pieces");
        let mut capped = WorkBudget::new(10_000_000, 8);
        assert!(region.clip_triangles_bounded(&tri, &mut capped).is_none(), "a crossing buffer past the list cap refuses the whole query");
        let mut enough = WorkBudget::new(10_000_000, 3072);
        assert_eq!(
            region.clip_triangles_bounded(&tri, &mut enough).expect("the same query within its cap"),
            ordinary,
            "a bounded clip within its work and list caps is the ordinary answer"
        );
    }

    #[test]
    fn image_clipping_band_and_scratch_work_witness() {
        let mut poly = vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0)];
        for x in (1..20).rev() {
            let x = f64::from(x);
            poly.extend([Vec2::new(x, 10.0), Vec2::new(x, 0.1), Vec2::new(x - 0.5, 0.1), Vec2::new(x - 0.5, 10.0)]);
        }
        poly.push(Vec2::new(0.0, 10.0));
        let region = PolyClip::new(&poly).unwrap();
        let (a, b) = (Vec2::new(-1.0, -1.0), Vec2::new(21.0, 11.0));
        let edge = [a, b, b + Vec2::new(0.0, 0.2), a + Vec2::new(0.0, 0.2), a];
        assert!(!region.clip_polyline(&edge).is_empty(), "the real unbudgeted image clipping path returns geometry");
        let mut budget = WorkBudget::new(usize::MAX / 2, 65_536);
        for pair in edge.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if clip_segment(a, b, &region.bounds).is_none() {
                continue;
            }
            assert_eq!(
                region.crossings_bounded(a, b, &mut budget).unwrap(),
                region.crossings(a, b),
                "the bounded crossing path performs the same geometric query"
            );
        }
        let caller_charge = edge.len() * region.polygon().len() * 2 + edge.len();
        let all_band_entries: usize = region.bands.iter().map(Vec::len).sum();
        eprintln!(
            "polygon edges={}, band entries={all_band_entries}, caller charge={caller_charge}, measured crossing work={}, raw scratch peak={}",
            region.polygon().len(),
            budget.spent(),
            budget.peak()
        );
        assert!(caller_charge < 1000 && budget.spent() > 1000, "the real band/scratch/sort work exceeds the image caller's allowed charge");
        assert!(budget.peak() > region.polygon().len(), "repeated band entries grow the actual crossing buffer before deduplication");
    }

    fn image_polyline_comb() -> (PolyClip, Vec<Vec<Vec2>>) {
        let mut poly = vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0)];
        for x in (1..20).rev() {
            let x = f64::from(x);
            poly.extend([Vec2::new(x, 10.0), Vec2::new(x, 0.1), Vec2::new(x - 0.5, 0.1), Vec2::new(x - 0.5, 10.0)]);
        }
        poly.push(Vec2::new(0.0, 10.0));
        let (a, b) = (Vec2::new(-1.0, -1.0), Vec2::new(21.0, 11.0));
        (PolyClip::new(&poly).unwrap(), vec![vec![a, b, b + Vec2::new(0.0, 0.2), a + Vec2::new(0.0, 0.2), a]])
    }

    #[test]
    fn bounded_polylines_match_normal_and_inverted_geometry_and_order() {
        let (comb, image) = image_polyline_comb();
        let triangle = PolyClip::new(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]).unwrap();
        let mut lines = image;
        lines.extend([
            vec![Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(3.0, 2.0)],
            vec![Vec2::new(-2.0, -2.0), Vec2::new(-1.0, -1.0)],
            vec![Vec2::new(4.0, 4.0), Vec2::new(12.0, 4.0), Vec2::new(4.0, 8.0), Vec2::new(4.0, 4.0)],
            vec![Vec2::new(f64::NAN, 0.0), Vec2::ZERO],
            vec![Vec2::new(1.0, 1.0)],
        ]);
        for region in [comb, notched(), triangle] {
            for inverted in [false, true] {
                let expected: Vec<_> =
                    lines.iter().flat_map(|line| if inverted { region.clip_polyline_outside(line) } else { region.clip_polyline(line) }).collect();
                let mut full = WorkBudget::new(16_000_000, 65_536);
                assert_eq!(region.clip_polylines_bounded(&lines, inverted, &mut full).unwrap(), expected);
                let cost = full.spent();
                let mut exact = WorkBudget::new(cost, 65_536);
                assert_eq!(region.clip_polylines_bounded(&lines, inverted, &mut exact).unwrap(), expected);
                let mut short = WorkBudget::new(cost - 1, 65_536);
                assert!(region.clip_polylines_bounded(&lines, inverted, &mut short).is_none(), "refuse the whole result one work unit short");
                eprintln!("bounded polylines: inverted={inverted}, work={cost}, scratch/output peak={}, pieces={}", full.peak(), expected.len());
            }
        }
    }

    #[test]
    fn bounded_polylines_refuse_repeated_band_scratch_before_growth() {
        let (comb, lines) = image_polyline_comb();
        for inverted in [false, true] {
            let mut low_work = WorkBudget::new(1000, 65_536);
            assert!(comb.clip_polylines_bounded(&lines, inverted, &mut low_work).is_none());
            let mut low_scratch = WorkBudget::new(16_000_000, 128);
            assert!(comb.clip_polylines_bounded(&lines, inverted, &mut low_scratch).is_none());
            assert_eq!(low_scratch.peak(), 129, "the next scratch append refuses before it grows beyond 128");
        }
    }

    #[test]
    fn bounded_polylines_cap_total_output_across_pieces_and_inputs() {
        let square = PolyClip::new(&r().corners()).unwrap();
        let inside = vec![vec![Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0)], vec![Vec2::new(3.0, 1.0), Vec2::new(4.0, 1.0)]];
        let outside: Vec<_> = inside.iter().map(|line| line.iter().map(|p| *p - Vec2::new(20.0, 20.0)).collect()).collect();
        for (inverted, lines) in [(false, inside), (true, outside)] {
            let mut exact = WorkBudget::new(100_000, 4);
            assert_eq!(square.clip_polylines_bounded(&lines, inverted, &mut exact).unwrap(), lines, "two complete pieces fit the aggregate cap");
            let mut short = WorkBudget::new(100_000, 3);
            assert!(square.clip_polylines_bounded(&lines, inverted, &mut short).is_none(), "the second piece cannot grow the total to four vertices");
            assert_eq!(short.peak(), 4);
        }
    }
}
