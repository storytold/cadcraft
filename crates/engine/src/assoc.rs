//! Associative dimensions: definition points attached to objects (`Dimension::assoc`) follow
//! them. [`update`] runs after every command that changed the drawing (from
//! `Session::execute` and when an interactive command finishes).

use std::sync::Arc;

use cadcraft_doc::{AssocSnap, DimAssoc, DimKind, Dimension, Drawing, Entity, EntityKind, Handle, Space};
use cadcraft_geom::{Vec2, Vec3};

/// Definition point names in the order they are tried.
const POINTS: [&str; 5] = ["defpt", "p13", "p14", "p15", "p16"];

/// A definition point of a dimension by name.
pub fn def_point(d: &Dimension, name: &str) -> Option<Vec3> {
    Some(match name {
        "defpt" => d.defpt,
        "p13" => d.p13,
        "p14" => d.p14,
        "p15" => d.p15,
        "p16" => d.p16,
        "text" => d.text_mid,
        _ => return None,
    })
}

fn def_point_mut<'a>(d: &'a mut Dimension, name: &str) -> Option<&'a mut Vec3> {
    Some(match name {
        "defpt" => &mut d.defpt,
        "p13" => &mut d.p13,
        "p14" => &mut d.p14,
        "p15" => &mut d.p15,
        "p16" => &mut d.p16,
        _ => return None,
    })
}

fn arc_geom(a: &cadcraft_doc::Arc) -> cadcraft_geom::Arc {
    cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end)
}

/// Where a snap sits on an object now.
pub fn snap_point(d: &Drawing, a: &DimAssoc) -> Option<Vec2> {
    snap_on(d, &d.entity(a.handle)?.kind, &a.snap)
}

/// Where `snap` sits on an object of kind `kind` (an intersection finds its other line in `d`).
fn snap_on(d: &Drawing, kind: &EntityKind, snap: &AssocSnap) -> Option<Vec2> {
    match (kind, snap) {
        (EntityKind::Line(l), AssocSnap::Start) => Some(l.a.xy()),
        (EntityKind::Line(l), AssocSnap::End) => Some(l.b.xy()),
        (EntityKind::Line(l), AssocSnap::Mid) => Some(l.a.xy().mid(l.b.xy())),
        (EntityKind::Line(l), AssocSnap::Intersection { other }) => match &d.entity(*other)?.kind {
            EntityKind::Line(m) => cadcraft_geom::line_line_infinite(l.a.xy(), l.b.xy(), m.a.xy(), m.b.xy()).map(|x| x.0),
            _ => None,
        },
        (EntityKind::Arc(ar), AssocSnap::Start) => Some(arc_geom(ar).start_point()),
        (EntityKind::Arc(ar), AssocSnap::End) => Some(arc_geom(ar).end_point()),
        (EntityKind::Arc(ar), AssocSnap::Mid) => Some(arc_geom(ar).mid_point()),
        (EntityKind::Arc(ar), AssocSnap::Center) => Some(ar.center.xy()),
        (EntityKind::Arc(ar), AssocSnap::OnCircle { angle }) => Some(ar.center.xy() + Vec2::from_angle(*angle) * ar.radius),
        (EntityKind::Ellipse(e), AssocSnap::Center) => Some(e.center.xy()),
        (EntityKind::Ellipse(e), AssocSnap::Start | AssocSnap::End | AssocSnap::Mid) => {
            let curve = cadcraft_geom::Ellipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end };
            let t = match snap {
                AssocSnap::Start => e.start,
                AssocSnap::End => e.end,
                _ => e.start + curve.sweep() * 0.5,
            };
            Some(curve.at_param(t))
        }
        (EntityKind::Circle(c), AssocSnap::Center) => Some(c.center.xy()),
        (EntityKind::Circle(c), AssocSnap::OnCircle { angle }) => Some(c.center.xy() + Vec2::from_angle(*angle) * c.radius),
        (EntityKind::LwPolyline(p), AssocSnap::Vertex { index }) => p.vertices.get(*index).map(|v| v.p),
        (EntityKind::LwPolyline(p), AssocSnap::Start) => p.vertices.first().map(|v| v.p),
        (EntityKind::LwPolyline(p), AssocSnap::End) => p.vertices.last().map(|v| v.p),
        (EntityKind::Point(p), AssocSnap::Start | AssocSnap::Center) => Some(p.p.xy()),
        _ => None,
    }
}

