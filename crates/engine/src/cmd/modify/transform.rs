use cadcraft_doc::{AnnoDraw, Drawing, EntityKind, MText};
use cadcraft_geom::Vec3;

use super::mirror_attribs::{justified_left, keep_readable, turned_over_by};
use super::mirror_text::{self, TextMirror};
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
    // A direct image placement edit (MOVE, ROTATE, SCALE, MIRROR, ALIGN, MOCORO and the grip
    // modes) refuses the whole edit when an image's position is locked; COPY places new objects
    // and is allowed. Preflight, so a mixed selection changes nothing.
    crate::image_lock::refuse_moved(s, hs, copy)?;
    refuse_ole_frames(s, hs, m, copy)?;
    let pairs = clip_pairs(s, hs);
    let sizes = mirror_sizes(s.doc()?, hs, &pairs, m);
    let drawn = drawn_kinds(s.doc()?, hs, m);
    edit_entities(s, hs, copy, &pairs, |e| {
        if let Some(k) = drawn.get(&e.handle) {
            e.kind = k.clone();
        }
        // Of the callers, only grip MIRROR reflects.
        transform_reading_forward(&mut e.kind, m, sizes.get(&e.handle));
        e.common.transform_moves(m);
    })
}

/// [`transform_entities_quiet`] reusing pairs a caller computed once for a whole
/// command: discovering partners scans every entity, so a copy loop must not
/// pay it per copy.
pub(crate) fn transform_entities_paired(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool, pairs: &[(Handle, Handle)]) -> Result<Vec<Handle>> {
    crate::image_lock::refuse_moved(s, hs, copy)?;
    refuse_ole_frames(s, hs, m, copy)?;
    edit_entities(s, hs, copy, pairs, |e| {
        e.kind.transform(m);
        e.common.transform_moves(m);
    })
}

