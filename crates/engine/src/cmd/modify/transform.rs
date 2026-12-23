use cadcraft_doc::EntityKind;
use cadcraft_geom::Vec3;

use super::{Entity, Handle, Mat3, Result, Session, Value, Vec2, bad, bool_or, erase_kept, f64_req, json, point_param, point_req, targets};

// ---------------- core operations ----------------

pub(crate) fn transform_entities(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    let done = transform_entities_quiet(s, hs, m, copy)?;
    say_skipped(s, hs);
    Ok(done)
}

/// [`transform_entities`] without the command line note about the objects left out, for a caller
/// that makes several copies of the same objects and says it once ([`say_skipped`]).
pub(crate) fn transform_entities_quiet(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    let pairs = clip_pairs(s, hs);
    edit_entities(s, hs, copy, &pairs, m, |e| {
        e.kind.transform(m);
        e.common.transform_moves(m);
    })
}

/// [`transform_entities_quiet`] reusing pairs a caller computed once for a whole
/// command: discovering partners scans every entity, so a copy loop must not
/// pay it per copy.
pub(crate) fn transform_entities_paired(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool, pairs: &[(Handle, Handle)]) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    edit_entities(s, hs, copy, pairs, m, |e| {
        e.kind.transform(m);
        e.common.transform_moves(m);
    })
}

/// Like [`transform_entities`] but without viewport/boundary coupling: stretch
/// moves whole objects through here, and a stretch that moves a clipping
/// boundary whole must not drag its unselected viewport along. (Grip edits go
/// through the coupled paths, like MOVE.)
pub(crate) fn transform_entities_uncoupled(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    edit_entities(s, hs, copy, &[], m, |e| {
        e.kind.transform(m);
        e.common.transform_moves(m);
    })
}

/// The clipped-viewport pairs (viewport, boundary) touching `hs`: the scan
/// edit_entities couples by. Only seeds still in the drawing discover
/// partners (as `coupled_count` counts): an erased boundary's handle must not
/// drag its live viewport into an edit. A live viewport seed keeps its pair
/// even when the boundary it names is missing.
pub(crate) fn clip_pairs(s: &Session, hs: &[Handle]) -> Vec<(Handle, Handle)> {
    let Ok(d) = s.doc() else { return Vec::new() };
    let seeds: std::collections::HashSet<Handle> = hs.iter().copied().filter(|h| d.entity(*h).is_some()).collect();
    d.model
        .iter()
        .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
        .chain(d.blocks.values().flat_map(|b| b.entities.iter()))
        .filter_map(|e| {
            if let EntityKind::Viewport(v) = &e.kind
                && let Some(clip) = v.clip
                && (seeds.contains(&e.handle) || seeds.contains(&clip))
            {
                Some((e.handle, clip))
            } else {
                None
            }
        })
        .collect()
}

/// How many objects one coupled copy of `hs` makes: the deduplicated live handles plus
/// the clipped-viewport partners they carry with them (the expansion `edit_entities`
/// performs). Array preflight counts with this, so MAXARRAY cannot be exceeded through
/// an unselected partner.
pub(crate) fn coupled_count(s: &Session, hs: &[Handle]) -> usize {
    let Ok(d) = s.doc() else { return hs.len() };
    let wanted: std::collections::HashSet<Handle> = hs.iter().copied().filter(|h| d.entity(*h).is_some()).collect();
    let mut seen = wanted.clone();
    for e in d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter())) {
        if let EntityKind::Viewport(v) = &e.kind
            && let Some(clip) = v.clip
            && (wanted.contains(&e.handle) || wanted.contains(&clip))
        {
            seen.insert(e.handle);
            if d.entity(clip).is_some() {
                seen.insert(clip);
            }
        }
    }
    seen.len()
}

/// MIRROR's default hatch policy retains the fill direction while reflecting its boundary.
/// Keep this in the command layer: a reflection of an entire inserted block still transforms
/// all of its contents, rather than applying the policy for individually selected hatches.
pub(super) fn mirror_kind(k: &mut EntityKind, m: &Mat3) {
    // The file-defined line families are part of the hatch's fill direction too, so keep them.
    let retained = match k {
        EntityKind::Hatch(h) => Some((h.angle, h.gradient.as_ref().map(|g| g.angle), std::mem::take(&mut h.pattern_lines))),
        _ => None,
    };
    k.transform(m);
    if let (EntityKind::Hatch(h), Some((angle, gradient_angle, pattern_lines))) = (k, retained) {
        h.angle = angle;
        h.pattern_lines = pattern_lines;
        if let (Some(g), Some(angle)) = (&mut h.gradient, gradient_angle) {
            g.angle = angle;
        }
    }
}

