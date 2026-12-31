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
use cadcraft_doc::{DimKind, Dimension, Drawing, Hatch, MLeader, MText, RawTag, TextStyle};
use craft_dxf::{Tag, Version};

fn raw(t: &Tag) -> RawTag {
    RawTag { code: t.code, value: t.str() }
}

fn finish(h: DefaultHasher) -> u64 {
    h.finish()
}

/// The model fields an MTEXT's defined height and extents (groups 46, 42, 43) depend on. The
/// insertion point, rotation and attachment do not change them, so a moved or rotated text keeps
/// them. `style` is the text style the MTEXT names, as the drawing has it: a style whose font or
/// width factor changed lays the same text out differently.
pub(crate) fn mtext_fingerprint(t: &MText, style: Option<&TextStyle>) -> u64 {
    let mut h = DefaultHasher::new();
    t.contents.hash(&mut h);
    t.style.hash(&mut h);
    format!("{style:?}").hash(&mut h);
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

/// A multileader's whole model, the multileader style it names (its landing gap is one of the
/// groups kept) and the text styles it lays its text out with: the one its own text names and
/// the one its multileader style names, and the base of the block it holds as content.
pub(crate) fn mleader_fingerprint(d: &Drawing, m: &MLeader) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{m:?}").hash(&mut h);
    let style = d.mleader_styles.iter().find(|s| s.name.eq_ignore_ascii_case(&m.style));
    format!("{style:?}").hash(&mut h);
    let own = m.text.as_ref().map(|t| t.style.as_str());
    for name in [own, style.map(|s| s.text_style.as_str())].into_iter().flatten() {
        format!("{:?}", d.text_styles.by_name(name)).hash(&mut h);
    }
    // The matrix of block content (group 47) is made from the block's base.
    let base = m.block.as_ref().and_then(|b| d.block(&b.block)).map(|b| b.base);
    format!("{base:?}").hash(&mut h);
    finish(h)
}

/// An MTEXT's groups outside the model: its drawing direction (72) when it is not "by style"
/// (5), which holds whatever is edited, and its defined height (46) and extents (42, 43), which
/// hold while its text, style and size do. `tags` are the record's groups after the type.
pub(crate) fn mtext_groups(tags: &[Tag], t: &MText, style: Option<&TextStyle>) -> Option<KeptGroups> {
    let own = crate::dxf_read::mtext_dxf::own_values(tags);
    let first = |code: i32| own.iter().copied().find(|x| x.code == code);
    let always: Vec<RawTag> = first(72).filter(|x| x.i64() != 5).map(raw).into_iter().collect();
    let sized: Vec<RawTag> = [46, 42, 43].into_iter().filter_map(first).map(raw).collect();
    if always.is_empty() && sized.is_empty() {
        return None;
    }
    let parts = if sized.is_empty() { Vec::new() } else { vec![(0, sized)] };
    Some(KeptGroups { fingerprint: mtext_fingerprint(t, style), always, parts })
}

