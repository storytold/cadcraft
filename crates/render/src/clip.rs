//! Clipping against axis-aligned rectangles (viewport contents, plot sheets) and against
//! arbitrary polygons (clipped viewports, [`PolyClip`]).

use cadcraft_doc::EntityKind;
use cadcraft_geom::{Bounds2, Polyline, Vec2};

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
    // Fast path: everything inside. The polyline is its one piece, cut to the cap when it has
    // more points: a prefix of its own points, not rebuilt from its clipped segments, whose ends
    // can round at large coordinates and then start pieces of their own.
    if pts.iter().all(|p| r.contains(*p)) {
        let n = if cap.pieces == 0 { 0 } else { pts.len().min(cap.points) };
        let piece = pts.get(..n).filter(|piece| piece.len() >= 2).map(|piece| vec![piece.to_vec()]).unwrap_or_default();
        return (piece, n == pts.len() || pts.len() < 2);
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

/// Most points a fill cut to a clip outline makes ([`PolyClip::clip_triangles_within`]; hostile
/// files): past it the rest of the fill is left out.
pub const MAX_OUTLINE_FILL_POINTS: usize = 6_000_000;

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
    /// Indices into `tris` of the triangles whose y range meets each band (at most
    /// [`TRI_BAND_SPAN`] bands of it), so a fill triangle meets only the clip triangles near it.
    tri_bands: Vec<Vec<u32>>,
    /// Indices of the triangles spanning more bands than that: tested against every fill triangle.
    tall_tris: Vec<u32>,
    /// Whether `tris` cover the whole region: false when they stopped at the fill cap (#3636).
    tris_whole: bool,
}

/// Most bands one clip triangle is registered in; a taller one goes to [`PolyClip::tall_tris`].
const TRI_BAND_SPAN: usize = 8;

/// Most (input triangle, region triangle) pairs one clip examines: a crafted file can hold millions
/// of each, and pairs that clip to nothing never grow the output (#4268). An append over many fills
/// cut to an outline gives each this many until one is stopped here, and the fills after that one
/// none.
pub(crate) const MAX_CLIP_PAIRS: usize = 64_000_000;

