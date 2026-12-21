//! Grips of a clipped block or xref reference's boundary: one per boundary vertex, dragged to
//! reshape the clip, and the invert arrow on the boundary's first edge (see `xclip`).
//!
//! The vertex grips follow the reference's own grips in the list [`super::shown_grips`] returns,
//! so the generic grip machinery (hot grips, the GRIP command, `grip.move`) drags them. The arrow
//! is not an indexed grip: a click on it runs `xclip` with the `invert` option.
//!
//! Annotative references are left out: their grips are worked out at the annotation scale they
//! show at, which the boundary grips do not follow.

use cadcraft_doc::{ClipBoundary, Drawing, Entity, EntityKind, Insert, MAX_CLIP_VERTICES, is_annotative};
use cadcraft_geom::{Mat3, Vec2};

/// Longest boundary whose edges are checked for crossing when a vertex is dragged (the check is
/// quadratic in the vertex count).
const MAX_CROSS_CHECK: usize = 512;

/// The invert arrow of a clipped reference, in drawing coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipArrow {
    /// The midpoint of the boundary's first edge.
    pub at: Vec2,
    /// Unit vector pointing out of the boundary, perpendicular to that edge.
    pub out: Vec2,
    /// Whether the clip is inverted now (what is inside the boundary is hidden).
    pub inverted: bool,
}

/// The reference, its clip and the block-to-drawing transform, when `e` is a clipped reference
/// whose boundary shows grips.
fn clipped<'a>(d: &Drawing, e: &'a Entity) -> Option<(&'a Insert, &'a ClipBoundary, Mat3)> {
    let EntityKind::Insert(i) = &e.kind else { return None };
    let c = i.clip.as_ref().filter(|c| c.active())?;
    if is_annotative(e) {
        return None;
    }
    let m = i.transform(d.block(&i.block)?.base.xy());
    m.inverse()?;
    Some((i, c, m))
}

/// The boundary grips of `e` in drawing coordinates: the outline's vertices, in the boundary's
/// order (a rectangle's four corners from its lower left, counter-clockwise in the block).
/// Empty when `e` is not a clipped reference.
pub(super) fn vertex_grips(d: &Drawing, e: &Entity) -> Vec<Vec2> {
    let Some((_, c, m)) = clipped(d, e) else { return Vec::new() };
    c.polygon().into_iter().map(|p| m.apply(p)).collect()
}

/// The invert arrow of `e`, when it is a clipped reference.
pub fn clip_arrow(d: &Drawing, e: &Entity) -> Option<ClipArrow> {
    let (_, c, m) = clipped(d, e)?;
    let w: Vec<Vec2> = c.polygon().into_iter().map(|p| m.apply(p)).collect();
    let (a, b) = (*w.first()?, *w.get(1)?);
    let edge = b - a;
    if edge.len() <= 1e-12 {
        return None;
    }
    let area: f64 = w.iter().zip(w.iter().cycle().skip(1)).map(|(p, q)| p.cross(*q)).sum();
    if area.abs() <= 1e-12 {
        return None;
    }
    // Counter-clockwise outline: the outside is on the edge's right.
    let right = Vec2::new(edge.y, -edge.x).normalized();
    Some(ClipArrow { at: a.mid(b), out: if area > 0.0 { right } else { -right }, inverted: c.inverted })
}

/// `e` with boundary grip `index` (counted after the reference's own grips by the caller) moved
/// to `to`, in drawing coordinates. `None` when the grip does not exist or the boundary would
/// enclose no area or cross itself.
pub(super) fn stretch(d: &Drawing, e: &Entity, index: usize, to: Vec2) -> Option<Entity> {
    if !to.is_finite() {
        return None;
    }
    let (_, c, m) = clipped(d, e)?;
    let q = m.inverse()?.apply(to);
    if !q.is_finite() {
        return None;
    }
    // The vertex that moves, for a polygon: only the edges it touches are checked for crossings, so
    // a boundary that already crosses itself elsewhere can still be edited.
    let moved = (!c.is_rectangle()).then_some(index);
    let points = if c.is_rectangle() {
        // Two corners of a rectangle: the dragged corner moves, the opposite one stays.
        let poly = c.polygon();
        if index >= poly.len() {
            return None;
        }
        vec![*poly.get((index + 2) % 4)?, q]
    } else {
        let mut p = c.points.clone();
        *p.get_mut(index)? = q;
        p
    };
    let nc = ClipBoundary { points, ..c.clone() };
    let poly = nc.polygon();
    if poly.len() < 3 || poly.len() > MAX_CLIP_VERTICES || !valid_outline(&poly, moved) {
        return None;
    }
    let mut out = e.clone();
    if let EntityKind::Insert(i) = &mut out.kind {
        i.clip = Some(nc);
    }
    Some(out)
}

/// Whether `poly` encloses an area and (up to [`MAX_CROSS_CHECK`] vertices) the edges at vertex
/// `moved` (every edge when `None`) cross no other edge.
fn valid_outline(poly: &[Vec2], moved: Option<usize>) -> bool {
    let n = poly.len();
    let area: f64 = (0..n).map(|i| poly[i].cross(poly[(i + 1) % n])).sum();
    if area.abs() <= 1e-12 {
        return false;
    }
    if n > MAX_CROSS_CHECK {
        return true;
    }
    // Edge `i` runs from vertex `i` to the next one; the edges at vertex `k` are `k - 1` and `k`.
    let tested: Vec<usize> = match moved {
        Some(k) => vec![(k + n - 1) % n, k],
        None => (0..n).collect(),
    };
    for &i in &tested {
        for j in 0..n {
            // An edge is not tested against itself or the edges that share a vertex with it.
            if j == i || j == (i + 1) % n || i == (j + 1) % n {
                continue;
            }
            if crosses(poly[i], poly[(i + 1) % n], poly[j], poly[(j + 1) % n]) {
                return false;
            }
        }
    }
    true
}

/// Whether segments `a`-`b` and `c`-`d` cross or touch.
fn crosses(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return true;
    }
    // A vertex lying on the other edge is a touch.
    let on =
        |p: Vec2, q: Vec2, r: Vec2| side(p, q, r) == 0.0 && r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y);
    on(c, d, a) || on(c, d, b) || on(a, b, c) || on(a, b, d)
}