/// Reflection reverses the endpoint order of arcs. Check the actual output
/// handles after copies have been remapped, so unselected sources stay alone.
fn mirror_dimension_ends(d: &mut cadcraft_doc::Drawing, mirrored: &[Handle], copy: bool) -> Result<()> {
    use cadcraft_doc::AssocSnap::{End, Start};
    let reversed: std::collections::HashSet<_> = mirrored
        .iter()
        .copied()
        .filter(|&h| match d.entity(h).map(|e| &e.kind) {
            Some(EntityKind::Arc(_)) => true,
            Some(EntityKind::Ellipse(e)) => (cadcraft_geom::ccw_sweep(e.start, e.end) - cadcraft_geom::TAU).abs() >= 1e-9,
            _ => false,
        })
        .collect();
    if reversed.is_empty() {
        return Ok(());
    }
    // Only copies can reference newly allocated handles. In place, a linked
    // dimension may be outside the selection, even on a different sheet.
    let selected: std::collections::HashSet<_> = mirrored.iter().copied().collect();
    let linked = |e: &Entity| {
        let EntityKind::Dimension(dm) = &e.kind else { return false };
        // A reflected DIMARC exchanged p13 and p14. If only its arc
        // moved, keep Start and End in their slots: recompute will put
        // the new counter-clockwise endpoints there.
        if matches!(dm.kind, cadcraft_doc::DimKind::ArcLength) && !selected.contains(&e.handle) {
            return false;
        }
        dm.assoc.iter().any(|a| reversed.contains(&a.handle) && matches!(a.snap, Start | End))
    };
    let dims: Vec<_> = if copy {
        mirrored.iter().copied().filter(|&h| d.entity(h).is_some_and(|e| linked(e))).collect()
    } else {
        d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).filter(|e| linked(e)).map(|e| e.handle).collect()
    };
    for h in dims {
        d.modify_entity(h, |e| {
            let EntityKind::Dimension(dm) = &mut e.kind else { return };
            for a in &mut dm.assoc {
                if reversed.contains(&a.handle) {
                    a.snap = match a.snap {
                        Start => End,
                        End => Start,
                        _ => continue,
                    };
                }
            }
        })?;
    }
    Ok(())
}

/// Reflect selected entities with the command policy that retains individual hatch fill directions.
pub(super) fn mirror_entities(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    say_skipped(s, hs);
    let pairs = clip_pairs(s, hs);
    edit_entities(s, hs, copy, &pairs, m, |e| mirror_kind(&mut e.kind, m))
}

/// Scale `hs` by `f` about `base` in 3D, as AutoCAD 2024's SCALE does: about the base point's XY,
/// and every height of the objects about its Z, their thickness too.
pub(crate) fn scale_entities(s: &mut Session, hs: &[Handle], base: Vec3, f: f64, copy: bool) -> Result<Vec<Handle>> {
    let m = Mat3::scale_about(base.xy(), f);
    refuse_ole_frames(s, hs, &m, copy)?;
    say_skipped(s, hs);
    let pairs = clip_pairs(s, hs);
    edit_entities(s, hs, copy, &pairs, &m, |e| {
        e.kind.transform(&m);
        e.common.transform_moves(&m);
        e.kind.scale_heights(base.z, f);
        e.common.thickness *= f;
    })
}

/// The objects among `hs`, each once, that a transform cannot move (a 3D solid or proxy object
/// kept only as the tags read from the file): they are left out of every transform and its count.
pub(crate) fn skipped(s: &Session, hs: &[Handle]) -> Vec<Handle> {
    let Ok(d) = s.doc() else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    hs.iter().copied().filter(|h| d.entity(*h).is_some_and(|e| !e.kind.transforms()) && seen.insert(*h)).collect()
}

/// The `skipped` answer of a transform command: the handles of the objects it left out.
pub(crate) fn skipped_json(s: &Session, hs: &[Handle]) -> Value {
    json!(skipped(s, hs).iter().map(|h| h.hex()).collect::<Vec<_>>())
}