#[cfg(test)]
thread_local! {
    /// The (input triangle, region triangle) pairs examined on this thread, for tests that count work.
    pub(crate) static PAIRS_EXAMINED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl PolyClip {
    /// A clip region for `poly` (see [`clean_polygon`]); `None` for a degenerate outline.
    pub fn new(poly: &[Vec2]) -> Option<PolyClip> {
        let poly = clean_polygon(poly.to_vec())?;
        let bounds = Bounds2::from_points(poly.iter().copied());
        let band_h = bounds.height() / BANDS as f64;
        let mut bands: Vec<Vec<u32>> = vec![Vec::new(); BANDS];
        let n = poly.len();
        let mut clip = PolyClip {
            poly: Vec::new(),
            bounds,
            bands: Vec::new(),
            band_h,
            tris: Vec::new(),
            tri_bands: vec![Vec::new(); BANDS],
            tall_tris: Vec::new(),
            tris_whole: true,
        };
        for i in 0..n {
            let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % n)) else { continue };
            let (lo, hi) = (clip.band(a.y.min(b.y)), clip.band(a.y.max(b.y)));
            for band in bands.iter_mut().take(hi + 1).skip(lo) {
                band.push(i as u32);
            }
        }
        let (tris, whole) = crate::fill::triangulate_evenodd_whole(std::slice::from_ref(&poly));
        clip.tris_whole = whole;
        clip.tris = tris
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| (*t, Bounds2::from_points(t.iter().copied())))
            .filter(|(_, b)| b.width() > 0.0 && b.height() > 0.0)
            .collect();
        for k in 0..clip.tris.len() {
            let Some((_, tb)) = clip.tris.get(k) else { continue };
            let (lo, hi) = (clip.band(tb.min.y), clip.band(tb.max.y));
            if hi - lo >= TRI_BAND_SPAN {
                clip.tall_tris.push(k as u32);
            } else {
                for band in clip.tri_bands.iter_mut().take(hi + 1).skip(lo) {
                    band.push(k as u32);
                }
            }
        }
        clip.poly = poly;
        clip.bands = bands;
        Some(clip)
    }
    /// The outline's vertices.
    pub fn polygon(&self) -> &[Vec2] {
        &self.poly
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
        // An overflow to +inf saturates to the last band, so a huge y is not taken for band 0.
        if k > 0.0 { (k as usize).min(BANDS - 1) } else { 0 }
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
    /// [`PolyClip::clip_triangles`] up to `max` points, and never past
    /// [`MAX_OUTLINE_FILL_POINTS`] points or `MAX_CLIP_PAIRS` triangle pairs (for hostile files);
    /// false with the triangles that fit when it stopped at any of them.
    pub fn clip_triangles_within(&self, tris: &[Vec2], max: usize) -> (Vec<Vec2>, bool) {
        let mut pairs = MAX_CLIP_PAIRS;
        self.clip_triangles_spending(tris, max, &mut pairs)
    }
    /// [`PolyClip::clip_triangles_within`] spending `pairs`, the (input triangle, region triangle)
    /// pairs it may still examine, however little each one yields: false once a triangle needs
    /// more than are left.
    pub(crate) fn clip_triangles_spending(&self, tris: &[Vec2], max: usize, pairs: &mut usize) -> (Vec<Vec2>, bool) {
        let max = max.min(MAX_OUTLINE_FILL_POINTS);
        let mut out = Vec::new();
        let mut near: Vec<u32> = Vec::new();
        for t in tris.as_chunks::<3>().0 {
            let tb = Bounds2::from_points(t.iter().copied());
            if !tb.intersects(&self.bounds) {
                continue;
            }
            // Wholly inside: no outline edge crosses it.
            if t.iter().all(|p| self.contains(*p)) && (0..3).all(|i| self.crossings(t[i], t[(i + 1) % 3]).is_empty()) {
                if !push_triangle(&mut out, *t, max) {
                    return (out, false);
                }
                continue;
            }
            let Some(left) = pairs.checked_sub(self.tris.len()) else {
                return (out, false);
            };
            *pairs = left;
            #[cfg(test)]
            PAIRS_EXAMINED.with(|n| n.set(n.get() + self.tris.len()));
            // The clip triangles near `t`, in clip order (the same output as a scan of all of them).
            let (lo, hi) = (self.band(tb.min.y), self.band(tb.max.y));
            near.clear();
            near.extend_from_slice(&self.tall_tris);
            for band in self.tri_bands.iter().take(hi + 1).skip(lo) {
                near.extend_from_slice(band);
            }
            near.sort_unstable();
            near.dedup();
            for (c, cb) in near.iter().filter_map(|&k| self.tris.get(k as usize)) {
                if !cb.intersects(&tb) {
                    continue;
                }
                if !push_fan(&mut out, &clip_convex(t, c), max) {
                    return (out, false);
                }
            }
        }
        (out, true)
    }

    /// The pairs a triangle cut against the region costs ([`PolyClip::clip_triangles_spending`]):
    /// one for each region triangle.
    pub(crate) fn pairs_per_triangle(&self) -> usize {
        self.tris.len()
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
            let inside = t.iter().all(|p| self.contains(*p)) && (0..3).all(|i| self.crossings(t[i], t[(i + 1) % 3]).is_empty());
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

    /// A fill clipped through the band index equals the same fill against a plain scan of every clip
    /// triangle (the unindexed result), for a boundary with tall and short triangles.
    #[test]
    fn indexed_triangle_clipping_equals_a_full_scan() {
        // A comb: tall teeth over a base, so its triangles span many bands.
        let mut poly = vec![Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0)];
        for i in (0..20).rev() {
            let x = i as f64 * 2.0;
            poly.extend([
                Vec2::new(x + 2.0, 20.0),
                Vec2::new(x + 1.0, 20.0),
                Vec2::new(x + 1.0, 2.0),
                Vec2::new(x + 0.5, 2.0),
                Vec2::new(x + 0.5, 20.0),
                Vec2::new(x, 20.0),
            ]);
        }
        let c = PolyClip::new(&poly).unwrap();
        assert!(!c.tall_tris.is_empty());
        let fill: Vec<Vec2> = (0..30)
            .flat_map(|i| {
                let (x, y) = (i as f64 * 1.3, (i % 7) as f64 * 2.5);
                [Vec2::new(x, y), Vec2::new(x + 6.0, y), Vec2::new(x + 2.0, y + 9.0)]
            })
            .collect();
        let got = c.clip_triangles(&fill);
        let mut scan = c.clone();
        scan.tri_bands = vec![(0..scan.tris.len() as u32).collect(); BANDS];
        scan.tall_tris.clear();
        assert_eq!(got, scan.clip_triangles(&fill));
        assert!(!got.is_empty());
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
        let (_, whole) = c.clip_triangles_spending(&tris, usize::MAX, &mut (c.tris.len() * 999));
        assert!(!whole);
        let mut left = c.tris.len() * 1000;
        let (out, whole) = c.clip_triangles_spending(&tris, usize::MAX, &mut left);
        assert!(whole && !out.is_empty() && left == 0, "{left} pairs left");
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

    #[test]
    fn a_polyline_inside_past_the_cap_keeps_its_own_points() {
        // Wholly inside, a polyline with more points than the cap keeps its first points as they
        // are. Rebuilt from its segments, the end of the first one rounds from 1 to 0 next to
        // 1e16, so the next segment, which starts at 1, started a second piece that a one-piece
        // cap has no room for: two points were kept, one of them moved.
        let pts: Vec<Vec2> = [1e16, 1.0, 4.0, 7.0].into_iter().map(|x| Vec2::new(x, 0.0)).collect();
        let r = Bounds2::new(Vec2::new(0.0, -1.0), Vec2::new(2e16, 1.0));
        let one = |points| Cap { points, pieces: 1 };
        assert_eq!(clip_polyline_within(&pts, &r, one(3)), (vec![pts[..3].to_vec()], false));
        assert_eq!(clip_polyline_within(&pts, &r, one(4)), (vec![pts.clone()], true));
        // A cap with room for less than a piece of two points keeps nothing.
        assert_eq!(clip_polyline_within(&pts, &r, one(1)), (Vec::new(), false));
        assert_eq!(clip_polyline_within(&pts, &r, Cap { points: 10, pieces: 0 }), (Vec::new(), false));
        // A single point draws nothing, and leaves nothing out.
        assert_eq!(clip_polyline_within(&pts[..1], &r, Cap { points: 0, pieces: 0 }), (Vec::new(), true));
    }

    #[test]
    fn an_outline_fill_stops_at_its_ceiling_and_never_passes_it() {
        let c = PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]).unwrap();
        let n = MAX_OUTLINE_FILL_POINTS / 3;
        // Triangles wholly inside are kept as they are: as many as the ceiling holds are whole,
        // and one more is left out and said so.
        let small = [Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(1.0, 2.0)];
        let mut tris: Vec<Vec2> = small.into_iter().cycle().take(3 * (n + 1)).collect();
        let (out, whole) = c.clip_triangles_within(&tris[..3 * n], usize::MAX);
        assert!(whole && out.len() == MAX_OUTLINE_FILL_POINTS, "{}", out.len());
        let (out, whole) = c.clip_triangles_within(&tris, usize::MAX);
        assert!(!whole && out.len() == MAX_OUTLINE_FILL_POINTS, "{}", out.len());
        // A triangle around the region is cut against each of its triangles: with room for one
        // more triangle, the cut stops before the next, not after the triangle around it is done.
        tris.truncate(3 * (n - 1));
        tris.extend([Vec2::new(-10.0, -10.0), Vec2::new(40.0, -10.0), Vec2::new(-10.0, 40.0)]);
        let (out, whole) = c.clip_triangles_within(&tris, usize::MAX);
        assert!(!whole && out.len() == MAX_OUTLINE_FILL_POINTS, "{}", out.len());
    }
}