fn close(a: Vec2, b: Vec2) -> bool {
    a.dist(b) <= 1e-6 * (1.0 + a.x.abs().max(a.y.abs()))
}

/// Candidate snaps of an object (endpoints first, then centres, then midpoints).
fn candidates(kind: &EntityKind) -> Vec<(AssocSnap, Vec2)> {
    match kind {
        EntityKind::Line(l) => vec![(AssocSnap::Start, l.a.xy()), (AssocSnap::End, l.b.xy()), (AssocSnap::Mid, l.a.xy().mid(l.b.xy()))],
        EntityKind::Arc(a) => {
            let g = arc_geom(a);
            vec![
                (AssocSnap::Start, g.start_point()),
                (AssocSnap::End, g.end_point()),
                (AssocSnap::Center, a.center.xy()),
                (AssocSnap::Mid, g.mid_point()),
            ]
        }
        EntityKind::Circle(c) => vec![(AssocSnap::Center, c.center.xy())],
        EntityKind::LwPolyline(p) => p.vertices.iter().take(10_000).enumerate().map(|(i, v)| (AssocSnap::Vertex { index: i }, v.p)).collect(),
        EntityKind::Point(p) => vec![(AssocSnap::Start, p.p.xy())],
        _ => Vec::new(),
    }
}

/// Whether two snaps are the same kind of object point: an endpoint or vertex, a centre, or a
/// midpoint.
fn same_kind(a: &AssocSnap, b: &AssocSnap) -> bool {
    matches!(
        (a, b),
        (AssocSnap::Start | AssocSnap::End | AssocSnap::Vertex { .. }, AssocSnap::Start | AssocSnap::End | AssocSnap::Vertex { .. })
            | (AssocSnap::Center, AssocSnap::Center)
            | (AssocSnap::Mid, AssocSnap::Mid)
    )
}

/// BREAK or TRIM reshaped the object `pieces[0]` (which was `old`) and added the other pieces:
/// move the dimension attachments on it as AutoCAD 2024 does. An attachment whose point is still
/// a point of the same kind on the object stays there (a closed polyline opened by BREAK numbers
/// its vertices from the break); one whose point is on a new piece moves to that piece, so a
/// dimension across a line broken in its middle stays where it was; any other is left as it was,
/// so the dimension follows the object's new end when that end was cut off. Attachments at an
/// angle on a circle or arc and at an intersection stay on the object. [`update`] moves the
/// definition points after the command.
pub fn follow_pieces(d: &mut Drawing, old: &EntityKind, pieces: &[Handle]) {
    let Some(&h) = pieces.first() else { return };
    let mut changes: Vec<(Handle, Vec<DimAssoc>)> = Vec::new();
    for store in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)) {
        for e in store.iter() {
            let EntityKind::Dimension(dm) = &e.kind else { continue };
            if !dm.assoc.iter().any(|a| a.handle == h) {
                continue;
            }
            let assoc: Vec<DimAssoc> = dm.assoc.iter().map(|a| on_piece(d, old, pieces, a).unwrap_or_else(|| a.clone())).collect();
            if assoc != dm.assoc {
                changes.push((e.handle, assoc));
            }
        }
    }
    for (dh, assoc) in changes {
        let _ = d.modify_entity(dh, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.assoc = assoc;
            }
        });
    }
}

/// The piece attachment `a` moves to when its object became `pieces` (see [`follow_pieces`]).
fn on_piece(d: &Drawing, old: &EntityKind, pieces: &[Handle], a: &DimAssoc) -> Option<DimAssoc> {
    if pieces.first() != Some(&a.handle) || matches!(a.snap, AssocSnap::OnCircle { .. } | AssocSnap::Intersection { .. }) {
        return None;
    }
    let p = snap_on(d, old, &a.snap)?;
    pieces.iter().find_map(|&ph| {
        let (snap, _) = candidates(&d.entity(ph)?.kind).into_iter().find(|(s, q)| same_kind(&a.snap, s) && close(p, *q))?;
        Some(DimAssoc { point: a.point.clone(), handle: ph, snap })
    })
}

