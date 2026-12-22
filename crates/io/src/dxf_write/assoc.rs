use super::ctx::OsnapRef;
use super::{AssocSnap, DimAssoc, DimKind, Dimension, Drawing, EntityKind, LwPolyline};

/// Compare against the references the writer would actually emit (not simply the number
/// of links the reader inferred). A flag identifies a slot even if it is the only one.
pub(crate) fn reproduces(d: &Drawing, dm: &Dimension, body: &[super::Tag]) -> bool {
    let (flags, refs) = std_assoc_refs(d, dm, 0);
    let mut groups = body.split(|t| t.code == 1);
    let value = |tags: &[super::Tag], c| tags.iter().find(|t| t.code == c).map_or(0, super::Tag::i64);
    let header = groups.next().unwrap_or_default();
    if flags == 0 || value(header, 90) != flags || value(header, 70) != 0 || value(header, 71) != 0 {
        return false;
    }
    for r in refs {
        let Some(point) = groups.next() else { return false };
        let path = |code| point.iter().filter(move |t| t.code == code).map(|t| super::Handle::parse_hex(&t.str()));
        let subentity = value(point, 73);
        // An edge with marker zero on a single curve names the whole object.
        let same_edge = if r.segment > 0 { subentity == 2 } else { matches!(subentity, 0 | 2) };
        // The ordinary writer emits the actual origin. Keep the imported
        // record when that would fill in a blank pick.
        let at = crate::dxf_raw::dimassoc::pick_position(point);
        if value(point, 72) != r.osnap
            || at.is_some_and(|p| cadcraft_doc::foreign::DimPath::blank_pick(r.osnap, p, Some(r.point.xy())))
            || (r.osnap == 10 && point.iter().find(|t| t.code == 40).is_none_or(|t| t.f64() != r.param))
            || !path(331).eq([Some(r.main)])
            || !path(332).eq(r.other.map(Some))
            || !same_edge
            || value(point, 91) != r.segment
            || [74, 92, 75].iter().any(|c| value(point, *c) != 0)
            || point.iter().any(|t| matches!(t.code, 301 | 302) && !t.str().trim().is_empty())
        {
            return false;
        }
    }
    groups.next().is_none()
}

/// Whether a DIMASSOC point reference to `k` names a point of it without naming a segment:
/// true for objects made of one curve. Polylines are referenced by segment ([`polyline_vertex_ref`]);
/// 3D polylines and multilines can't be yet, and references to them are left out, as AutoCAD
/// otherwise resolved them to the first segment and changed the dimension's value (#1049).
fn whole_object_ref(k: &EntityKind) -> bool {
    !matches!(k, EntityKind::LwPolyline(_) | EntityKind::Polyline3d(_) | EntityKind::MLine(_))
}

/// A polyline vertex as AutoCAD references it (#1049): an end of one of its two segments,
/// which are numbered from 1 (segment k runs from vertex k−1 to vertex k; a closed polyline's
/// closing segment is the last). Returns (osnap, parameter, segment): the end of the incoming
/// segment (osnap 1, parameter 1.0), else the start of the outgoing one (osnap 13, 0.0). Only
/// straight segments are used, whose parameters are 0 and 1; a vertex between two arcs gets no
/// reference.
pub(crate) fn polyline_vertex_ref(p: &LwPolyline, index: usize) -> Option<(i64, f64, i64)> {
    let n = p.vertices.len();
    if index >= n || n < 2 {
        return None;
    }
    let segments = if p.closed { n } else { n - 1 };
    // Segment k (1-based) starts at vertex k−1; its bulge is that vertex's.
    let straight = |k: usize| k >= 1 && k <= segments && p.vertices.get(k - 1).is_some_and(|v| v.bulge == 0.0);
    let incoming = if index == 0 { if p.closed { Some(n) } else { None } } else { Some(index) };
    let outgoing = (index < segments).then_some(index + 1);
    // Vertex 0 as the start of segment 1, the others as the end of the segment before, as
    // AutoCAD writes them when it can.
    let preferred = if index == 0 {
        [outgoing.map(|k| (13, 0.0, k)), incoming.map(|k| (1, 1.0, k))]
    } else {
        [incoming.map(|k| (1, 1.0, k)), outgoing.map(|k| (13, 0.0, k))]
    };
    preferred.into_iter().flatten().find(|(_, _, k)| straight(*k)).map(|(o, t, k)| (o, t, i64::try_from(k).unwrap_or(0)))
}