/// Like [`transform_entities`] but without viewport/boundary coupling: stretch
/// moves whole objects through here, and a stretch that moves a clipping
/// boundary whole must not drag its unselected viewport along. (Grip edits go
/// through the coupled paths, like MOVE.)
pub(crate) fn transform_entities_uncoupled(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    crate::image_lock::refuse_moved(s, hs, copy)?;
    refuse_ole_frames(s, hs, m, copy)?;
    edit_entities(s, hs, copy, &[], |e| {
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

/// Every handle an edit of `hs` touches: the unique seeds plus the clipped-viewport/boundary
/// partners `pairs` couples to them, skipping a partner on a locked layer for an in-place edit.
fn expanded_handles(s: &Session, hs: &[Handle], copy: bool, pairs: &[(Handle, Handle)]) -> Vec<Handle> {
    // Each handle once: a repeated target would be edited (or copied) twice, and on a copy
    // the source-to-copy map could keep only one destination, leaving the other copy
    // pointing at the original.
    let mut seen0: std::collections::HashSet<Handle> = std::collections::HashSet::new();
    let deduped: Vec<Handle> = hs.iter().copied().filter(|h| seen0.insert(*h)).collect();
    let mut expanded: Vec<Handle> = deduped.clone();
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
        for h in &deduped {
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
    expanded
}

/// Refuse before any write when an edit that would touch `hs` (including their viewport partners)
/// moves a locked image. A copy-only edit places new objects and is allowed.
pub(crate) fn refuse_coupled_moved(s: &Session, hs: &[Handle], copy: bool) -> Result<()> {
    let pairs = clip_pairs(s, hs);
    let expanded = expanded_handles(s, hs, copy, &pairs);
    crate::image_lock::refuse_moved(s, &expanded, copy)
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
pub(super) fn mirror_kind(k: &mut EntityKind, m: &Mat3, size: Option<&MirrorSize>) {
    // The file-defined line families are part of the hatch's fill direction too, so keep them.
    let retained = match k {
        EntityKind::Hatch(h) => Some((h.angle, h.gradient.as_ref().map(|g| g.angle), std::mem::take(&mut h.pattern_lines))),
        _ => None,
    };
    transform_reading_forward(k, m, size);
    if let (EntityKind::Hatch(h), Some((angle, gradient_angle, pattern_lines))) = (k, retained) {
        h.angle = angle;
        h.pattern_lines = pattern_lines;
        if let (Some(g), Some(angle)) = (&mut h.gradient, gradient_angle) {
            g.angle = angle;
        }
    }
}

/// `k` moved by `m` as MIRROR and grip MIRROR move an object: MTEXT has no backwards or
/// upside-down flags, so a reflection keeps its angle and it reads forward like a TEXT (#1169).
/// A reflected block reference is another matter: its contents turn with it (EXPLODE), so this
/// belongs to the commands and not to `EntityKind::transform`. The reference's own attributes stay
/// readable where that puts them (#4395). TEXT and attribute definitions read forward over their
/// mirror image, or are mirrored when MIRRTEXT is 1 ([`mirror_text`]). `size` is what
/// [`mirror_size`] measured of `k`.
pub(crate) fn transform_reading_forward(k: &mut EntityKind, m: &Mat3, size: Option<&MirrorSize>) {
    if !m.is_mirroring() {
        return k.transform(m);
    }
    match k {
        EntityKind::MText(t) => {
            let angle = t.rotation;
            k.transform(m);
            if let EntityKind::MText(t) = k {
                t.rotation = angle;
                let span = if let Some(MirrorSize::Columns(w)) = size { Some(*w) } else { None };
                keep_mirrored_mtext_box(t, m, span);
            }
        }
        EntityKind::Insert(i) if !i.attribs.is_empty() => {
            let was = i.attribs.clone();
            k.transform(m);
            if let (EntityKind::Insert(i), Some(MirrorSize::Attribs(sizes))) = (k, size) {
                for ((a, was), (by, justified_left)) in i.attribs.iter_mut().zip(&was).zip(sizes) {
                    keep_readable(a, was, m, *by, *justified_left);
                }
            }
        }
        EntityKind::Text(t) => {
            let was = t.clone();
            k.transform(m);
            if let (EntityKind::Text(t), Some(MirrorSize::Text(how))) = (k, size) {
                mirror_text::place(t, &was, m, *how);
            }
        }
        // A multiline definition is drawn as MTEXT, which has no such flags.
        EntityKind::AttDef(a) if a.multiline.is_none() => {
            let was = a.text.clone();
            k.transform(m);
            if let (EntityKind::AttDef(a), Some(MirrorSize::Text(how))) = (k, size) {
                mirror_text::place(&mut a.text, &was, m, *how);
            }
        }
        _ => k.transform(m),
    }
}

/// `e`'s kind as a preview of a reflection draws it: a TEXT as it shows at the view's annotation
/// scale and place (`view`, [`Drawing::anno_draw_in`] for the scale and offset, then
/// [`Drawing::anno_placed`], which resolves a height the text is stored without before scaling it,
/// as the renderer does), which a preview in the current properties would lose; any other object
/// as stored. Pass it to [`mirror_kind`] or [`transform_reading_forward`] with the [`mirror_size`]
/// of `e` itself, which is what the command measures: the reflection moves a position offset with
/// the shared position.
pub(crate) fn previewed_kind(d: &Drawing, e: &Entity, view: Option<f64>) -> EntityKind {
    match e.kind {
        EntityKind::Text(_) => match d.anno_draw_in(e, view) {
            AnnoDraw::Scaled { factor, by } => d.anno_placed(e, factor, by).kind,
            _ => e.kind.clone(),
        },
        _ => e.kind.clone(),
    }
}

/// What a reflection has to know of an object's text as it is laid out.
pub(crate) enum MirrorSize {
    /// The width of an MTEXT's columns ([`mtext_span`]), for [`keep_mirrored_mtext_box`].
    Columns(f64),
    /// [`turned_over_by`] and [`justified_left`] of each attribute of a block reference.
    Attribs(Vec<(f64, bool)>),
    /// How a TEXT or an attribute definition is mirrored.
    Text(TextMirror),
}

/// The [`MirrorSize`] of `e`, for the reflection `m` to be given to [`transform_reading_forward`];
/// `None` for other transforms, and for objects of which only the points are then moved.
pub(crate) fn mirror_size(d: &Drawing, e: &Entity, m: &Mat3) -> Option<MirrorSize> {
    let k = &e.kind;
    match k {
        _ if !m.is_mirroring() => None,
        EntityKind::MText(_) => mtext_span(d, k).map(MirrorSize::Columns),
        EntityKind::Insert(i) if !i.attribs.is_empty() => {
            Some(MirrorSize::Attribs(i.attribs.iter().map(|a| (turned_over_by(d, &a.text), justified_left(d, a))).collect()))
        }
        EntityKind::Text(t) => {
            let how = mirror_text::measure(d, t, &t.value);
            let one_point = mirror_text::second_point(t).is_none();
            // Drawn unturned whatever its stored angle, which under MIRRTEXT 1 may be the copy's.
            let slanted = matches!(how, TextMirror::Reflected) && m.apply_vec(Vec2::new(1.0, 0.0)).y.abs() > 1e-9;
            let turned = e.common.matches_layout_orientation() && (t.rotation != 0.0 || slanted);
            let sized = matches!(how, TextMirror::Readable(..)) && cadcraft_doc::is_annotative(e);
            (!(one_point && (turned || sized))).then_some(MirrorSize::Text(how))
        }
        EntityKind::AttDef(a) if a.multiline.is_none() => Some(MirrorSize::Text(mirror_text::measure(d, &a.text, &a.tag))),
        _ => None,
    }
}

/// The width an MTEXT with columns spans, as it is laid out: dynamic columns make as many columns
/// as the text needs, which the column count does not know. `None` for other objects and for an
/// MTEXT without columns, which spans its defined width.
fn mtext_span(d: &Drawing, k: &EntityKind) -> Option<f64> {
    let EntityKind::MText(t) = k else { return None };
    let columns = t.columns.as_ref()?;
    // The width does not depend on the angle, so lay the text out unturned: its column boxes are
    // then axis-aligned.
    let unturned = MText { rotation: 0.0, ..t.clone() };
    let (lo, hi) = cadcraft_render::layout_mtext_entity(d, &unturned)
        .column_bounds
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| (lo.min(b.min.x), hi.max(b.max.x)));
    Some(if lo <= hi { hi - lo } else { columns.total_width(t.width) })
}

/// The [`mirror_size`] of each object among `hs`, and of the partners `pairs` couples to them
/// (a viewport's boundary, which a malformed file may make a block reference), that a reflection `m`
/// moves, by handle. Read before an edit takes the drawing for writing, for the edit's closure to
/// look up.
fn mirror_sizes(d: &Drawing, hs: &[Handle], pairs: &[(Handle, Handle)], m: &Mat3) -> std::collections::HashMap<Handle, MirrorSize> {
    if !m.is_mirroring() {
        return std::collections::HashMap::new();
    }
    let partners = pairs.iter().flat_map(|(vp, clip)| [*vp, *clip]);
    hs.iter().copied().chain(partners).filter_map(|h| Some((h, mirror_size(d, d.entity(h)?, m)?))).collect()
}

/// The objects among `hs` with a text stored without a height, as they are before an `m` that
/// scales ([`Drawing::ready_to_scale`]), by handle. Read before the edit, like [`mirror_sizes`]:
/// a kept copy of the drawing would make the edit copy its tables, for each of COPY's copies.
fn drawn_kinds(d: &Drawing, hs: &[Handle], m: &Mat3) -> std::collections::HashMap<Handle, EntityKind> {
    let mut out = std::collections::HashMap::new();
    if !Drawing::scales(m) {
        return out;
    }
    for e in hs.iter().filter_map(|h| d.entity(*h)) {
        if matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Insert(_) | EntityKind::MLeader(_)) {
            let mut k = e.kind.clone();
            d.ready_to_scale(&mut k, m);
            if k != e.kind {
                out.insert(e.handle, k);
            }
        }
    }
    out
}

/// After MIRROR's matrix `m` moved `t` and its angle was kept: when the mirror line crosses the
/// text's direction at right angles (a vertical line for horizontal text), move the insertion point
/// across the width of its columns (`span`, else the defined width), so the copy fills the box its
/// mirror image would. A left-attached copy then ends where the mirror image ends instead of running
/// back over the mirror line; the attachment stays.
///
/// The shift is `(dir - m·dir) / 2`, which is `dir`'s component along the mirror line's normal times
/// that normal. A reflection negates a vector along its normal, so mirroring the same line again
/// negates the shift and gives the insertion point back exactly, at any admitted angle. Along `dir`
/// itself the shift would not cancel: it would drift by the width times the angle off perpendicular.
///
/// A line along the text or at any other angle keeps the mirrored insertion point, and so does an
/// MTEXT without a defined width: only the font can measure that width.
fn keep_mirrored_mtext_box(t: &mut MText, m: &Mat3, span: Option<f64>) {
    if !(t.width.is_finite() && t.width > 0.0) {
        return;
    }
    let dir = Vec2::from_angle(t.rotation);
    let mirrored = m.apply_vec(dir);
    if mirrored.normalized().dot(dir) > -1.0 + 1e-9 {
        return;
    }
    let width = span.unwrap_or_else(|| t.columns.as_ref().map_or(t.width, |c| c.total_width(t.width)));
    // Attachment 1-9 runs left, centre, right along each row: the copy's insertion point moves by
    // a whole width for a left or right attachment and stays for a centred one.
    let column = f64::from((t.attach.clamp(1, 9) - 1) % 3);
    let across = (dir - mirrored) * 0.5;
    let shift = across * (width * (column - 1.0));
    t.insert.x += shift.x;
    t.insert.y += shift.y;
}

/// Reflect selected entities with the command policy that retains individual hatch fill directions.
pub(super) fn mirror_entities(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    // MIRROR keeps the source by default, which places copies and is allowed. MIRROR that erases
    // its source moves the objects, so a locked picture's placement is refused here, before any
    // copy is made.
    crate::image_lock::refuse_moved(s, hs, copy)?;
    refuse_ole_frames(s, hs, m, copy)?;
    say_skipped(s, hs);
    let pairs = clip_pairs(s, hs);
    let sizes = mirror_sizes(s.doc()?, hs, &pairs, m);
    edit_entities(s, hs, copy, &pairs, |e| {
        mirror_kind(&mut e.kind, m, sizes.get(&e.handle));
        // The position an annotative object has at one scale only is reflected with the shared
        // one, as grip MIRROR does ([`transform_entities_quiet`]).
        e.common.transform_moves(m);
    })
}

/// Scale `hs` by `f` about `base` in 3D, as AutoCAD 2024's SCALE does: about the base point's XY,
/// and every height of the objects about its Z, their thickness too.
pub(crate) fn scale_entities(s: &mut Session, hs: &[Handle], base: Vec3, f: f64, copy: bool) -> Result<Vec<Handle>> {
    let pairs = clip_pairs(s, hs);
    place_entities(s, hs, &Mat3::scale_about(base.xy(), f), f, (base.z, base.z), copy, &pairs)
}

/// Place the alignment in world Z. The elevation of a polyline or hatch on a tilted OCS runs along
/// its normal, so it cannot follow a change of world heights: such an object is refused unless the
/// alignment leaves every height as it is.
pub(crate) fn align_entities(s: &mut Session, hs: &[Handle], m: &Mat3, f: f64, (from, to): (f64, f64)) -> Result<Vec<Handle>> {
    // An exact identity needs only the plan transform. Subtracting a large reference
    // height and adding it back can lose the entire elevation.
    if f == 1.0 && from == to {
        return transform_entities(s, hs, m, false);
    }
    let pairs = clip_pairs(s, hs);
    // Allow plain roundoff in the points when checking for a tilt.
    let keeps_heights = (f - 1.0).abs() <= 1e-12 && (to - from).abs() <= 1e-9;
    if !keeps_heights {
        let d = s.doc()?;
        for h in expanded_handles(s, hs, false, &pairs) {
            let Some(e) = d.entity(h) else { continue };
            let n = e.common.extrusion;
            if d.space_of(h).is_none() || d.layer(&e.common.layer).is_some_and(|l| l.locked) || (n.x == 0.0 && n.y == 0.0) {
                continue;
            }
            if matches!(e.kind, EntityKind::LwPolyline(_) | EntityKind::Hatch(_)) {
                return Err(crate::EngineError::Other("ALIGN cannot change the height of a tilted polyline or hatch.".into()));
            }
        }
    }
    place_entities(s, hs, m, f, (from, to), false, &pairs)
}

/// Transform `hs` in 3D: `m`, which scales by `f`, seen from above, and every height, the
/// thickness too, by `f`, with the height `from_z` landing at `to_z`.
fn place_entities(
    s: &mut Session,
    hs: &[Handle],
    m: &Mat3,
    f: f64,
    (from_z, to_z): (f64, f64),
    copy: bool,
    pairs: &[(Handle, Handle)],
) -> Result<Vec<Handle>> {
    crate::image_lock::refuse_moved(s, hs, copy)?;
    refuse_ole_frames(s, hs, m, copy)?;
    say_skipped(s, hs);
    let originals = if copy { Some(s.state()?.doc.clone()) } else { None };
    let drawn = drawn_kinds(s.doc()?, hs, m);
    edit_entities(s, hs, copy, pairs, |e| {
        if let Some(k) = drawn.get(&e.handle) {
            e.kind = k.clone();
        }
        e.kind.transform(m);
        e.common.transform_moves(m);
        // The elevation of a polyline or hatch runs along its normal: for one facing down it is the
        // height's negative, so the two heights are negated too.
        let down = e.common.extrusion.z < 0.0 && matches!(e.kind, EntityKind::LwPolyline(_) | EntityKind::Hatch(_));
        let up = if down { -1.0 } else { 1.0 };
        e.kind.place_heights(up * from_z, f, up * to_z);
        e.common.thickness *= f;
        if let Some(d) = &originals {
            crate::assoc::refresh_copy(e, d);
        }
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
    edit: impl Fn(&mut Entity),
) -> Result<Vec<Handle>> {
    // A clipped viewport and its boundary transform together (F15): transforming either
    // carries the other (`pairs`, gathered by the caller before any edit; on a copy, the
    // copied viewport is repointed at the copied boundary below). Stretch passes no
    // pairs and keeps unselected partners where they are.
    let expanded = expanded_handles(s, hs, copy, pairs);
    let hs: &[Handle] = &expanded;
    // Coupling can add a partner the caller did not name (a viewport's boundary entity, whose
    // handle a malformed file may name an IMAGE through). Refuse the whole edit if any object
    // that will actually move is a locked image, before any write.
    crate::image_lock::refuse_moved(s, hs, copy)?;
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
    // The copies are made and checked before any is added: a copy with infinite or undefined
    // numbers (a scaled length, a measurement with DIMLFAC applied) is refused with the drawing
    // untouched, instead of being seen in it until the command ends. The edit runs while the
    // copy still has its original's handle.
    let mut candidates: Vec<(Handle, cadcraft_doc::Space, Entity)> = Vec::new();
    if copy {
        let d = s.doc()?;
        let mut cache = cadcraft_doc::BlockBoundsCache::default();
        for h in hs {
            let Some(sp) = d.space_of(*h) else { continue };
            let Some(e) = d.entity(*h).filter(|e| e.kind.transforms()).map(|e| (**e).clone()) else { continue };
            let mut ne = e;
            crate::cmd::blocks::roomtag::cut(&mut ne);
            edit(&mut ne);
            if !crate::finite::entity_is_finite(d, &ne, &mut cache) {
                return Err(crate::EngineError::Other(crate::finite::too_large(*h)));
            }
            candidates.push((*h, sp, ne));
        }
    }
    let d = s.doc_mut()?;
    let had = d.groups.len();
    let mut out = Vec::new();
    let mut copies = Vec::new();
    for (h, sp, mut ne) in candidates {
        let nh = d.new_handle();
        ne.handle = nh;
        if let Some(st) = d.space_mut(&sp) {
            st.push(ne);
            out.push(nh);
            copies.push((h, nh));
        }
    }
    for h in hs.iter().filter(|_| !copy) {
        if d.space_of(*h).is_none() || d.entity(*h).is_some_and(|e| !e.kind.transforms()) {
            continue;
        }
        let locked = d.entity(*h).and_then(|e| d.layer(&e.common.layer)).is_some_and(|l| l.locked);
        if locked {
            continue;
        }
        d.modify_entity(*h, &edit)?;
        out.push(*h);
    }
    if copy && !copies.is_empty() {
        let map: std::collections::HashMap<Handle, Handle> = copies.iter().copied().collect();
        // A hatch copied together with its boundary follows the copied boundary.
        for (_, h) in &copies {
            let Some(EntityKind::Hatch(mut x)) = d.entity(*h).map(|e| e.kind.clone()) else { continue };
            if crate::cmd::hatch::remap_copied_sources(&mut x, &map) {
                d.modify_entity(*h, |e| e.kind = EntityKind::Hatch(x))?;
            }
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
        let left_out = crate::cmd::groups::replicate_groups_for_copies(d, &copies);
        crate::cmd::blocks::roomtag::relink(d, &copies);
        let picked = read_records(&d.foreign, &copies);
        keep_read_records(d, picked);
        crate::cmd::groups::tell_added(s, had);
        s.groups_left_out = s.groups_left_out.saturating_add(left_out);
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