/// Correct the attachments of the dimensions among `ents`, the placed copies of a block's objects,
/// to other objects of `ents`: rotated, a point of a circle is at another angle, and a mirrored arc
/// starts at its other end. A point that isn't on its object is no longer attached.
pub(crate) fn resnap(d: &Drawing, ents: &mut [Entity]) {
    let dims: Vec<usize> =
        ents.iter().enumerate().filter(|(_, e)| matches!(&e.kind, EntityKind::Dimension(dm) if !dm.assoc.is_empty())).map(|(i, _)| i).collect();
    if dims.is_empty() {
        return;
    }
    let at: std::collections::HashMap<Handle, usize> = ents.iter().enumerate().map(|(i, e)| (e.handle, i)).collect();
    for i in dims {
        let Some(EntityKind::Dimension(dm)) = ents.get(i).map(|e| &e.kind) else { continue };
        let snapped = |a: &DimAssoc| {
            let p = def_point(dm, &a.point)?.xy();
            let kind = &ents.get(*at.get(&a.handle)?)?.kind;
            let snap = match &a.snap {
                // Two lines still cross where they did; `d` doesn't have the other one yet.
                AssocSnap::Intersection { .. } => return Some(a.clone()),
                AssocSnap::OnCircle { .. } => AssocSnap::OnCircle { angle: snap_on(d, kind, &AssocSnap::Center)?.angle_to(p) },
                // The nearer end: far from the origin `close` takes both ends of a small arc.
                AssocSnap::Start | AssocSnap::End if matches!(kind, EntityKind::Arc(_) | EntityKind::Ellipse(_)) => {
                    let dist = |s: &AssocSnap| snap_on(d, kind, s).map_or(f64::MAX, |q| p.dist(q));
                    if dist(&AssocSnap::End) < dist(&AssocSnap::Start) { AssocSnap::End } else { AssocSnap::Start }
                }
                snap => snap.clone(),
            };
            snap_on(d, kind, &snap).filter(|q| close(p, *q))?;
            Some(DimAssoc { snap, ..a.clone() })
        };
        let assoc = dm.assoc.iter().filter_map(snapped).collect();
        if let Some(EntityKind::Dimension(dm)) = ents.get_mut(i).map(|e| &mut e.kind) {
            dm.assoc = assoc;
        }
    }
}

/// An object point exactly at `p` (an endpoint, vertex, centre or midpoint) to attach to.
pub fn find_snap(d: &Drawing, space: &Space, p: Vec2) -> Option<(Handle, AssocSnap)> {
    if !p.is_finite() {
        return None;
    }
    let store = d.space(space)?;
    let mut best: Option<(usize, Handle, AssocSnap)> = None;
    for e in store.iter() {
        for (i, (snap, q)) in candidates(&e.kind).into_iter().enumerate() {
            let rank = snap_rank(&snap, i);
            if close(p, q) && best.as_ref().is_none_or(|b| rank < b.0) {
                best = Some((rank, e.handle, snap));
            }
        }
    }
    best.map(|(_, h, s)| (h, s))
}

/// Preference of the `i`-th candidate snap of an object (lower wins): endpoints and vertices,
/// then centres, then midpoints.
fn snap_rank(snap: &AssocSnap, i: usize) -> usize {
    match snap {
        AssocSnap::Mid => 100 + i,
        AssocSnap::Center => 50 + i,
        _ => i.min(1),
    }
}

/// Associations for named definition points found at their positions.
pub fn auto_assoc(d: &Drawing, space: &Space, pts: &[(&str, Vec2)]) -> Vec<DimAssoc> {
    pts.iter().filter_map(|(name, p)| find_snap(d, space, *p).map(|(handle, snap)| DimAssoc { point: (*name).into(), handle, snap })).collect()
}

/// The snap candidates of one space, sorted by x, for many [`find_snap`] lookups in a row: a
/// lookup is a binary search instead of a scan of the whole space. Dimensions add no candidates,
/// so the index stays valid while a command adds dimensions (DIMCONTINUE/DIMBASELINE chains).
pub struct SnapIndex {
    /// (point, rank, position in space order, object, snap).
    pts: Vec<(Vec2, usize, usize, Handle, AssocSnap)>,
}