/// Standard DIMASSOC point references of an associative dimension: the extension-line
/// origins of linear/aligned dimensions, both ends of both lines of an angular dimension, the
/// feature point of ordinate dimensions and the circle of a radial/diametric dimension, linked
/// to objects that exist ([`whole_object_ref`]). CADCraft's exact links travel in xdata as well.
pub(super) fn std_assoc_refs(d: &Drawing, dm: &Dimension, kept_flags: i64) -> (i64, Vec<OsnapRef>) {
    // Only fill a vacant end of a two-origin dimension. A radial reference
    // already constrains both points and must never acquire a second circle.
    if kept_flags != 0 && !matches!(dm.kind, DimKind::Linear { .. } | DimKind::Aligned | DimKind::ArcLength) {
        return (0, Vec::new());
    }
    if matches!(dm.kind, DimKind::Radius | DimKind::Diameter) {
        return radial_ref(d, &dm.assoc);
    }
    let slots: &[&str] = match dm.kind {
        DimKind::Linear { .. } | DimKind::Aligned => &["p13", "p14"],
        DimKind::Angular => &["p13", "p14", "p15", "p16"],
        DimKind::Angular3P => &["p13", "p14", "p15"],
        // Saved as an aligned dimension (`dim_xdata` marks it): its extension origins are the arc ends.
        DimKind::ArcLength => &["p13", "p14"],
        DimKind::Ordinate { .. } => &["p13"],
        DimKind::Radius | DimKind::Diameter => &[],
    };
    let mut flags = 0;
    let mut refs = Vec::new();
    for (slot, name) in slots.iter().enumerate() {
        if kept_flags & (1 << slot) != 0 {
            continue;
        }
        let Some(a) = dm.assoc.iter().find(|a| a.point == *name) else { continue };
        let Some(ent) = d.entity(a.handle) else { continue };
        let point = match *name {
            "p13" => dm.p13,
            "p14" => dm.p14,
            "p15" => dm.p15,
            "p16" => dm.p16,
            _ => continue,
        };
        if let EntityKind::LwPolyline(p) = &ent.kind {
            let index = match &a.snap {
                AssocSnap::Vertex { index } => Some(*index),
                AssocSnap::Start => Some(0),
                AssocSnap::End => p.vertices.len().checked_sub(1),
                _ => None,
            };
            let Some((osnap, param, segment)) = index.and_then(|i| polyline_vertex_ref(p, i)) else { continue };
            flags |= 1 << slot;
            refs.push(OsnapRef { osnap, main: a.handle, segment, param, point, other: None });
            continue;
        }
        if !whole_object_ref(&ent.kind) {
            continue;
        }
        let (osnap, param, other) = match &a.snap {
            // AutoCAD marks a curve's start with osnap 13 and its end with osnap 1 (group 72).
            AssocSnap::Start => (if matches!(ent.kind, EntityKind::Point(_)) { 1 } else { 13 }, 0.0, None),
            AssocSnap::End => (1, 1.0, None),
            AssocSnap::Vertex { .. } => (1, 0.0, None),
            AssocSnap::Mid => (2, 0.0, None),
            AssocSnap::Center => (if matches!(ent.kind, EntityKind::Point(_)) { 4 } else { 3 }, 0.0, None),
            AssocSnap::OnCircle { angle } => (10, *angle, None),
            AssocSnap::Intersection { other } => {
                if !d.entity(*other).is_some_and(|o| whole_object_ref(&o.kind)) {
                    continue;
                }
                (6, 0.0, Some(*other))
            }
        };
        flags |= 1 << slot;
        refs.push(OsnapRef { osnap, main: a.handle, segment: 0, param, point, other });
    }
    (flags, refs)
}

/// The single standard reference of a radial or diametric dimension: the circle or arc it
/// measures, by its centre, with associativity flag 2. AutoCAD writes radial and diametric
/// dimensions that way: the one reference names the geometry, whose radius or diameter the
/// dimension then follows. Returns no flags and no references when the association does not name
/// a circle or arc, so such a dimension is saved unassociated rather than pointing at nothing.
fn radial_ref(d: &Drawing, assoc: &[DimAssoc]) -> (i64, Vec<OsnapRef>) {
    for a in assoc {
        let Some(ent) = d.entity(a.handle) else { continue };
        let centre = match &ent.kind {
            EntityKind::Circle(c) => c.center.xy(),
            EntityKind::Arc(arc) => arc.center.xy(),
            _ => continue,
        };
        if !centre.is_finite() {
            continue;
        }
        return (2, vec![OsnapRef { osnap: 3, main: a.handle, segment: 0, param: 0.0, point: centre.to3(0.0), other: None }]);
    }
    (0, Vec::new())
}
