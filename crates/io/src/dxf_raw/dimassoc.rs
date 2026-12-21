//! DIMASSOC preservation, extending CADCraft #2096 for mixed references.
//! DXF Reference 2024, DIMASSOC and DICTIONARY. Keep the original point groups only:
//! the current writer already owns extension dictionaries, annotation contexts and
//! reactor allocation. Normal entity handles (including those in blocks) are stable.

use super::{Drawing, EntityKind, Foreign, Handle, HashMap, MAX_DEPTH, MAX_OBJECTS, Recs, Tag, entries, handle, head, is_dictionary, raw, tag};
use cadcraft_doc::foreign::{DimPath, KeptDimAssoc};
use cadcraft_doc::{DimKind, Dimension, EntityStore};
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
            if crate::dxf_write::reproduces(d, dm, body) {
                continue;
            }
            let Some((flags, paths)) = paths(d, st, e.handle, dm.kind, body) else { continue };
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
                Some(KeptDimAssoc {
                    kind: dm.kind,
                    links: dm.assoc.clone(),
                    flags,
                    origins: KeptDimAssoc::origins(dm),
                    body: body.iter().map(raw).collect(),
                    paths,
                    sources,
                }),
            );
            if f.dimassocs.len() >= MAX_OBJECTS {
                return;
            }
        }
    }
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
    if !a.links.is_empty() && a.origins != KeptDimAssoc::origins(dm) {
        let radial = matches!(dm.kind, DimKind::Radius | DimKind::Diameter);
        let names: &[&str] = if radial { &["defpt", "p15"] } else { &["p13", "p14", "p15", "p16"] };
        let mut slots = names.iter().copied().zip(KeptDimAssoc::origins(dm)).enumerate().filter(|(i, _)| a.flags & (1 << i) != 0);
        let mut dependent = false;
        for point in body.split_mut(|t| t.code == 1).skip(1) {
            let continuation = dependent;
            dependent = point.iter().any(|t| t.code == 75 && t.i64() == 1);
            if continuation {
                continue;
            }
            let Some((i, (name, at))) = slots.next() else { break };
            // A lone centre reference names the circle itself, even in slot 2.
            let at = if radial && a.flags.count_ones() == 1 && point.iter().any(|t| t.code == 72 && matches!(t.i64(), 3 | 4)) {
                let Some(h) = point.iter().find(|t| t.code == 331).and_then(|t| handle(&t.str())) else { continue };
                match d.entity(h).map(|e| &e.kind) {
                    Some(EntityKind::Circle(c)) => c.center,
                    Some(EntityKind::Arc(a)) => a.center,
                    _ => continue,
                }
            } else if a.origins.get(i) == Some(&at) || !a.links.iter().any(|l| l.point == name) {
                continue;
            } else {
                at
            };
            for t in point {
                match t.code {
                    10 => *t = Tag::f(10, at.x),
                    20 => *t = Tag::f(20, at.y),
                    30 => *t = Tag::f(30, at.z),
                    _ => {}
                }
            }
        }
    }
    Some(body)
}

fn paths(d: &Drawing, st: &EntityStore, owner: Handle, kind: DimKind, body: &[Tag]) -> Option<(i64, Vec<DimPath>)> {
    let value = |group: &[Tag], code| group.iter().find(|t| t.code == code).map_or(0, Tag::i64);
    let mut groups = body.split(|t| t.code == 1);
    let header = groups.next().unwrap_or_default();
    let flags = value(header, 90);
    let limit = match kind {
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
    let mut paths = Vec::new();
    let mut points = 0;
    let mut dependent = false;
    for point in groups {
        points += u32::from(!dependent);
        dependent = value(point, 75) == 1;
        if points > flags.count_ones()
            || paths.len() >= MAX_DEPTH
            || point.iter().filter(|t| t.code == 72).count() != 1
            || !point.iter().any(|t| t.code == 331)
            || !matches!(value(point, 75), 0 | 1)
            || (matches!(value(point, 72), 6 | 11) && !point.iter().any(|t| t.code == 332))
            || point.iter().any(|t| !matches!(t.code, 72..=75 | 91 | 92 | 301 | 302 | 331 | 332 | 40 | 10 | 20 | 30))
        {
            return None;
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
                paths.push(DimPath::new(d, st, handles, value(point, index))?);
            }
        }
    }
    (!dependent && points == flags.count_ones()).then_some((flags, paths))
}
