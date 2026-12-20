//! Groups of MULTILEADER, HATCH and MTEXT records that the model does not hold, kept as read
//! ([`cadcraft_doc::foreign::KeptGroups`]) and written back while the entity is still as it was
//! read (#4182).
//!
//! The reader takes them from the file's records once the drawing is built, with a fingerprint
//! of the model fields they describe. The writer compares the entity it is about to write with
//! that fingerprint: equal, the kept groups stand in for what the model would have written;
//! different (the entity was edited), the entity is written from the model.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use cadcraft_doc::foreign::KeptGroups;
use cadcraft_doc::{Hatch, MLeader, MText, RawTag};
use craft_dxf::{Tag, Version};

fn raw(t: &Tag) -> RawTag {
    RawTag { code: t.code, value: t.str() }
}

fn finish(h: DefaultHasher) -> u64 {
    h.finish()
}

/// The model fields an MTEXT's defined height and extents (groups 46, 42, 43) depend on. The
/// insertion point, rotation and attachment do not change them, so a moved or rotated text keeps
/// them.
pub(crate) fn mtext_fingerprint(t: &MText) -> u64 {
    let mut h = DefaultHasher::new();
    t.contents.hash(&mut h);
    t.style.hash(&mut h);
    for v in [t.height, t.width, t.line_spacing] {
        v.to_bits().hash(&mut h);
    }
    t.line_spacing_exact.hash(&mut h);
    format!("{:?}", t.columns).hash(&mut h);
    finish(h)
}

/// The model fields a hatch's boundary loops are read into.
pub(crate) fn hatch_fingerprint(hatch: &Hatch) -> u64 {
    let mut h = DefaultHasher::new();
    hatch.loops.len().hash(&mut h);
    for l in &hatch.loops {
        l.outer.hash(&mut h);
        l.vertices.len().hash(&mut h);
        for v in &l.vertices {
            for x in [v.p.x, v.p.y, v.bulge] {
                x.to_bits().hash(&mut h);
            }
        }
    }
    finish(h)
}

/// A multileader's whole model.
pub(crate) fn mleader_fingerprint(m: &MLeader) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{m:?}").hash(&mut h);
    finish(h)
}

/// An MTEXT's groups outside the model: its drawing direction (72) when it is not "by style"
/// (5), which holds whatever is edited, and its defined height (46) and extents (42, 43), which
/// hold while its text, style and size do. `tags` are the record's groups after the type.
pub(crate) fn mtext_groups(tags: &[Tag], t: &MText) -> Option<KeptGroups> {
    let own = crate::dxf_read::mtext_dxf::before_columns(tags);
    let first = |code: i32| own.iter().find(|x| x.code == code);
    let always: Vec<RawTag> = first(72).filter(|x| x.i64() != 5).map(raw).into_iter().collect();
    let sized: Vec<RawTag> = [46, 42, 43].into_iter().filter_map(first).map(raw).collect();
    if always.is_empty() && sized.is_empty() {
        return None;
    }
    let parts = if sized.is_empty() { Vec::new() } else { vec![(0, sized)] };
    Some(KeptGroups { fingerprint: mtext_fingerprint(t), always, parts })
}

/// A hatch's boundary loops made of edges, some of them elliptic or spline (index and groups
/// from the loop's edge count on), as the file had them.
pub(crate) fn hatch_groups(tags: &[Tag], h: &Hatch) -> Option<KeptGroups> {
    // The edges are in the hatch's own plane; the model has them in the plan, and saving writes
    // the plan's. Only a hatch in the plan (extrusion 0, 0, 1) can have its edges written as read.
    let head = tags.get(..tags.iter().position(|t| t.code == 91).unwrap_or(tags.len())).unwrap_or(tags);
    let axis = |code: i32, default: f64| head.iter().find(|t| t.code == code).map_or(default, Tag::f64);
    if axis(210, 0.0) != 0.0 || axis(220, 0.0) != 0.0 || axis(230, 1.0) != 1.0 {
        return None;
    }
    let parts: Vec<(usize, Vec<RawTag>)> = crate::dxf_read::hatch_edge_loops(tags)
        .into_iter()
        .filter(|(i, _)| *i < h.loops.len())
        .map(|(i, g)| (i, g.iter().map(raw).collect()))
        .collect();
    (!parts.is_empty()).then(|| KeptGroups { fingerprint: hatch_fingerprint(h), always: Vec::new(), parts })
}

/// A multileader's own groups, after its `AcDbMLeader` marker and up to its xdata. None when it
/// holds block attribute values (their ATTDEF handles are not remapped).
pub(crate) fn mleader_groups(tags: &[Tag], m: &MLeader) -> Option<KeptGroups> {
    let start = tags.iter().position(|t| t.code == 100 && t.str().trim() == "AcDbMLeader")? + 1;
    let rest = tags.get(start..)?;
    let own = rest.get(..rest.iter().position(|t| t.code >= 1000).unwrap_or(rest.len()))?;
    if own.iter().any(|t| t.code == 330 && t.str().trim() != "0") {
        return None;
    }
    Some(KeptGroups { fingerprint: mleader_fingerprint(m), always: Vec::new(), parts: vec![(0, own.iter().map(raw).collect())] })
}

/// Whether groups read from a file of version `read` may be written to one of `target`: not to
/// an older one, whose readers may not know their forms.
pub(crate) fn fits_target(read: Option<&str>, target: Version) -> bool {
    read.and_then(Version::for_acadver).is_some_and(|v| v <= target)
}
