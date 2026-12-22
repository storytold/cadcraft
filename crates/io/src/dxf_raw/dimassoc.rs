//! DIMASSOC preservation, extending CADCraft #2096 for mixed references.
//! DXF Reference 2024, DIMASSOC and DICTIONARY. Keep the original point groups only:
//! the current writer already owns extension dictionaries, annotation contexts and
//! reactor allocation. Normal entity handles (including those in blocks) are stable.

use super::{Drawing, EntityKind, Foreign, Handle, HashMap, MAX_DEPTH, MAX_OBJECTS, Recs, Tag, entries, handle, head, is_dictionary, raw, tag};
use cadcraft_doc::foreign::{DimPath, KeptDimAssoc};
use cadcraft_doc::{DimKind, Dimension, EntityStore, RawTag};
use cadcraft_geom::Vec2;
use std::collections::{BTreeSet, HashSet};

/// Index original reverse links once, only when a DIMASSOC needs preservation. A
/// path gives ownership order, not which of the objects carry the reactor.
fn reactors((blocks, entities): (&Recs, &Recs)) -> HashSet<(Handle, Handle)> {
    let mut out = HashSet::new();
    for (_, _, tags) in blocks.iter().chain(entities).filter(|(_, _, t)| super::has_groups(t)) {
        let header = head(tags);
        let Some(source) = header.handle.as_deref().and_then(handle) else { continue };
        out.extend(header.reactors.iter().filter_map(|id| handle(id)).map(|reactor| (source, reactor)));
    }
    out
}

/// Follow both sides of each ownership edge. A stray object, a second owner's dictionary,
/// or an association pointing at a different dimension cannot become this one's record.
pub(super) fn keep(
    f: &mut Foreign,
    d: &Drawing,
    objects: &Recs,
    by_handle: &HashMap<String, usize>,
    dicts: &HashMap<String, String>,
    records: (&Recs, &Recs),
) {
    if !objects.iter().any(|(k, _, _)| *k == "DIMASSOC") {
        return;
    }
    let record = |h: &str| by_handle.get(h).and_then(|i| objects.get(*i));
    let mut reverse = None;
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for st in spaces {
        for e in st.iter() {
            let EntityKind::Dimension(dm) = &e.kind else { continue };
            let owner = e.handle.hex();
            let Some(xd) = dicts.get(&owner) else { continue };
            let Some((k, _, dict)) = record(xd) else { continue };
            if !is_dictionary(k) || head(dict).owner.as_ref() != Some(&owner) {
                continue;
            }
            let Some((_, id)) = entries(dict).into_iter().find(|(key, _)| key.eq_ignore_ascii_case("ACAD_DIMASSOC")) else { continue };
            let Some(("DIMASSOC", _, tags)) = record(&id) else { continue };
            let Some(marker) = tags.iter().position(|t| t.code == 100 && t.str() == "AcDbDimAssoc") else { continue };
            let Some((dim, body)) = tags.get(marker + 1..).and_then(|tail| tail.split_first()) else { continue };
            if head(tags).owner.as_ref() != Some(xd) || dim.code != 330 || handle(&dim.str()) != Some(e.handle) {
                continue;
            }
            if f.dimassocs.len() >= MAX_OBJECTS {
                return;
            }
            // Even a supported snap can have an incomplete imported point.
            // Check before the standard writer's fast path hides that loss.
            let positions_valid = body.split(|t| t.code == 1).skip(1).all(|point| pick_position(point).is_some());
            if positions_valid && crate::dxf_write::reproduces(d, dm, body) {
                continue;
            }
            let Some((flags, paths)) = paths(d, st, e.handle, dm, body) else {
                // A verified owner can lose unsupported picks even when an
                // editable end survives. Zero flags describe no picks.
                if body.iter().any(|t| t.code == 90 && t.i64() != 0) {
                    f.dimassocs.insert(e.handle, None);
                }
                continue;
            };
            let Some(reactor) = handle(&id) else { continue };
            let reverse = reverse.get_or_insert_with(|| reactors(records));
            let mut sources = BTreeSet::new();
            for path in &paths {
                let mut members = path.handles.iter().copied().filter(|h| reverse.contains(&(*h, reactor))).peekable();
                // A writer may omit reverse links altogether. In that case attach to
                // the picked outer object, never to every instance's shared geometry.
                if members.peek().is_none() {
                    sources.extend(path.handles.first().copied());
                } else {
                    sources.extend(members);
                }
            }
            f.dimassocs.insert(
                e.handle,
                // None is the existing loss marker. The ordinary writer can
                // still save any independently supported end.
                positions_valid.then(|| KeptDimAssoc {
                    kind: dm.kind,
                    links: dm.assoc.clone(),
                    flags,
                    origins: KeptDimAssoc::origins(dm),
                    body: ordered_body(body),
                    paths,
                    sources,
                }),
            );
        }
    }
}