/// Tell on the command line how many of `hs` a transform leaves out ([`skipped`]).
pub(crate) fn say_skipped(s: &mut Session, hs: &[Handle]) {
    match skipped(s, hs).len() {
        0 => {}
        1 => s.echo("1 object this command cannot work on was left out."),
        n => s.echo(format!("{n} objects this command cannot work on were left out.")),
    }
}

/// An OLE2FRAME only translates or scales uniformly (its corners stay axis aligned): refuse any other `m` before anything
/// changes, instead of reporting success and leaving the frame where it was.
pub(crate) fn refuse_ole_frames(s: &Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<()> {
    if cadcraft_doc::ole_frame_accepts(m) || !holds_ole_frame(s, hs, copy)? {
        return Ok(());
    }
    Err(ole_refusal())
}

/// The refusal for a transform an OLE2FRAME cannot take.
pub(crate) fn ole_refusal() -> crate::EngineError {
    crate::EngineError::Other(
        "An OLE object can only be moved, copied or scaled uniformly; other transforms (rotation, mirroring, non-uniform scale, alignment) are not supported.".into(),
    )
}

/// Whether `hs` holds an OLE2FRAME a transform would touch. An in-place edit (`copy` false) skips
/// an object on a locked layer (see edit_entities), so such a frame cannot be refused.
pub(crate) fn holds_ole_frame(s: &Session, hs: &[Handle], copy: bool) -> Result<bool> {
    let d = s.doc()?;
    Ok(hs.iter().any(|h| {
        d.entity(*h).is_some_and(|e| {
            let locked = !copy && d.layer(&e.common.layer).is_some_and(|l| l.locked);
            !locked && matches!(&e.kind, cadcraft_doc::EntityKind::Unknown(u) if u.is_ole_frame())
        })
    }))
}

/// `p` at the current elevation (ELEVATION), the Z AutoCAD gives a point entered without one.
pub(crate) fn at_elevation(s: &Session, p: Vec2) -> Vec3 {
    let z = s.try_doc().map(|d| d.header.f64("ELEVATION", 0.0)).filter(|z| z.is_finite());
    Vec3::new(p.x, p.y, z.unwrap_or(0.0))
}

/// Apply `edit` to each of `hs` still in the drawing, or to a copy of each when `copy`; an object
/// on a locked layer is left alone unless it is copied. The handles edited or made.
pub(super) fn edit_entities(
    s: &mut Session,
    hs: &[Handle],
    copy: bool,
    pairs: &[(Handle, Handle)],
    m: &Mat3,
    edit: impl Fn(&mut Entity),
) -> Result<Vec<Handle>> {
    // Each handle once: a repeated target would be edited (or copied) twice, and on a copy
    // the source-to-copy map could keep only one destination, leaving the other copy
    // pointing at the original.
    let mut seen0: std::collections::HashSet<Handle> = std::collections::HashSet::new();
    let deduped: Vec<Handle> = hs.iter().copied().filter(|h| seen0.insert(*h)).collect();
    let hs: &[Handle] = &deduped;
    // A clipped viewport and its boundary transform together (F15): transforming either
    // carries the other (`pairs`, gathered by the caller before any edit; on a copy, the
    // copied viewport is repointed at the copied boundary below). Stretch passes no
    // pairs and keeps unselected partners where they are.
    let mut expanded: Vec<Handle> = hs.to_vec();
    {
        // A partner on a locked layer is not added: an explicit edit of the
        // unlocked side must not drag a locked partner along.
        let partner_locked =
            |p: Handle| -> bool { !copy && s.doc().ok().and_then(|d| d.entity(p).and_then(|e| d.layer(&e.common.layer))).is_some_and(|l| l.locked) };
        // A seed on a locked layer is skipped below, so its pair is dropped too:
        // moving only the unlocked partner would misalign the two.
        let seed_locked =
            |p: Handle| -> bool { !copy && s.doc().ok().and_then(|d| d.entity(p).and_then(|e| d.layer(&e.common.layer))).is_some_and(|l| l.locked) };
        let mut seen: std::collections::HashSet<Handle> = expanded.iter().copied().collect();
        for h in hs {
            if seed_locked(*h) {
                continue;
            }
            for (vp, clip) in pairs {
                let partner = if *vp == *h {
                    Some(*clip)
                } else if *clip == *h {
                    Some(*vp)
                } else {
                    None
                };
                if let Some(p) = partner
                    && !partner_locked(p)
                    && seen.insert(p)
                {
                    expanded.push(p);
                }
            }
        }
    }
    let hs: &[Handle] = &expanded;
    // Nothing to edit leaves the drawing untouched, so the command records no empty undo step.
    let any = {
        let d = s.doc()?;
        hs.iter().any(|h| {
            d.space_of(*h).is_some()
                && d.entity(*h).is_some_and(|e| e.kind.transforms() && (copy || !d.layer(&e.common.layer).is_some_and(|l| l.locked)))
        })
    };
    if !any {
        return Ok(Vec::new());
    }
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    let mut copies = Vec::new();
    let mut copied_dims = Vec::new();
    for h in hs {
        let Some(sp) = d.space_of(*h) else { continue };
        if d.entity(*h).is_some_and(|e| !e.kind.transforms()) {
            continue;
        }
        if copy {
            let Some(e) = d.entity(*h).map(|e| (**e).clone()) else { continue };
            let nh = d.new_handle();
            let mut ne = e;
            edit(&mut ne);
            ne.handle = nh;
            if let Some(st) = d.space_mut(&sp) {
                if matches!(&ne.kind, EntityKind::Dimension(dm) if !dm.assoc.is_empty()) {
                    copied_dims.push(nh);
                }
                st.push(ne);
                out.push(nh);
                copies.push((*h, nh));
            }
        } else {
            let locked = d.entity(*h).and_then(|e| d.layer(&e.common.layer)).is_some_and(|l| l.locked);
            if locked {
                continue;
            }
            d.modify_entity(*h, &edit)?;
            out.push(*h);
        }
    }
    if copy && !copies.is_empty() {
        let map: std::collections::HashMap<Handle, Handle> = copies.iter().copied().collect();
        // A source may come after its dimension. Use only this set of copies,
        // leaving references to objects outside the set as the command chose.
        for dim in copied_dims {
            d.modify_entity(dim, |e| {
                let EntityKind::Dimension(dm) = &mut e.kind else { return };
                crate::assoc::remap_copied_links(dm, &map);
            })?;
        }
        for (vp, clip) in pairs {
            if let (Some(&new_vp), Some(&new_clip)) = (map.get(vp), map.get(clip)) {
                d.modify_entity(new_vp, |e| {
                    if let EntityKind::Viewport(v) = &mut e.kind {
                        v.clip = Some(new_clip);
                    }
                })?;
            }
        }
        crate::cmd::groups::replicate_groups_for_copies(d, &copies);
        let picked = read_records(&d.foreign, &copies);
        keep_read_records(d, picked);
    }
    if m.is_mirroring() {
        mirror_dimension_ends(d, &out, copy)?;
    }
    Ok(out)
}

/// Read-time text records for copies, under the copies' handles ([`read_records`]).
pub(crate) struct ReadRecords {
    fits: Vec<(Handle, Vec<(cadcraft_doc::Text, std::sync::Arc<cadcraft_doc::TextStyle>)>)>,
    tags: Vec<(Handle, String)>,
}

/// The read-time text records `records` holds (a drawing's own, or those the clipboard took
/// with the objects) for the originals of `copies` (`(original, copy)`).
pub(crate) fn read_records(records: &cadcraft_doc::foreign::Foreign, copies: &[(Handle, Handle)]) -> ReadRecords {
    ReadRecords {
        fits: copies.iter().filter_map(|(from, to)| records.text_fits.get(from).map(|r| (*to, r.clone()))).collect(),
        tags: copies.iter().filter_map(|(from, to)| records.text_fit_tags.get(from).map(|t| (*to, t.clone()))).collect(),
    }
}

/// Give the copies in `d` their originals' read-time text records, so the writer takes a copied
/// text from a file as read, and keeps its stored baseline start, until it differs from how its
/// original was read. Without them a copy was judged by distance alone, and one whose string
/// grew by a letter kept the stale start (#3729). The records are picked before this call, so
/// nothing else holds the drawing's own while they are added: COPY with a count comes here once
/// for each copy, and must not copy all of them each time.
pub(crate) fn keep_read_records(d: &mut cadcraft_doc::Drawing, picked: ReadRecords) {
    if picked.fits.is_empty() && picked.tags.is_empty() {
        return;
    }
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.text_fits.extend(picked.fits);
    f.text_fit_tags.extend(picked.tags);
}

pub(super) fn erase(s: &mut Session, hs: &[Handle]) -> Result<usize> {
    let d = s.doc()?;
    let free: Vec<Handle> = hs.iter().copied().filter(|h| !d.entity(*h).and_then(|e| d.layer(&e.common.layer)).is_some_and(|l| l.locked)).collect();
    let n = erase_kept(s, &free)?;
    s.set_selection(Vec::new());
    Ok(n)
}

pub(super) fn run_erase(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let n = erase(s, &hs)?;
    Ok(json!({ "erased": n }))
}

pub(super) fn delta_of(cmd: &str, p: &Value) -> Result<Vec2> {
    if let Some(d) = point_param(p, "delta") {
        return Ok(d);
    }
    let a = point_req(cmd, p, "from")?;
    let b = point_req(cmd, p, "to")?;
    Ok(b - a)
}

pub(super) fn run_move(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let d = delta_of("move", p)?;
    let moved = transform_entities(s, &hs, &Mat3::translate(d), false)?;
    Ok(json!({ "moved": moved.len(), "skipped": skipped_json(s, &hs) }))
}

pub(super) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let d = delta_of("copy", p)?;
    let n = match p.get("count") {
        None => 1,
        Some(v) => v.as_u64().filter(|n| (1..=10_000).contains(n)).ok_or_else(|| bad("copy", "`count` must be an integer from 1 to 10000"))?,
    };
    say_skipped(s, &hs);
    let mut out = Vec::new();
    for k in 1..=n {
        out.extend(transform_entities_quiet(s, &hs, &Mat3::translate(d * k as f64), true)?.into_iter().map(|h| h.hex()));
    }
    Ok(json!({ "handles": out, "skipped": skipped_json(s, &hs) }))
}

