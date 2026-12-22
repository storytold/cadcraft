//! Associative dimensions: definition points attached to objects (`Dimension::assoc`) follow
//! them. [`update`] runs after every command that changed the drawing (from
//! `Session::execute` and when an interactive command finishes).

use std::sync::Arc;

use cadcraft_doc::{AssocSnap, DimAssoc, DimKind, Dimension, Drawing, EntityKind, Handle, Space};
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
/// `prev` is the dimension as it was before the change (when it existed).
pub fn recompute(dm: &Dimension, prev: Option<&Dimension>, before: &Drawing, after: &Drawing) -> Dimension {
    recompute_carrying(dm, prev, before, after).0
}

/// [`recompute`], and how far the shared text anchor slid along the dimension line when the
/// objects were scaled (zero otherwise). An offset kept for one annotation scale
/// (`Common::anno_moves`) is measured from that anchor, so it takes the slide off again to keep
/// the number where it was placed along the line, as a number placed at every scale stays.
fn recompute_carrying(dm: &Dimension, prev: Option<&Dimension>, before: &Drawing, after: &Drawing) -> (Dimension, Vec2) {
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
        remeasure(&mut nd, after);
    }
    let carry = carry_axis.map_or(Vec2::ZERO, |axis| axis * (nd.text_mid.xy() - dm.text_mid.xy()).dot(axis));
    (nd, carry)
}

/// Use the handles actually transformed (locked objects may have been skipped).
/// A picked insert carries its entire path; the definition itself need not move.
pub(crate) fn transform_kept(
    d: &mut Drawing,
    moved: &std::collections::HashMap<Handle, Handle>,
    m: &cadcraft_geom::Mat3,
    scale_z: Option<(f64, f64)>,
) {
    if d.foreign.dimassocs.is_empty() {
        return;
    }
    for (&old, &new) in moved {
        let Some(Some(a)) = d.foreign.dimassocs.get(&old) else { continue };
        let Some(EntityKind::Dimension(dm)) = d.entity(new).map(|e| &e.kind) else { continue };
        if !matches!(dm.kind, DimKind::Linear { .. } | DimKind::Aligned) {
            continue;
        }
        // A rotated quadrant need not be a quadrant. Reflection can also
        // reverse an arc's endpoints. Only carry paths we can transform intact.
        let turns = m.is_mirroring() || m.rotation() != 0.;
        let complete = m.similarity_scale().is_some()
            && a.paths.iter().all(|path| {
                let Some(root) = path.handles.first() else { return false };
                moved.contains_key(root)
                    && match d.entity(*root).map(|e| &e.kind) {
                        Some(EntityKind::Line(_) | EntityKind::Point(_) | EntityKind::Insert(_) | EntityKind::LwPolyline(_)) => true,
                        Some(EntityKind::Viewport(_)) | None => false,
                        _ => !turns,
                    }
            });
        if !complete && old == new {
            // The normal validation still accepts e.g. a dimension line moved
            // without changing either origin.
            continue;
        }
        let mut a = a.clone();
        a.kind = dm.kind;
        if old != new {
            // A partial copy starts with just the editable links whose sources
            // came along. Never attach the copy to an original, even at zero offset.
            a.links.retain(|link| {
                moved.contains_key(&link.handle) && !matches!(link.snap, AssocSnap::Intersection { other } if !moved.contains_key(&other))
            });
        }
        a.transform(m, scale_z, moved);
        if old != new {
            let _ = d.modify_entity(new, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.assoc.clone_from(&a.links);
                }
            });
        }
        if complete {
            Arc::make_mut(&mut d.foreign).dimassocs.insert(new, Some(a));
        }
    }
}

/// Keep the cached DXF measurement and automatic label in sync with edited definition points.
pub(crate) fn remeasure(dm: &mut Dimension, d: &Drawing) {
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default();
    let g = cadcraft_render::dimension_geometry(dm, &style, d.header.f64("DIMSCALE", 1.0));
    dm.measurement = g.measurement;
    if !dm.user_text_pos {
        dm.text_mid = g.text_pos.to3(dm.text_mid.z);
    }
}

/// After a change: update every associative dimension whose objects changed.
/// Returns the number of dimensions updated.
pub fn update(after: &mut Arc<Drawing>, before: &Drawing) -> usize {
    let mut changes: Vec<(Handle, Dimension, Vec2)> = Vec::new();
    {
        let d: &Drawing = after;
        let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
        for store in stores {
            for e in store.iter() {
                let EntityKind::Dimension(dm) = &e.kind else { continue };
                if dm.assoc.is_empty() {
                    continue;
                }
                let prev = match before.entity(e.handle).map(|x| &x.kind) {
                    Some(EntityKind::Dimension(p)) => Some(p),
                    _ => None,
                };
                // Its objects changed, or the command moved an attachment (BREAK and TRIM move them
                // to new pieces, which a later pick of the same TRIM may reshape again).
                let touched = dm.assoc.iter().any(|a| {
                    src_changed(before, d, a.handle)
                        || matches!(a.snap, AssocSnap::Intersection { other } if src_changed(before, d, other))
                        || prev.is_some_and(|p| !p.assoc.contains(a))
                });
                // Undo can bring back an editable end even after the original
                // record was lost. Validate that snap against the restored
                // geometry, not the detached origin from the previous state.
                let tracked = d.foreign.dimassocs.contains_key(&e.handle);
                let restored = tracked && prev.is_some_and(|p| p.assoc.len() < dm.assoc.len());
                let (nd, carry) = if touched && !restored {
                    recompute_carrying(dm, prev, before, d)
                } else if tracked && prev != Some(dm) {
                    // A grip can move just the editable origin, without touching its source.
                    // Check copies too: they must not stay attached to the originals.
                    let mut nd = dm.clone();
                    nd.assoc.retain(|a| def_point(dm, &a.point).zip(snap_point(d, a)).is_some_and(|(p, snap)| close(p.xy(), snap)));
                    (nd, Vec2::ZERO)
                } else {
                    continue;
                };
                if nd != *dm {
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
        let _ = d.modify_entity(h, |e| {
            e.kind = EntityKind::Dimension(nd);
            if carry != Vec2::ZERO {
                for m in &mut e.common.anno_moves {
                    m.by -= carry;
                }
            }
        });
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
        // Forget the invalid body now, so moving back cannot resurrect it.
        // The editable subset was checked above. None keeps the save warning undoable.
        for h in st.doc.lost_dimassocs() {
            if st.doc.foreign.has_dimassoc(h) {
                let d = Arc::make_mut(&mut st.doc);
                let records = &mut Arc::make_mut(&mut d.foreign).dimassocs;
                if before.foreign.dimassocs.contains_key(&h) {
                    records.insert(h, None);
                } else {
                    // Even a complete copy may fail validation (e.g. an end
                    // already off its snap). It had no previous link to lose.
                    records.remove(&h);
                }
            }
        }
        notes = if let Some(scale) = scale.filter(|scale| scale.uid == st.uid) {
            crate::cmd::hatch::refill_scaled(&mut st.doc, before, scale)
        } else {
            crate::cmd::hatch::refill_associative(&mut st.doc, before)
        };
    }
    notes.into_iter().for_each(|n| s.echo(n));
}