pub(crate) fn pick_position(point: &[Tag]) -> Option<Vec2> {
    let coord = |code| point.iter().find(|t| t.code == code).map(Tag::f64);
    match (coord(10), coord(20)) {
        (Some(x), Some(y)) => Some(Vec2::new(x, y)),
        // Only an endpoint can omit coordinates, and only if supplying
        // zero gives the blank pair without changing an existing value.
        (x, y) if x.or(y).unwrap_or_default() == 0. && point.iter().any(|t| t.code == 72 && matches!(t.i64(), 1 | 13)) => Some(Vec2::ZERO),
        _ => None,
    }
}

/// The DWG bridge scans forward for each field. Complete each validated
/// point separately so a missing field cannot borrow from the next one.
/// Store the result once so edits and both writers see the same groups.
fn ordered_body(body: &[Tag]) -> Vec<RawTag> {
    fn append(out: &mut Vec<RawTag>, part: &[Tag], codes: &[i32]) {
        for &code in codes {
            let start = out.len();
            // Preserve repeated handles and xref strings in path order.
            out.extend(part.iter().filter(|t| t.code == code).map(raw));
            if out.len() == start && matches!(code, 70 | 71 | 73 | 74 | 75 | 91 | 92 | 40 | 10 | 20 | 30) {
                out.push(RawTag { code, value: "0".into() });
            }
        }
    }

    let mut groups = body.split(|t| t.code == 1);
    let mut out = Vec::with_capacity(body.len());
    append(&mut out, groups.next().unwrap_or_default(), &[90, 70, 71]);
    for point in groups {
        out.push(RawTag { code: 1, value: "AcDbOsnapPointRef".into() });
        append(&mut out, point, &[72]);
        if point.iter().any(|t| t.code == 331) {
            append(&mut out, point, &[331, 73, 91, 301]);
        }
        append(&mut out, point, &[40, 10, 20, 30]);
        if point.iter().any(|t| t.code == 332) {
            append(&mut out, point, &[332, 74, 92, 302]);
        } else {
            out.extend(point.iter().filter(|t| matches!(t.code, 74 | 92 | 302)).map(raw));
        }
        append(&mut out, point, &[75]);
    }
    out
}

/// Recheck the ordered path on save. Even if all handles still exist, a retargeted
/// insert may no longer lead to the referenced entity.
pub(crate) fn body(d: &Drawing, st: &EntityStore, owner: Handle, dm: &Dimension) -> Option<Vec<Tag>> {
    let a = d.foreign.dimassocs.get(&owner)?.as_ref()?;
    if !a.applies_to(d, st, dm) {
        return None;
    }
    let mut body: Vec<_> = a.body.iter().map(tag).collect();
    // Endpoint readers may use the saved point to distinguish a line's ends. After
    // moving an editable end, don't leave its old coordinates pointing to the other end.
    // Whole-group transforms have already carried the dependent points too.
    let radial = matches!(dm.kind, DimKind::Radius | DimKind::Diameter);
    let current = KeptDimAssoc::origins(dm);
    let mut paths = a.paths.iter();
    for point in body.split_mut(|t| t.code == 1).skip(1) {
        // A free last point has no path or editable origin. Its coordinates
        // are already in the saved body, including the original Z.
        if !point.iter().any(|t| t.code == 331) {
            continue;
        }
        let path = paths.next()?;
        if point.iter().any(|t| t.code == 332) {
            paths.next()?;
        }
        // Preserve a blank even for a centre that would normally be refreshed.
        // An independently edited end still supplies its new position.
        let changed = path.origin_slot.filter(|&i| a.origins.get(i) != current.get(i));
        if changed.is_none()
            && let Some(snap) = point.iter().find(|t| t.code == 72)
            && DimPath::blank_pick(snap.i64(), pick_position(point)?, path.origin_slot.and_then(|i| current.get(i)).map(|p| p.xy()))
        {
            continue;
        }
        // Either slot can name the centre, even if a previous save put a rim point there.
        let at = if radial && point.iter().any(|t| t.code == 72 && matches!(t.i64(), 3 | 4)) {
            let Some(h) = point.iter().find(|t| t.code == 331).and_then(|t| handle(&t.str())) else { continue };
            match d.entity(h).map(|e| &e.kind) {
                Some(EntityKind::Circle(c)) => Some(c.center),
                Some(EntityKind::Arc(a)) => Some(a.center),
                _ => None,
            }
        } else {
            changed.and_then(|i| current.get(i).copied())
        };
        if let Some(at) = at {
            for t in point.iter_mut() {
                match t.code {
                    10 => *t = Tag::f(10, at.x),
                    20 => *t = Tag::f(20, at.y),
                    30 => *t = Tag::f(30, at.z),
                    _ => {}
                }
            }
        }
        // Some writers use 1 with a stored line start. Once that start lands
        // at (0,0), only code 13 can distinguish it from a blank end.
        if path.is_line_start()
            && point.iter().filter(|t| matches!(t.code, 10 | 20)).all(|t| t.f64() == 0.)
            && let Some(snap) = point.iter_mut().find(|t| t.code == 72 && t.i64() == 1)
        {
            *snap = Tag::i(72, 13);
        }
    }
    Some(body)
}