impl SnapIndex {
    pub fn new(d: &Drawing, space: &Space) -> Self {
        let mut pts = Vec::new();
        for e in d.space(space).into_iter().flat_map(|st| st.iter()) {
            for (i, (snap, q)) in candidates(&e.kind).into_iter().enumerate() {
                if q.is_finite() {
                    pts.push((q, snap_rank(&snap, i), pts.len(), e.handle, snap));
                }
            }
        }
        pts.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        SnapIndex { pts }
    }

    /// The same snap as [`find_snap`] (lowest rank, then the first in space order).
    pub fn find(&self, p: Vec2) -> Option<(Handle, AssocSnap)> {
        if !p.is_finite() {
            return None;
        }
        let tol = 1e-6 * (1.0 + p.x.abs().max(p.y.abs()));
        let lo = self.pts.partition_point(|c| c.0.x < p.x - tol);
        let hi = self.pts.partition_point(|c| c.0.x <= p.x + tol);
        let hit = self.pts.get(lo..hi)?.iter().filter(|c| close(p, c.0)).min_by_key(|c| (c.1, c.2))?;
        Some((hit.3, hit.4.clone()))
    }

    /// [`auto_assoc`] through the index.
    pub fn auto_assoc(&self, pts: &[(&str, Vec2)]) -> Vec<DimAssoc> {
        pts.iter().filter_map(|(name, p)| self.find(*p).map(|(handle, snap)| DimAssoc { point: (*name).into(), handle, snap })).collect()
    }
}

/// A circle or arc (centre, radius) by handle.
fn circle_of(d: &Drawing, h: Handle) -> Option<(Vec2, f64)> {
    match &d.entity(h)?.kind {
        EntityKind::Circle(c) => Some((c.center.xy(), c.radius)),
        EntityKind::Arc(a) => Some((a.center.xy(), a.radius)),
        _ => None,
    }
}

/// A circle or arc whose centre is at `c` (and radius `r`, when given).
fn circle_at(d: &Drawing, space: &Space, c: Vec2, r: Option<f64>) -> Option<Handle> {
    d.space(space)?.iter().find_map(|e| {
        let (cc, rr) = match &e.kind {
            EntityKind::Circle(x) => (x.center.xy(), x.radius),
            EntityKind::Arc(x) => (x.center.xy(), x.radius),
            _ => return None,
        };
        (close(cc, c) && r.is_none_or(|r| (r - rr).abs() <= 1e-6 * (1.0 + r.abs()))).then_some(e.handle)
    })
}

/// Work out the associations of a dimension from the geometry under its definition points
/// (DIMREASSOCIATE).
pub fn reassociate(d: &Drawing, space: &Space, dm: &Dimension) -> Vec<DimAssoc> {
    match dm.kind {
        DimKind::Linear { .. } | DimKind::Aligned => auto_assoc(d, space, &[("p13", dm.p13.xy()), ("p14", dm.p14.xy())]),
        DimKind::Radius => {
            let (c, p) = (dm.defpt.xy(), dm.p15.xy());
            match circle_at(d, space, c, Some(c.dist(p))) {
                Some(h) => vec![
                    DimAssoc { point: "defpt".into(), handle: h, snap: AssocSnap::Center },
                    DimAssoc { point: "p15".into(), handle: h, snap: AssocSnap::OnCircle { angle: c.angle_to(p) } },
                ],
                None => Vec::new(),
            }
        }
        DimKind::Diameter => {
            let (a, b) = (dm.defpt.xy(), dm.p15.xy());
            let c = a.mid(b);
            match circle_at(d, space, c, Some(a.dist(b) / 2.0)) {
                Some(h) => vec![
                    DimAssoc { point: "defpt".into(), handle: h, snap: AssocSnap::OnCircle { angle: c.angle_to(a) } },
                    DimAssoc { point: "p15".into(), handle: h, snap: AssocSnap::OnCircle { angle: c.angle_to(b) } },
                ],
                None => Vec::new(),
            }
        }
        DimKind::Angular3P | DimKind::ArcLength => auto_assoc(d, space, &[("p13", dm.p13.xy()), ("p14", dm.p14.xy()), ("p15", dm.p15.xy())]),
        DimKind::Angular => auto_assoc(d, space, &[("p13", dm.p13.xy()), ("p14", dm.p14.xy()), ("defpt", dm.defpt.xy()), ("p15", dm.p15.xy())]),
        DimKind::Ordinate { .. } => auto_assoc(d, space, &[("p13", dm.p13.xy())]),
    }
}