pub(super) fn run_rotate(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let base = point_req("rotate", p, "base")?;
    let a = f64_req("rotate", p, "angle")?.to_radians();
    let r = transform_entities(s, &hs, &Mat3::rotate_about(base, a), bool_or(p, "copy", false))?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>(), "skipped": skipped_json(s, &hs) }))
}

pub(super) fn run_scale(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let base = point_req("scale", p, "base")?;
    if p.get("x").is_some() || p.get("y").is_some() {
        if p.get("factor").is_some() {
            return Err(bad("scale", "Use either factor or both X and Y"));
        }
        // XY works in the UCS plane, but a Z that is not a number is still a bad base point.
        if p.get("base").and_then(|b| b.get(2)).is_some_and(|z| z.as_f64().is_none()) {
            return Err(bad("scale", "`base` Z must be a number"));
        }
        let copy = match p.get("copy") {
            None => false,
            Some(v) => v.as_bool().ok_or_else(|| bad("scale", "`copy` must be a boolean"))?,
        };
        return super::scale_xy::apply(s, &hs, base, f64_req("scale", p, "x")?, f64_req("scale", p, "y")?, copy);
    }
    let f = f64_req("scale", p, "factor")?;
    if f <= 0.0 {
        return Err(bad("scale", "factor must be positive"));
    }
    // A Z given with the base point, as AutoCAD takes one; without one, the current elevation.
    let base = match p.get("base").and_then(|b| b.get(2)) {
        Some(z) => z.as_f64().map(|z| Vec3::new(base.x, base.y, z)).ok_or_else(|| bad("scale", "`base` Z must be a number"))?,
        None => at_elevation(s, base),
    };
    let r = scale_entities(s, &hs, base, f, bool_or(p, "copy", false))?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>(), "skipped": skipped_json(s, &hs) }))
}

/// Validate MIRROR parameters and apply the reflection, optionally replacing the source entities.
pub(super) fn run_mirror(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let a = point_req("mirror", p, "p1")?;
    let b = point_req("mirror", p, "p2")?;
    if a.near(b, cadcraft_geom::EPS) {
        return Err(bad("mirror", "mirror line points coincide"));
    }
    let erase_src = bool_or(p, "erase", false);
    let r = mirror_entities(s, &hs, &Mat3::mirror(a, b), !erase_src)?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>(), "skipped": skipped_json(s, &hs) }))
}
