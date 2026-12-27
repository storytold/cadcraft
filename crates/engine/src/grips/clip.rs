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
use cadcraft_geom::{Mat3, Vec2, shoelace};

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
    // The boundary is only there to work on while its frame is: XCLIPFRAME 0 hides it, and with
    // it the grips and the arrow. Every reader (grips, location, stretch, arrow) comes through
    // here, so a hot grip list from before the variable changed finds no boundary grip either.
    if d.header.i64("XCLIPFRAME", 2) == 0 {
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
    // About a local origin, so far from the origin a small boundary keeps its area.
    let area = shoelace(&w);
    if area.abs() <= 1e-12 {
        return None;
    }
    // Counter-clockwise outline: the outside is on the edge's right.
    let right = Vec2::new(edge.y, -edge.x).normalized();
    Some(ClipArrow { at: a.mid(b), out: if area > 0.0 { right } else { -right }, inverted: c.inverted })
}

/// `e` with boundary grips moved: each `(index, to)` takes boundary grip `index` (counted after
/// the reference's own grips by the caller) to `to`, in drawing coordinates. All the moves apply to
/// the boundary as it is now, so two hot corners of one rectangle keep their meaning. `None` when
/// a grip does not exist or the boundary would be one the renderer ignores (no area, or a
/// rectangle side shorter than XCLIP accepts) or an edge at a moved vertex would cross another.
pub(super) fn stretch(d: &Drawing, e: &Entity, moves: &[(usize, Vec2)]) -> Option<Entity> {
    let (_, c, m) = clipped(d, e)?;
    let inv = m.inverse()?;
    let mut targets = Vec::with_capacity(moves.len());
    for (i, to) in moves {
        let q = inv.apply(*to);
        if !to.is_finite() || !q.is_finite() {
            return None;
        }
        targets.push((*i, q));
    }
    let (points, moved) = if c.is_rectangle() {
        // Corner `j` of the rectangle: x on the max side for 1 and 2, y on the max side for 2 and 3.
        // A moved corner sets its two sides, the others stay (the opposite corner for one move).
        let poly = c.polygon();
        let (mut lo, mut hi) = (*poly.first()?, *poly.get(2)?);
        for (j, q) in &targets {
            if *j >= 4 {
                return None;
            }
            if matches!(j, 1 | 2) {
                hi.x = q.x;
            } else {
                lo.x = q.x;
            }
            if matches!(j, 2 | 3) {
                hi.y = q.y;
            } else {
                lo.y = q.y;
            }
        }
        (vec![lo, hi], None)
    } else {
        let mut p = c.points.clone();
        for (j, q) in &targets {
            *p.get_mut(*j)? = *q;
        }
        (p, Some(targets.iter().map(|(j, _)| *j).collect::<Vec<_>>()))
    };
    let nc = ClipBoundary { points, ..c.clone() };
    let poly = nc.polygon();
    if poly.len() < 3 || poly.len() > MAX_CLIP_VERTICES {
        return None;
    }
    let world: Vec<Vec2> = poly.iter().map(|p| m.apply(*p)).collect();
    if !valid_outline(&world, moved.as_deref()) {
        return None;
    }
    let mut out = e.clone();
    if let EntityKind::Insert(i) = &mut out.kind {
        i.clip = Some(nc);
    }
    Some(out)
}

/// Whether the outline `poly` (drawing coordinates) is one XCLIP would accept and the renderer
/// would draw, and the edges at the vertices `moved` (every edge when `None`) cross no other edge.
/// Only edges at moved vertices are checked (linear in the vertex count); `None` is a rectangle,
/// which has four edges.
fn valid_outline(poly: &[Vec2], moved: Option<&[usize]>) -> bool {
    let n = poly.len();
    // The renderer's own rule: no area, or a side of no extent, and it ignores the clip.
    if cadcraft_render::clip::PolyClip::new(poly).is_none() {
        return false;
    }
    // Edge `i` runs from vertex `i` to the next one; the edges at vertex `k` are `k - 1` and `k`.
    let mut tested: Vec<usize> = match moved {
        Some(ks) => ks.iter().flat_map(|k| [(k + n - 1) % n, *k]).collect(),
        None => (0..n).collect(),
    };
    tested.sort_unstable();
    tested.dedup();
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
