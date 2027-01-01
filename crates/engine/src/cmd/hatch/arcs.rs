//! Exact arcs in traced hatch boundaries (#1167).
//!
//! The boundary search works on flattened curves, so a loop traced around an internal point
//! comes out as chords: a hatch in a circle had 158 straight edges and the wrong area. Each
//! traced edge knows the input polyline it lies on, and each input polyline is one piece of one
//! object (a line, a circle, an arc or one segment of a polyline), so nothing is guessed from
//! nearby geometry: a run of edges on the same circular piece becomes one bulged vertex again,
//! and the corners move onto the exact curves (where a line or another circle crosses).

use std::collections::{BTreeSet, HashMap};

use cadcraft_doc::{Entity, EntityKind, Prim};
use cadcraft_geom::{Circle, Line, PolyVertex, Segment, Vec2, arc_to_bulge, circle_circle, line_circle, shoelace};

/// The exact curve behind one input polyline.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Piece {
    Line(Line),
    Circle(Circle),
}

/// The exact piece behind each of `e`'s `n` outline polylines (one per primitive, in order, as
/// `select::hit_polylines` makes them), or `None` for each when `e` isn't made of lines and
/// circular arcs or the count doesn't match.
pub(crate) fn pieces_of(e: &Entity, n: usize) -> Vec<Option<Piece>> {
    if !matches!(e.kind, EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_) | EntityKind::LwPolyline(_)) {
        return vec![None; n];
    }
    let prims = e.kind.prims();
    if prims.len() != n {
        return vec![None; n];
    }
    prims
        .iter()
        .map(|p| match p {
            Prim::Seg(Segment::Line(l)) => Some(Piece::Line(*l)),
            Prim::Seg(Segment::Arc { arc, .. }) => Some(Piece::Circle(Circle::new(arc.center, arc.radius))),
            Prim::Circle(c) => Some(Piece::Circle(*c)),
            _ => None,
        })
        .collect()
}

/// For each circle piece the traced edges use, one piece per circle: itself, or an earlier one on
/// the same circle within `eps`. Two curves on one circle are each flattened at their own points,
/// so their chords cross and a loop along them switches between the two; it is one arc only if
/// they count as one. The circle kept is one of theirs, not a fit.
#[expect(clippy::cast_possible_truncation, reason = "A cell number saturates, and a match is still checked against the circle itself.")]
fn one_per_circle(edges: &[Option<usize>], pieces: &[Option<Piece>], eps: f64) -> HashMap<usize, (usize, Circle)> {
    let used: BTreeSet<usize> = edges.iter().copied().flatten().collect();
    // Kept circles by the cell of their centre and radius: a match is in the same cell or the next.
    let cell = |v: f64| (v / eps).floor() as i64;
    let mut kept: HashMap<(i64, i64, i64), Vec<(usize, Circle)>> = HashMap::new();
    let mut out = HashMap::new();
    for k in used {
        let Some(Some(Piece::Circle(c))) = pieces.get(k).copied() else { continue };
        let (x, y, r) = (cell(c.center.x), cell(c.center.y), cell(c.radius));
        let near =
            |o: &Circle| (o.center.x - c.center.x).abs() <= eps && (o.center.y - c.center.y).abs() <= eps && (o.radius - c.radius).abs() <= eps;
        let found = (-1..=1).flat_map(|i| (-1..=1).flat_map(move |j| (-1..=1).map(move |l| (i, j, l)))).find_map(|(i, j, l)| {
            let key = (x.saturating_add(i), y.saturating_add(j), r.saturating_add(l));
            kept.get(&key)?.iter().find(|(_, o)| near(o)).copied()
        });
        let one = found.unwrap_or_else(|| {
            kept.entry((x, y, r)).or_default().push((k, c));
            (k, c)
        });
        out.insert(k, one);
    }
    out
}

/// Whether the closed loop `pts` goes once round `center`. A loop out along one arc and back along
/// another of the same circle doesn't.
fn goes_round(pts: &[Vec2], center: Vec2) -> bool {
    let ends = pts.iter().skip(1).chain(pts.first());
    let turn: f64 = pts.iter().zip(ends).map(|(a, b)| (*a - center, *b - center)).map(|(u, v)| u.cross(v).atan2(u.dot(v))).sum();
    turn.abs() > std::f64::consts::PI
}

/// The vertices of a run from `p` that turns through `sweep` about the centre of `c`: one, or two
/// half arcs when several curves (`joined`) make it go all the way round, as where a line joins a
/// circle drawn as two arcs to the outline: one bulge can't say a full turn. A circle that is one
/// object is taken out of the hatch as an island of its own, so its run stays one vertex.
fn run_vertices(p: Vec2, sweep: f64, c: &Circle, joined: bool) -> Vec<PolyVertex> {
    let vertex = |p: Vec2, sweep: f64| {
        let bulge = arc_to_bulge(sweep);
        PolyVertex::with_bulge(p, if bulge.is_finite() { bulge } else { 0.0 })
    };
    // A little short of a full turn too: the chord is so short there that an end slightly off the
    // circle would tilt the whole arc.
    if joined && sweep.abs() > std::f64::consts::TAU - 0.5 {
        let half = sweep / 2.0;
        return vec![vertex(p, half), vertex(Vec2::polar(c.center, c.radius, c.center.angle_to(p) + half), half)];
    }
    vec![vertex(p, sweep)]
}

