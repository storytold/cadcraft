use cadcraft_doc::EntityKind;
use cadcraft_geom::Vec3;

use super::{Entity, Handle, Mat3, Result, Session, Value, Vec2, bad, bool_or, erase_kept, f64_req, json, point_param, point_req, targets};

// ---------------- core operations ----------------

pub(crate) fn transform_entities(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    transform_entities_dz(s, hs, m, 0.0, copy)
}

/// [`transform_entities`] with an additional translation along Z (MOVE/COPY with a Z delta).
/// Every other caller passes 0 and leaves Z untouched.
pub(crate) fn transform_entities_dz(s: &mut Session, hs: &[Handle], m: &Mat3, dz: f64, copy: bool) -> Result<Vec<Handle>> {
    let done = transform_entities_dz_quiet(s, hs, m, dz, copy)?;
    say_skipped(s, hs);
    Ok(done)
}

/// [`transform_entities`] without the command line note about the objects left out, for a caller
/// that makes several copies of the same objects and says it once ([`say_skipped`]).
pub(crate) fn transform_entities_quiet(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    transform_entities_dz_quiet(s, hs, m, 0.0, copy)
}

/// [`transform_entities_quiet`] with a Z delta: the one place a transform is applied.
fn transform_entities_dz_quiet(s: &mut Session, hs: &[Handle], m: &Mat3, dz: f64, copy: bool) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    edit_entities(s, hs, copy, |e| {
        let kdz = entity_dz(e, dz);
        e.kind.transform_dz(m, kdz);
        e.common.transform_moves(m);
    })
}

/// The Z delta for `e`: an `LwPolyline`'s or a `Hatch`'s elevation is stored in its OCS, so a
/// mirrored plan object (extrusion pointing down) moves the other way in world Z.
fn entity_dz(e: &Entity, dz: f64) -> f64 {
    let n = e.common.extrusion;
    let mirrored_plan = n.x.abs() < 1e-9 && n.y.abs() < 1e-9 && n.z < 0.0;
    if mirrored_plan && matches!(e.kind, EntityKind::LwPolyline(_) | EntityKind::Hatch(_)) { -dz } else { dz }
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

/// Reflect selected entities with the command policy that retains individual hatch fill directions.
pub(super) fn mirror_entities(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Vec<Handle>> {
    refuse_ole_frames(s, hs, m, copy)?;
    say_skipped(s, hs);
    edit_entities(s, hs, copy, |e| mirror_kind(&mut e.kind, m))
}

/// Scale `hs` by `f` about `base` in 3D, as AutoCAD 2024's SCALE does: about the base point's XY,
/// and every height of the objects about its Z, their thickness too.
pub(crate) fn scale_entities(s: &mut Session, hs: &[Handle], base: Vec3, f: f64, copy: bool) -> Result<Vec<Handle>> {
    let m = Mat3::scale_about(base.xy(), f);
    refuse_ole_frames(s, hs, &m, copy)?;
    say_skipped(s, hs);
    edit_entities(s, hs, copy, |e| {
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
fn edit_entities(s: &mut Session, hs: &[Handle], copy: bool, edit: impl Fn(&mut Entity)) -> Result<Vec<Handle>> {
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    let mut copies = Vec::new();
    for h in hs {
        let Some(sp) = d.space_of(*h) else { continue };
        if d.entity(*h).is_some_and(|e| !e.kind.transforms()) {
            continue;
        }
        if copy {
            let Some(e) = d.entity(*h).map(|e| (**e).clone()) else { continue };
            let nh = d.new_handle();
            let mut ne = Entity { handle: nh, ..e };
            edit(&mut ne);
            if let Some(st) = d.space_mut(&sp) {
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
        crate::cmd::groups::replicate_groups_for_copies(d, &copies);
    }
    Ok(out)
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

/// A point param's Z offset: the optional third array element (or `z` field), else 0.
fn dz_of(cmd: &str, v: &Value) -> Result<f64> {
    let z = match v {
        Value::Array(a) => match a.get(2) {
            None | Some(Value::Null) => 0.0,
            Some(z) => z.as_f64().ok_or_else(|| bad(cmd, "`delta` [dx, dy, dz] needs numbers"))?,
        },
        Value::Object(_) => match v.get("z") {
            None | Some(Value::Null) => 0.0,
            Some(z) => z.as_f64().ok_or_else(|| bad(cmd, "`delta` z needs a number"))?,
        },
        _ => 0.0,
    };
    if z.is_finite() { Ok(z) } else { Err(bad(cmd, "the Z offset must be finite")) }
}

/// MOVE/COPY displacement with an optional Z: `delta[2]`, or `to[2] - from[2]`. Z comes from the
/// same source as XY, so a null or invalid `delta` takes both from `from`/`to`.
fn delta3_of(cmd: &str, p: &Value) -> Result<(Vec2, f64)> {
    let d = delta_of(cmd, p)?;
    let dz = if point_param(p, "delta").is_some() {
        dz_of(cmd, p.get("delta").unwrap_or(&Value::Null))?
    } else {
        dz_of(cmd, p.get("to").unwrap_or(&Value::Null))? - dz_of(cmd, p.get("from").unwrap_or(&Value::Null))?
    };
    Ok((d, dz))
}

pub(super) fn run_move(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let (d, dz) = delta3_of("move", p)?;
    let moved = transform_entities_dz(s, &hs, &Mat3::translate(d), dz, false)?;
    Ok(json!({ "moved": moved.len(), "skipped": skipped_json(s, &hs) }))
}

pub(super) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let (d, dz) = delta3_of("copy", p)?;
    let n = match p.get("count") {
        None => 1,
        Some(v) => v.as_u64().filter(|n| (1..=10_000).contains(n)).ok_or_else(|| bad("copy", "`count` must be an integer from 1 to 10000"))?,
    };
    say_skipped(s, &hs);
    let mut out = Vec::new();
    for k in 1..=n {
        out.extend(transform_entities_dz_quiet(s, &hs, &Mat3::translate(d * k as f64), dz * k as f64, true)?.into_iter().map(|h| h.hex()));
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