fn paths(d: &Drawing, st: &EntityStore, owner: Handle, dm: &Dimension, body: &[Tag]) -> Option<(i64, Vec<DimPath>)> {
    let value = |group: &[Tag], code| group.iter().find(|t| t.code == code).map_or(0, Tag::i64);
    let mut groups = body.split(|t| t.code == 1);
    let header = groups.next().unwrap_or_default();
    let flags = value(header, 90);
    let limit = match dm.kind {
        DimKind::Angular => 15,
        DimKind::Angular3P => 7,
        DimKind::Ordinate { .. } => 1,
        _ => 3,
    };
    if !(1..=limit).contains(&flags)
        || header.iter().filter(|t| t.code == 90).count() != 1
        || header.iter().any(|t| !matches!(t.code, 90 | 70 | 71))
        || body.iter().any(|t| t.code == 1 && t.str() != "AcDbOsnapPointRef")
    {
        return None;
    }
    let mut paths: Vec<DimPath> = Vec::new();
    let radial = matches!(dm.kind, DimKind::Radius | DimKind::Diameter);
    let names: &[&str] = if radial { &["defpt", "p15"] } else { &["p13", "p14", "p15", "p16"] };
    let mut slots = names.iter().enumerate().filter(|(i, _)| flags & (1 << i) != 0);
    let origins = KeptDimAssoc::origins(dm);
    let mut parent: Option<usize> = None;
    for point in groups {
        if paths.len() >= MAX_DEPTH
            || point.iter().filter(|t| t.code == 72).count() != 1
            || !matches!(value(point, 75), 0 | 1)
            || (matches!(value(point, 72), 6 | 11) && !point.iter().any(|t| t.code == 332))
            || point.iter().any(|t| !matches!(t.code, 72..=75 | 91 | 92 | 301 | 302 | 331 | 332 | 40 | 10 | 20 | 30))
        {
            return None;
        }
        let sourced = point.iter().any(|t| t.code == 331);
        let slot = if let Some(i) = parent.take() {
            // Only a continuation can be a free point. It consumes neither
            // a dimension slot nor a path, so it needs no synthetic handle.
            let next = sourced.then_some(paths.len());
            paths[i].remember_last(next, value(point, 72), pick_position(point)?);
            if !sourced {
                if value(point, 75) != 0 || point.iter().any(|t| matches!(t.code, 301 | 332)) {
                    return None;
                }
                continue;
            }
            crate::dxf_read::dependent_slot(d, dm, point, names)
        } else if sourced {
            Some(slots.next()?.0)
        } else {
            return None;
        };
        if value(point, 75) == 1 {
            parent = Some(paths.len());
        }
        for (code, index) in [(331, 91), (332, 92)] {
            let mut handles = Vec::new();
            for t in point.iter().filter(|t| t.code == code) {
                let h = handle(&t.str())?;
                if h == owner || handles.len() >= MAX_DEPTH || handles.contains(&h) {
                    return None;
                }
                handles.push(h);
            }
            if !handles.is_empty() {
                let segment = value(point, index);
                let mut path = DimPath::new(d, st, handles, segment)?;
                if code == 331 {
                    path.origin_slot = slot;
                    let snap = value(point, 72);
                    // A direct radial centre is already refreshed by body(), in either slot.
                    if !(radial && matches!(snap, 3 | 4) && path.handles.len() == 1)
                        && let Some(at) = pick_position(point)
                    {
                        let edge = if value(point, 73) == 2 { segment } else { 0 };
                        path.remember_pick(d, st, snap, edge, at, slot.and_then(|i| origins.get(i)).map(|p| p.xy()));
                    }
                }
                paths.push(path);
            }
        }
    }
    (parent.is_none() && slots.next().is_none()).then_some((flags, paths))
}