/// Associations for a radius/diameter dimension made by picking a circle or arc.
pub fn radial_assoc(d: &Drawing, h: Handle, diameter: bool, defpt: Vec2, p15: Vec2) -> Vec<DimAssoc> {
    let Some((c, _)) = circle_of(d, h) else { return Vec::new() };
    let on = |name: &str, p: Vec2| DimAssoc { point: name.into(), handle: h, snap: AssocSnap::OnCircle { angle: c.angle_to(p) } };
    if diameter {
        vec![on("defpt", defpt), on("p15", p15)]
    } else {
        vec![DimAssoc { point: "defpt".into(), handle: h, snap: AssocSnap::Center }, on("p15", p15)]
    }
}

fn src_changed(before: &Drawing, after: &Drawing, h: Handle) -> bool {
    match (before.entity(h), after.entity(h)) {
        (Some(x), Some(y)) => !Arc::ptr_eq(x, y) && x.kind != y.kind,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Recompute an associative dimension's definition points from its objects. Attachments that
/// no longer hold (the object was erased, or the point had been moved off the object before
/// this change) are dropped.
/// `prev` is the dimension as it was before the change (when it existed), `paper` whether it is in
/// paper space.
pub fn recompute(dm: &Dimension, prev: Option<&Dimension>, before: &Drawing, after: &Drawing, paper: bool) -> Dimension {
    recompute_carrying(dm, prev, before, after, paper).0
}

/// [`recompute`], and how far the shared text anchor slid along the dimension line when the
/// objects were scaled (zero otherwise). An offset kept for one annotation scale
/// (`Common::anno_moves`) is measured from that anchor, so it takes the slide off again to keep
/// the number where it was placed along the line, as a number placed at every scale stays.
fn recompute_carrying(dm: &Dimension, prev: Option<&Dimension>, before: &Drawing, after: &Drawing, paper: bool) -> (Dimension, Vec2) {
    let mut carry_axis = None;
    let mut nd = dm.clone();
    let mut deltas: Vec<Vec2> = Vec::new();
    let mut moved: Vec<String> = Vec::new();
    let was = prev.unwrap_or(dm);
    nd.assoc.retain(|a| {
        let Some(old) = def_point(was, &a.point) else { return false };
        // Only follow if the point sat on the object before the change, as attached then (BREAK
        // and TRIM may have moved the attachment to a piece of the object since).
        let held = was.assoc.iter().find(|o| o.point == a.point).unwrap_or(a);
        if let Some(prev) = snap_point(before, held)
            && !close(prev, old.xy())
        {
            return false;
        }
        snap_point(after, a).is_some()
    });
    for a in &nd.assoc {
        if let (Some(p), Some(old)) = (snap_point(after, a), def_point(dm, &a.point)) {
            deltas.push(p - old.xy());
            moved.push(a.point.clone());
        }
    }
    for a in nd.assoc.clone() {
        if let (Some(p), Some(slot)) = (snap_point(after, &a), def_point_mut(&mut nd, &a.point)) {
            slot.x = p.x;
            slot.y = p.y;
        }
    }
    // A rigid move of every attached point carries the rest of the dimension along. The measured
    // origins of a linear dimension are the exception: a free one stays where it was placed.
    let linear = matches!(nd.kind, DimKind::Linear { .. } | DimKind::Aligned);
    if let Some(first) = deltas.first().copied()
        && deltas.iter().all(|d| d.dist(first) <= 1e-9 * (1.0 + first.len()))
        && first.len() > 0.0
    {
        // An ordinate's `defpt` is its fixed datum (the drawing origin); it must not follow the feature.
        let ordinate = matches!(nd.kind, DimKind::Ordinate { .. });
        for name in POINTS {
            if !(moved.iter().any(|m| m == name) || ordinate && name == "defpt")
                && !(linear && (name == "p13" || name == "p14"))
                && let Some(slot) = def_point_mut(&mut nd, name)
            {
                slot.x += first.x;
                slot.y += first.y;
            }
        }
        nd.text_mid.x += first.x;
        nd.text_mid.y += first.y;
    } else if linear && moved.len() == 2 && moved.iter().any(|p| p == "p13") && moved.iter().any(|p| p == "p14") {
        // Scaling can spread the origins along the dimension while shifting both equally
        // across it. Carry only that shared normal displacement, keeping the signed gap.
        // Compare against dm (already transformed if selected), not the pre-command points.
        let old_span = dm.p14.xy() - dm.p13.xy();
        let new_span = nd.p14.xy() - nd.p13.xy();
        let axis = match dm.kind {
            DimKind::Linear { rotation } => Vec2::from_angle(rotation),
            _ => old_span.normalized(),
        };
        let normal = axis.perp();
        let a = (nd.p13.xy() - dm.p13.xy()).dot(normal);
        let b = (nd.p14.xy() - dm.p14.xy()).dot(normal);
        // Subtracting nearby survey coordinates can lose precision at either end.
        // Allow a few rounding steps at the largest coordinate before or after the edit.
        let magnitude = [dm.p13, dm.p14, nd.p13, nd.p14].iter().map(|p| p.x.abs().max(p.y.abs())).fold(0.0, f64::max);
        let roundoff = 8.0 * f64::EPSILON * magnitude;
        if a * b > 0.0
            && (a - b).abs() <= (1e-9 * (1.0 + a.abs())).max(roundoff)
            // Either pick order is valid, but it must not reverse along the dimension axis.
            && old_span.dot(axis) * new_span.dot(axis) > 0.0
        {
            let shift = normal * a;
            nd.defpt.x += shift.x;
            nd.defpt.y += shift.y;
            // Per-scale text offsets also use this anchor, even without user_text_pos.
            nd.text_mid.x += shift.x;
            nd.text_mid.y += shift.y;
            carry_axis = Some(axis);
        }
    }
    if nd != *dm {
        nd.block = None;
        remeasure(&mut nd, after, paper);
    }
    let carry = carry_axis.map_or(Vec2::ZERO, |axis| axis * (nd.text_mid.xy() - dm.text_mid.xy()).dot(axis));
    (nd, carry)
}

/// Keep the cached DXF measurement and automatic label in sync with edited definition points, as
/// the writer works them out for a dimension in paper space (`paper`) or model space. Returns what
/// the geometry measures, before DIMLFAC.
pub(crate) fn remeasure(dm: &mut Dimension, d: &Drawing, paper: bool) -> f64 {
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default();
    let font = cadcraft_render::DimText { width_factor: 1.0, ..Default::default() };
    let g = cadcraft_render::dimension_geometry_in(dm, &style, d.header.f64("DIMSCALE", 1.0), &font, paper);
    dm.measurement = dm.with_factor(g.measurement, &style, paper);
    if !dm.user_text_pos {
        dm.text_mid = g.text_pos.to3(dm.text_mid.z);
    }
    g.measurement
}

/// The dimension with its cached measurement and automatic label brought up to date, when a
/// command edited its own definition points (STRETCH, SCALE, a grip) or its DIMLFAC (`refactored`,
/// [`factor_changed`]) and left the cached value behind; `None` when there is nothing to correct.
/// A value that already differs from `prev` was set by the command (or brought back by UNDO), and
/// one kept through a move is still right, so both stay. The second value is how far the shared
/// text anchor moved, which the offsets kept for one annotation scale take off again, as in
/// [`recompute_carrying`].
fn refresh_stale(prev: &Dimension, dm: &Dimension, d: &Drawing, paper: bool, refactored: bool) -> Option<(Dimension, Vec2)> {
    if dm.block.is_some() || dm.measurement != prev.measurement {
        return None;
    }
    // The largest coordinate before or after the edit, which sets the size of a rounding step.
    let magnitude = POINTS.iter().flat_map(|name| [def_point(prev, name), def_point(dm, name)]).flatten();
    let magnitude = magnitude.map(|p| p.x.abs().max(p.y.abs())).fold(0.0, f64::max);
    // Points that all moved alike, within rounding, or not at all, measure the same.
    let shift = dm.defpt - prev.defpt;
    // An angle in radians turns by the offset over the length of a leg, so for it any offset
    // that is not exact is measured, and the radian bound below decides.
    let angular = matches!(dm.kind, DimKind::Angular | DimKind::Angular3P);
    let roundoff = if angular { 0.0 } else { 4.0 * f64::EPSILON * magnitude };
    let shifted = |name: &str| def_point(dm, name).zip(def_point(prev, name)).is_some_and(|(now, was)| (now - was - shift).xy().len() <= roundoff);
    if !refactored && dm.kind == prev.kind && POINTS.iter().all(|name| shifted(name)) {
        return None;
    }
    let (mut was, mut now) = (prev.clone(), dm.clone());
    // Compared before DIMLFAC, which would scale the tolerance too.
    let old = remeasure(&mut was, d, paper);
    let new = remeasure(&mut now, d, paper);
    // A move or rotation far from the origin only changes a length by a few rounding steps of the
    // coordinates; a larger difference is an edit, however long the dimension is. An angle is in
    // radians, so its bound doesn't grow with the coordinates.
    let bound = if angular { 1e-9 } else { (8.0 * f64::EPSILON * magnitude.max(old.abs())).max(1e-9) };
    let changed = refactored || (new - old).abs() > bound;
    let carry = now.text_mid.xy() - dm.text_mid.xy();
    changed.then_some((now, carry))
}

/// Whether the DIMLFAC applied to a dimension differs between `prev` in `before` and `dm` in
/// `after`, each with whether it is in paper space there (CHSPACE moves it, and a negative factor
/// applies in paper space only). `restyled` is whether that of any dimension style does: without
/// it, only a dimension given another space, style or overrides has to be looked at.
fn factor_changed((prev, before, from): (&Dimension, &Drawing, bool), (dm, after, to): (&Dimension, &Drawing, bool), restyled: bool) -> bool {
    let applied = |x: &Dimension, d: &Drawing, paper: bool| x.with_factor(1.0, &d.dim_style(&x.style).cloned().unwrap_or_default(), paper);
    (restyled || from != to || dm.style != prev.style || dm.overrides != prev.overrides) && applied(prev, before, from) != applied(dm, after, to)
}

/// Store `nd` in `e` after its text anchor moved by `carry` ([`refresh_stale`]).
fn put_refreshed(e: &mut Entity, nd: Dimension, carry: Vec2) {
    e.kind = EntityKind::Dimension(nd);
    if carry != Vec2::ZERO {
        for m in &mut e.common.anno_moves {
            m.by -= carry;
        }
    }
}

/// [`refresh_stale`] for `e`, a reshaped copy that still has the handle of its original in `d`:
/// [`update`] knows no earlier state of a new object.
pub(crate) fn refresh_copy(e: &mut Entity, d: &Drawing) {
    let Some(EntityKind::Dimension(original)) = d.entity(e.handle).map(|x| &x.kind) else { return };
    let EntityKind::Dimension(dm) = &e.kind else { return };
    let paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
    if let Some((nd, carry)) = refresh_stale(original, dm, d, paper, false) {
        put_refreshed(e, nd, carry);
    }
}

/// After a change: update every associative dimension whose objects changed, and the cached
/// measurement of every dimension the command reshaped directly or gave another DIMLFAC.
/// Returns the number of dimensions updated.
pub fn update(after: &mut Arc<Drawing>, before: &Drawing) -> usize {
    let mut changes: Vec<(Handle, Dimension, Vec2)> = Vec::new();
    {
        let d: &Drawing = after;
        let factors = before.dim_styles.iter().map(|st| (&st.name, st.linear_factor));
        let restyled = factors.ne(d.dim_styles.iter().map(|st| (&st.name, st.linear_factor)));
        let stores = std::iter::once((&d.model, false)).chain(d.layouts.iter().map(|l| (&l.entities, true)));
        // The earlier dimensions by handle, built on the first dimension met: a handle search per
        // dimension would walk the chunks of the whole drawing. The model comes first, as in
        // `Drawing::entity`.
        let earlier = std::cell::OnceCell::new();
        for (store, paper) in stores {
            for e in store.iter() {
                let EntityKind::Dimension(dm) = &e.kind else { continue };
                let earlier: &std::collections::HashMap<Handle, (&Arc<Entity>, bool)> = earlier.get_or_init(|| {
                    let mut map = std::collections::HashMap::new();
                    let stores = std::iter::once((&before.model, false)).chain(before.layouts.iter().map(|l| (&l.entities, true)));
                    for (store, was_paper) in stores {
                        for x in store.iter().filter(|x| matches!(x.kind, EntityKind::Dimension(_))) {
                            map.entry(x.handle).or_insert((x, was_paper));
                        }
                    }
                    map
                });
                let found = earlier.get(&e.handle);
                let prev = found.and_then(|(x, _)| match &x.kind {
                    EntityKind::Dimension(p) => Some(p),
                    _ => None,
                });
                // The same entity in the same space, with no style factor changed, cannot have
                // another measurement or DIMLFAC.
                let same = !restyled && found.is_some_and(|(x, was_paper)| Arc::ptr_eq(x, e) && *was_paper == paper);
                // Its objects changed, or the command moved an attachment (BREAK and TRIM move them
                // to new pieces, which a later pick of the same TRIM may reshape again).
                let touched = dm.assoc.iter().any(|a| {
                    src_changed(before, d, a.handle)
                        || matches!(a.snap, AssocSnap::Intersection { other } if src_changed(before, d, other))
                        || prev.is_some_and(|p| !p.assoc.contains(a))
                });
                let followed = touched.then(|| recompute_carrying(dm, prev, before, d, paper)).filter(|(nd, _)| nd != dm);
                // A command that moved the dimension's points along with its objects leaves
                // nothing to follow, but the cached measurement still has to be refreshed.
                if let Some((nd, carry)) = followed.or_else(|| {
                    let (prev, was_paper) = (prev?, found?.1);
                    if same {
                        return None;
                    }
                    refresh_stale(prev, dm, d, paper, factor_changed((prev, before, was_paper), (dm, d, paper), restyled))
                }) {
                    changes.push((e.handle, nd, carry));
                }
            }
        }
    }
    if changes.is_empty() {
        return 0;
    }
    let d = Arc::make_mut(after);
    let n = changes.len();
    for (h, nd, carry) in changes {
        let _ = d.modify_entity(h, |e| put_refreshed(e, nd, carry));
    }
    n
}

/// The post-command pass: called by `Session::execute` and when an interactive command
/// finishes. `uid` (when known) is the document the command started in.
pub fn after_command(s: &mut crate::Session, before: Option<&Arc<Drawing>>, uid: Option<u64>) {
    let scale = s.hatch_scale_xy.take();
    after_command_with_scale(s, before, uid, scale.as_ref());
}

pub(crate) struct HatchScaleXY {
    pub before: Arc<Drawing>,
    pub uid: u64,
    pub matrix: cadcraft_geom::Mat3,
    pub sources: std::collections::HashMap<Handle, EntityKind>,
}

pub(crate) fn after_command_with_scale(s: &mut crate::Session, before: Option<&Arc<Drawing>>, uid: Option<u64>, scale: Option<&HatchScaleXY>) {
    let Some(before) = before else { return };
    let mut notes = Vec::new();
    if let Ok(st) = s.state_mut()
        && uid.is_none_or(|u| u == st.uid)
        && !Arc::ptr_eq(before, &st.doc)
    {
        update(&mut st.doc, before);
        let frozen = st.viewport_frozen().to_vec();
        notes = if let Some(scale) = scale.filter(|scale| scale.uid == st.uid) {
            crate::cmd::hatch::refill_scaled(&mut st.doc, before, scale, &frozen)
        } else {
            crate::cmd::hatch::refill_associative(&mut st.doc, before, &frozen)
        };
    }
    notes.into_iter().for_each(|n| s.echo(n));
}