/// A hatch's boundary loops made of edges, some of them elliptic or spline (index and groups
/// from the loop's edge count on), as the file had them.
pub(crate) fn hatch_groups(tags: &[Tag], h: &Hatch) -> Option<KeptGroups> {
    // The edges are in the hatch's own plane; the model has them in the plan, and saving writes
    // the plan's. Only a hatch in the plan (extrusion 0, 0, 1) can have its edges written as read.
    // The extrusion is the one the reader takes: the first 210, 220 and 230 anywhere in the record.
    let axis = |code: i32, default: f64| tags.iter().find(|t| t.code == code).map_or(default, Tag::f64);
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
pub(crate) fn mleader_groups(tags: &[Tag], d: &Drawing, m: &MLeader) -> Option<KeptGroups> {
    let start = tags.iter().position(|t| t.code == 100 && t.str().trim() == "AcDbMLeader")? + 1;
    let rest = tags.get(start..)?;
    let (own, after) = rest.split_at_checked(rest.iter().position(|t| t.code >= 1000).unwrap_or(rest.len()))?;
    // The reader takes its groups from the whole record: one after the xdata would be lost here.
    if after.iter().any(|t| t.code < 1000) || own.iter().any(|t| t.code == 330 && t.str().trim() != "0") {
        return None;
    }
    Some(KeptGroups { fingerprint: mleader_fingerprint(d, m), always: Vec::new(), parts: vec![(0, own.iter().map(raw).collect())] })
}

/// The model fields an arc-length dimension's kept arc groups (the angles 40 and 41, the partial
/// flag 70, the leader flag 71 and the leader points 16 and 17) describe: the geometry the arc
/// runs between and the text placement they were read with. An edited dimension is written
/// without them — computing the arc's start and end angles from 13, 14 and 15 (#1462's reading
/// of 40 and 41) is not attempted.
pub(crate) fn dimension_fingerprint(dm: &Dimension) -> u64 {
    let mut h = DefaultHasher::new();
    matches!(dm.kind, DimKind::ArcLength).hash(&mut h);
    for p in [dm.defpt, dm.p13, dm.p14, dm.p15, dm.text_mid] {
        for v in [p.x, p.y, p.z] {
            v.to_bits().hash(&mut h);
        }
    }
    dm.user_text_pos.hash(&mut h);
    finish(h)
}

/// An arc-length dimension's arc groups after its `AcDbArcDimension` marker (ezdxf's list: the
/// angles 40 and 41, the partial flag 70, the leader flag 71 and the leader points 16 and 17,
/// with the points' companion values), as the file had them. The writer writes 13, 14 and 15
/// from the model beside them.
pub(crate) fn dimension_groups(tags: &[Tag], dm: &Dimension) -> Option<KeptGroups> {
    let start = tags.iter().position(|t| t.code == 100 && t.str().trim() == "AcDbArcDimension")? + 1;
    let rest = tags.get(start..)?;
    let (own, after) = rest.split_at_checked(rest.iter().position(|t| t.code >= 1000).unwrap_or(rest.len()))?;
    // The reader takes its groups from the whole record: one after the xdata would be lost here.
    if after.iter().any(|t| t.code < 1000) {
        return None;
    }
    // The record's own dimtype: the writer keeps its type nibble while the dimension is as read
    // (the block and user-position bits it writes from what the dimension is now).
    let dimtype = tags.iter().take_while(|t| t.code < 1000).find(|t| t.code == 70).map(raw);
    // The model writes 13, 14 and 15 itself (with their companions); the record's arc groups
    // come back as read, the leader points' companions included. The dimtype alone is worth
    // keeping too: its type nibble is the writer's while the dimension is as read.
    let own: Vec<RawTag> = own.iter().filter(|t| !matches!(t.code, 13 | 23 | 33 | 14 | 24 | 34 | 15 | 25 | 35)).map(raw).collect();
    if own.is_empty() && dimtype.is_none() {
        return None;
    }
    Some(KeptGroups { fingerprint: dimension_fingerprint(dm), always: dimtype.into_iter().collect(), parts: vec![(0, own)] })
}

/// Whether groups read from a file of version `read` may be written to one of `target`: not to
/// an older one, whose readers may not know their forms.
pub(crate) fn fits_target(read: Option<&str>, target: Version) -> bool {
    read.and_then(Version::for_acadver).is_some_and(|v| v <= target)
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::{AnnoScale, Common, Drawing, EntityKind, MLeader, Space};
    use cadcraft_geom::Vec3;

    /// The groups of the multileader's record in the text the DWG bridge converts, as lines.
    fn bridge_attachment(d: &Drawing) -> Vec<String> {
        let (text, _) = crate::dxf_write::dwg_bridge(d, craft_dxf::Version::R2018).unwrap();
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let start = (1..lines.len()).find(|&i| lines[i] == "MULTILEADER" && lines[i - 1] == "0").unwrap();
        let end = start + lines[start..].iter().position(|l| *l == "ENDSEC").unwrap();
        (start..end).filter(|i| (i - start) % 2 == 1 && lines[*i] == "174").map(|i| lines[i + 1].to_string()).collect()
    }

    #[test]
    fn an_annotative_multileader_is_written_from_the_model_through_the_dwg_bridge() {
        let mut d = Drawing::new_metric();
        let m = MLeader {
            leaders: vec![vec![Vec3::ZERO, Vec3::new(2.0, 3.0, 0.0)]],
            landing: Vec3::new(5.0, 4.0, 0.0),
            dogleg: 0.75,
            text: None,
            style: "Standard".into(),
            arrow_size: 0.3,
            spline: false,
            block: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
        let opts = crate::SaveOptions { version: Some(craft_dxf::Version::R2018), binary: false };
        let mut lines: Vec<String> = String::from_utf8(crate::write_with(&d, "x.dxf", &opts).unwrap()).unwrap().lines().map(str::to_string).collect();
        let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
        let end = start + lines[start..].iter().position(|l| l.trim() == "ENDSEC").unwrap();
        let at: Vec<usize> = (start..end).filter(|i| (i - start) % 2 == 1 && lines[*i].trim() == "174").collect();
        for i in at {
            lines[i + 1] = "6".into();
        }
        let mut d = crate::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
        let kept = bridge_attachment(&d);
        assert!(!kept.is_empty() && kept.iter().all(|v| v == "6"), "unedited, the kept groups are written: {kept:?}");
        // The bridge writes no annotation contexts, so no entity is planned as annotative: the
        // multileader is written from its model all the same.
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).map(|e| e.handle).unwrap();
        d.modify_entity(h, |e| e.common.anno_scales = vec![AnnoScale::unit()]).unwrap();
        let annotative = bridge_attachment(&d);
        assert!(annotative.iter().all(|v| v != "6"), "an annotative multileader keeps none of the source-scale groups: {annotative:?}");
    }
}