/// The loop `pts` (edge `i` from `pts[i]` to the next vertex, closed) with its circular runs
/// as bulged vertices. `edges` names each edge's input polyline, `pieces` each polyline's exact
/// curve; `tol` is the flattening tolerance the polylines were made with. Anything that doesn't
/// check out stays as traced.
pub(crate) fn with_arcs(pts: &[Vec2], edges: &[Option<usize>], pieces: &[Option<Piece>], tol: f64) -> Vec<PolyVertex> {
    let n = pts.len();
    let plain = || pts.iter().map(|p| PolyVertex::new(*p)).collect::<Vec<_>>();
    if n < 3 || edges.len() != n || !(tol.is_finite() && tol > 0.0) || pts.iter().any(|p| !p.is_finite()) {
        return plain();
    }
    let at = |i: usize| pts.get(i % n).copied().unwrap_or_default();
    let piece = |i: usize| edges.get(i % n).copied().flatten().and_then(|k| pieces.get(k).copied().flatten());
    // A chord of a curve flattened to `tol` stays within `tol` of it; corners split where two
    // chords cross may be a little further.
    let slack = tol * 4.0;
    let near_circle = |c: &Circle, q: Vec2| (c.center.dist(q) - c.radius).abs() <= slack.min(c.radius * 0.5);
    // Curves are on one circle when they differ by rounding only: far below the flattening
    // tolerance, so curves merely close to each other stay apart.
    let circles = one_per_circle(edges, pieces, tol * 1e-4);
    // The circle each edge lies on: its piece is a circle and both ends and the middle are on
    // it (the middle, so a long chord across the circle doesn't pass for an arc).
    let circ: Vec<Option<(usize, Circle)>> = (0..n)
        .map(|i| {
            let (k, c) = edges.get(i).copied().flatten().and_then(|k| circles.get(&k).copied())?;
            let (a, b) = (at(i), at(i + 1));
            (c.radius.is_finite() && c.radius > 0.0 && near_circle(&c, a) && near_circle(&c, b) && near_circle(&c, a.mid(b))).then_some((k, c))
        })
        .collect();
    let key = |i: usize| circ.get(i % n).copied().flatten().map(|(k, _)| k);
    if circ.iter().all(Option::is_none) {
        return plain();
    }
    let ccw = shoelace(pts) > 0.0;
    // One whole circle: two half circles, as a hatch made by selecting the circle has.
    if let Some(Some((k0, c))) = circ.first().copied()
        && (0..n).all(|i| key(i) == Some(k0))
    {
        if !goes_round(pts, c.center) {
            return plain();
        }
        let b = if ccw { 1.0 } else { -1.0 };
        return vec![PolyVertex::with_bulge(c.center - Vec2::X * c.radius, b), PolyVertex::with_bulge(c.center + Vec2::X * c.radius, b)];
    }
    let line_of = |i: usize| match piece(i) {
        Some(Piece::Line(l)) if l.a != l.b && [at(i), at(i + 1)].iter().all(|q| ((*q - l.a).cross(l.b - l.a) / l.a.dist(l.b)).abs() <= slack) => {
            Some(l)
        }
        _ => None,
    };
    let onto = |c: &Circle, q: Vec2| {
        let d = q - c.center;
        if d.len() > 0.0 { c.center + d.normalized() * c.radius } else { q }
    };
    // Vertex `i` (between edges `i - 1` and `i`) on the exact curves: where the two pieces
    // cross, nearest the traced corner, or else moved onto the circle it is on.
    let corner = |i: usize| -> Vec2 {
        let p = at(i);
        let (prev, next) = (circ.get((i + n - 1) % n).copied().flatten(), circ.get(i % n).copied().flatten());
        let crossings: Vec<Vec2> = match (prev, next) {
            (Some((_, a)), Some((_, b))) => circle_circle(&a, &b),
            (Some((_, c)), None) => line_of(i).map(|l| line_circle(&l, &c).into_iter().map(|x| x.0).collect()).unwrap_or_default(),
            (None, Some((_, c))) => line_of(i + n - 1).map(|l| line_circle(&l, &c).into_iter().map(|x| x.0).collect()).unwrap_or_default(),
            (None, None) => return p,
        };
        // Where two curves cross at a shallow angle, a corner off them by the flattening
        // tolerance can be off along them by up to about √(2·r·tolerance): the crossing nearest
        // the traced corner is taken within that reach, when no other crossing is as near.
        let r = prev.or(next).map_or(0.0, |(_, c)| c.radius);
        let reach = slack * 2.0 + (2.0 * r * slack).sqrt();
        let mut xs: Vec<(f64, Vec2)> = crossings.into_iter().filter(|x| x.is_finite()).map(|x| (x.dist(p), x)).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        match (xs.first(), xs.get(1)) {
            (Some(&(d, x)), second) if d <= reach && second.is_none_or(|&(d2, _)| d2 > 2.0 * d + slack) => x,
            _ => prev.or(next).map_or(p, |(_, c)| onto(&c, p)),
        }
    };
    // Start where a run begins, so no run wraps past the end.
    let Some(s) = (0..n).find(|&i| key(i) != key(i + n - 1)) else { return plain() };
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let e = (s + i) % n;
        let p = corner(e);
        let Some((k, c)) = circ.get(e).copied().flatten() else {
            out.push(PolyVertex::new(p));
            i += 1;
            continue;
        };
        // The angle the run turns through about the centre, edge by edge.
        let mut sweep = 0.0;
        let mut a = p;
        let mut j = i;
        while j < n && key(s + j) == Some(k) {
            let last = j + 1 >= n || key(s + j + 1) != Some(k);
            let b = if last { corner(s + j + 1) } else { at(s + j + 1) };
            let (u, v) = (a - c.center, b - c.center);
            sweep += u.cross(v).atan2(u.dot(v));
            a = b;
            j += 1;
        }
        let joined = (i..j).any(|x| edges.get((s + x) % n) != edges.get(e));
        out.extend(run_vertices(p, sweep, &c, joined));
        i = j;
    }
    if out.len() < 2 { plain() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circle of radius 10 traced as 16 chords that switch between two curves.
    fn traced(second: Circle) -> Vec<PolyVertex> {
        let n = 16;
        let pts: Vec<Vec2> = (0..n)
            .map(|i| {
                let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).sin_cos();
                Vec2::new(cos, sin) * 10.0
            })
            .collect();
        let edges: Vec<Option<usize>> = (0..n).map(|i| Some(usize::from(i % 2 == 1))).collect();
        let pieces = [Some(Piece::Circle(Circle::new(Vec2::ZERO, 10.0))), Some(Piece::Circle(second))];
        with_arcs(&pts, &edges, &pieces, 0.3)
    }

    #[test]
    fn curves_that_differ_by_rounding_are_one_circle_and_keep_its_exact_centre_and_radius() {
        let vs = traced(Circle::new(Vec2::new(1e-12, -1e-12), 10.0 + 1e-12));
        let ends: Vec<(Vec2, f64)> = vs.iter().map(|v| (v.p, v.bulge)).collect();
        assert_eq!(ends, [(Vec2::new(-10.0, 0.0), 1.0), (Vec2::new(10.0, 0.0), 1.0)]);
    }

    #[test]
    fn a_loop_out_along_one_arc_and_back_along_another_is_no_circle() {
        let on = |degrees: f64| Vec2::new(degrees.to_radians().cos(), degrees.to_radians().sin()) * 10.0;
        let pts = [on(0.0), on(20.0), on(40.0), on(30.0), on(10.0)];
        let edges = [Some(0), Some(0), Some(1), Some(1), Some(1)];
        let pieces = [Some(Piece::Circle(Circle::new(Vec2::ZERO, 10.0))); 2];
        let vs = with_arcs(&pts, &edges, &pieces, 0.3);
        assert_eq!(vs.iter().map(|v| (v.p, v.bulge)).collect::<Vec<_>>(), pts.map(|p| (p, 0.0)));
    }

    #[test]
    fn a_full_turn_over_two_curves_is_two_half_circles_and_over_one_curve_stays_one_vertex() {
        let c = Circle::new(Vec2::ZERO, 10.0);
        let p = Vec2::new(10.0, 0.0);
        for (short, sign) in [(0.0, 1.0), (0.0, -1.0), (0.4, 1.0), (0.4, -1.0)] {
            let sweep = sign * (std::f64::consts::TAU - short);
            let [a, b] = run_vertices(p, sweep, &c, true)[..] else { panic!("two vertices") };
            assert_eq!((a.p, a.bulge, b.bulge), (p, arc_to_bulge(sweep / 2.0), arc_to_bulge(sweep / 2.0)));
            assert!(b.p.near(Vec2::from_angle(sweep / 2.0) * 10.0, 1e-9), "{b:?}");
            assert_eq!(run_vertices(p, sweep, &c, false).len(), 1);
        }
        assert_eq!(run_vertices(p, 5.0, &c, true).len(), 1);
    }

    #[test]
    fn curves_whose_radius_or_centre_differs_stay_apart() {
        for second in [Circle::new(Vec2::ZERO, 10.001), Circle::new(Vec2::new(0.001, 0.0), 10.0), Circle::new(Vec2::new(0.0, 0.001), 10.0)] {
            assert_eq!(traced(second).len(), 16, "{second:?}");
        }
    }
}
