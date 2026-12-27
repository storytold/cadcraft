//! `grip.*` commands: the undoable, scriptable form of grip editing (see `crate::grips`).

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};
use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde_json::{Value, json};

use super::curves;
use super::{CommandSpec, bad, bool_or, point_param, point_req, str_param, targets};

use crate::grips::{GripAction, GripMode, grip_action, grip_action_hint, mode_matrix, shown_grips, shown_own_grips, stretch_shown};
use crate::{EngineError, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("grip.move", "Grip Stretch", run_grip_move).params(
            "{handle?, handles?, index, to} (stretch the grip) | {handles?, index, baseHandle?, to, mode: \"move\", copy?} (move about the grip)",
        ),
        CommandSpec::new("grip.stretch", "Grip Stretch", run_grip_stretch).params(
            "{handle?, handles?, index, to} | {grips: [[handle, index], ...] (several hot grips), delta | to (+ base?), handles?, copy?}",
        ),
        CommandSpec::new("grip.rotate", "Grip Rotate", run_grip_rotate).params("{handles?, base | baseHandle+index, angle (degrees) | to, copy?}"),
        CommandSpec::new("grip.scale", "Grip Scale", run_grip_scale).params("{handles?, base | baseHandle+index, factor | to, copy?}"),
        CommandSpec::new("grip.mirror", "Grip Mirror", run_grip_mirror)
            .params("{handles?, base | baseHandle+index, to (second mirror point), copy?}"),
        CommandSpec::new("grip.option", "Grip Option", run_grip_option).params(
            "{handle, index, option: addVertex|removeVertex|toArc|toLine|lengthen|radius, to? (point), value? (lengthen: length change; radius)}",
        ),
        CommandSpec::new("grip", "Grip Edit", run_grip)
            .params("interactive: select grips, then the grip modes with [Base point/Copy/Undo/Reference/eXit]; JSON: use grip.stretch/move/rotate/scale/mirror")
            .interactive(super::griphot::factory),
    ]
}

fn index_param(cmd: &str, p: &Value) -> Result<usize> {
    let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`index` (grip number) is required"))?;
    usize::try_from(i).map_err(|_| bad(cmd, "index out of range"))
}

fn stretch(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let h = curves::handle_param(p, "handle")
        .or_else(|| targets(s, p).ok().and_then(|t| t.first().copied()))
        .ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let i = index_param(cmd, p)?;
    let to = point_req(cmd, p, "to")?;
    if curves::is_locked(s, h) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let e = curves::entity(s, h)?;
    let view = s.anno_view();
    let doc = s.doc()?;
    let ne = stretch_shown(doc, &e, i, to, view).ok_or_else(|| bad(cmd, "no such grip, or the result would be degenerate"))?;
    let mut edits = vec![(h, ne)];
    // The other `handles` with a grip on the same point stretch with it (connected objects stay
    // connected); locked ones and edits that would be degenerate are left alone.
    let from = shown_grips(doc, &e, view).get(i).copied().unwrap_or(to);
    let tol = 1e-9 * (1.0 + from.len());
    for o in targets(s, p)? {
        if o == h || edits.iter().any(|(x, _)| *x == o) || curves::is_locked(s, o) {
            continue;
        }
        let Some(oe) = curves::entity(s, o).ok().filter(|e| !crate::image_lock::is_locked(e)) else { continue };
        if let Some(j) = shown_own_grips(doc, &oe, view).iter().position(|g| g.near(from, tol))
            && let Some(ne) = stretch_shown(doc, &oe, j, to, view)
        {
            edits.push((o, ne));
        }
    }
    // A grip stretch that would translate a locked image refuses the whole edit, before any
    // object changes.
    crate::image_lock::refuse_entities(s, edits.iter().map(|(h, _)| *h), false)?;
    let d = s.doc_mut()?;
    for (o, ne) in &mut edits {
        let (k, moves) = (&mut ne.kind, &ne.common.anno_moves);
        // A dimension's text moved by its grip: with DIMTMOVE 0 the dimension line follows.
        if let cadcraft_doc::EntityKind::Dimension(dm) = k
            && let Some(cadcraft_doc::EntityKind::Dimension(old)) = d.entity(*o).map(|e| &e.kind)
            && dm.text_mid != old.text_mid
        {
            let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
            st.follow_text(dm, d.header.f64("DIMSCALE", 1.0));
        }
        d.modify_entity(*o, |e| {
            e.kind = k.clone();
            e.common.anno_moves = moves.clone();
            e.common.arc_continuation = ne.common.arc_continuation;
        })?;
    }
    Ok(json!({ "handle": h.hex(), "handles": edits.iter().map(|(o, _)| o.hex()).collect::<Vec<_>>() }))
}

/// Z coordinate of grip `index` on `kind` (matching `EntityKind::grips()` order), when the
/// entity stores a 3D position for that grip.
fn grip_z(kind: &EntityKind, index: usize) -> Option<f64> {
    let text_z = |t: &cadcraft_doc::Text| match (t.halign, t.valign) {
        (cadcraft_doc::HAlign::Left, cadcraft_doc::VAlign::Baseline) | (cadcraft_doc::HAlign::Aligned | cadcraft_doc::HAlign::Fit, _) => t.insert.z,
        _ => t.align_pt.unwrap_or(t.insert).z,
    };
    let z = match kind {
        EntityKind::Line(l) => match index {
            0 => Some(l.a.z),
            1 => Some((l.a.z + l.b.z) * 0.5),
            2 => Some(l.b.z),
            _ => None,
        },
        EntityKind::Point(p) => (index == 0).then_some(p.p.z),
        EntityKind::Circle(c) => (index < 5).then_some(c.center.z),
        EntityKind::Arc(a) => (index < 4).then_some(a.center.z),
        EntityKind::Ellipse(e) => (index < 5).then_some(e.center.z),
        EntityKind::LwPolyline(p) => (index < kind.grips().len()).then_some(p.elevation),
        EntityKind::Polyline3d(p) => p.points.get(index).map(|q| q.z),
        EntityKind::Helix(h) => match index {
            0 => Some(h.center.z),
            1 => Some(h.start_point().z),
            2 => Some(h.end_point().z),
            _ => None,
        },
        EntityKind::Ray(r) | EntityKind::XLine(r) => match index {
            0 => Some(r.base.z),
            1 => Some(r.base.z + r.dir.z),
            _ => None,
        },
        EntityKind::Text(t) => (index == 0).then(|| text_z(t)),
        EntityKind::MText(t) => (index == 0).then_some(t.insert.z),
        EntityKind::AttDef(a) => (index == 0).then(|| text_z(&a.text)),
        EntityKind::Insert(i) => {
            if index == 0 {
                Some(i.insert.z)
            } else {
                i.grip_attribs().nth(index - 1).map(|(_, a)| text_z(&a.text))
            }
        }
        EntityKind::Dimension(d) => match index {
            0 => Some(d.p13.z),
            1 => Some(d.p14.z),
            2 => Some(d.defpt.z),
            3 => Some(d.text_mid.z),
            _ => None,
        },
        EntityKind::MLine(m) => m.vertices.get(index).map(|v| v.p.z),
        EntityKind::Leader(l) => l.vertices.get(index).map(|v| v.z),
        EntityKind::MLeader(m) => m.leaders.iter().flatten().map(|v| v.z).chain(std::iter::once(m.landing.z)).nth(index),
        EntityKind::Hatch(h) => (index == 0).then_some(h.elevation),
        EntityKind::Solid(s) | EntityKind::Trace(s) => s.corners.get(index).map(|c| c.z),
        EntityKind::Face3d(f) => f.corners.get(index).map(|c| c.z),
        EntityKind::PolyfaceMesh(m) => m.vertices.get(index).map(|v| v.z),
        EntityKind::Viewport(v) => (index < 4).then_some(v.center.z),
        EntityKind::Image(i) => (index == 0).then_some(i.insert.z),
        EntityKind::Table(t) => (index < kind.grips().len()).then_some(t.insert.z),
        EntityKind::Tolerance(t) => (index == 0).then_some(t.insert.z),
        EntityKind::Spline(_) | EntityKind::Region(_) | EntityKind::Wipeout(_) | EntityKind::Unknown(_) => None,
    };
    z.filter(|v| v.is_finite())
}

/// Base point: `base`, or grip `index` of `baseHandle` (default: the first target).
fn base_point(s: &Session, cmd: &str, p: &Value, hs: &[Handle]) -> Result<Vec2> {
    if let Some(b) = point_param(p, "base") {
        return Ok(b);
    }
    let h = curves::handle_param(p, "baseHandle")
        .or_else(|| hs.first().copied())
        .ok_or_else(|| bad(cmd, "`base` or `baseHandle` + `index` is required"))?;
    let i = index_param(cmd, p)?;
    let g = shown_grips(s.doc()?, &curves::entity(s, h)?, s.anno_view());
    g.get(i).copied().ok_or_else(|| bad(cmd, "no such grip"))
}

/// The displayed grip's planar point and its world height, when the entity has one.
pub(super) fn shown_grip_location(d: &Drawing, e: &Entity, index: usize, view: Option<f64>) -> Option<(Vec2, Option<f64>)> {
    let kind = d.anno_shown_in(e, view);
    let Some(point) = kind.grips().get(index).copied() else {
        // A clipped reference's boundary vertex: it lies on the reference's plane.
        let EntityKind::Insert(i) = &e.kind else { return None };
        return Some((shown_grips(d, e, view).get(index).copied()?, Some(i.insert.z)));
    };
    // The elevation of a polyline or hatch runs along its normal: negated for one facing down.
    let down = e.common.extrusion.z < 0.0 && matches!(kind, EntityKind::LwPolyline(_) | EntityKind::Hatch(_));
    Some((point, grip_z(&kind, index).map(|z| if down { -z } else { z })))
}

/// 3D base point for SCALE: explicit `base` (with optional Z or ELEVATION), or the selected grip's
/// full 3D position so the grip stays stationary in all three coordinates.
fn base_point_3d(s: &Session, cmd: &str, p: &Value, hs: &[Handle]) -> Result<Vec3> {
    if let Some(b) = point_param(p, "base") {
        return match p.get("base").and_then(|v| v.get(2)) {
            Some(z) => z.as_f64().filter(|v| v.is_finite()).map(|z| Vec3::new(b.x, b.y, z)).ok_or_else(|| bad(cmd, "`base` Z must be a number")),
            None => Ok(super::modify::at_elevation(s, b)),
        };
    }
    let h = curves::handle_param(p, "baseHandle")
        .or_else(|| hs.first().copied())
        .ok_or_else(|| bad(cmd, "`base` or `baseHandle` + `index` is required"))?;
    let i = index_param(cmd, p)?;
    let e = curves::entity(s, h)?;
    let (g, z) = shown_grip_location(s.doc()?, &e, i, s.anno_view()).ok_or_else(|| bad(cmd, "no such grip"))?;
    Ok(match z {
        Some(z) => Vec3::new(g.x, g.y, z),
        None => super::modify::at_elevation(s, g),
    })
}

fn apply(s: &mut Session, hs: &[Handle], m: &Mat3, copy: bool) -> Result<Value> {
    let r = super::modify::transform_entities(s, hs, m, copy)?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

fn run_grip_stretch(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("grips").is_none() {
        return stretch(s, "grip.stretch", p);
    }
    let cmd = "grip.stretch";
    let list = p.get("grips").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`grips` must be an array of [handle, index] pairs"))?;
    let mut hot = Vec::new();
    for g in list.iter().take(MAX_GRIPS) {
        let pair = || -> Option<(Handle, usize)> {
            let h = curves::handle_value(g.get(0)?)?;
            Some((h, usize::try_from(g.get(1)?.as_u64()?).ok()?))
        };
        hot.push(pair().ok_or_else(|| bad(cmd, format!("`grips`: {g} is not a [handle, index] pair")))?);
    }
    let &(h0, i0) = hot.first().ok_or_else(|| bad(cmd, "`grips` is empty"))?;
    let delta = match point_param(p, "delta") {
        Some(d) => d,
        None => {
            let base = match point_param(p, "base") {
                Some(b) => b,
                None => shown_grips(s.doc()?, &curves::entity(s, h0)?, s.anno_view()).get(i0).copied().ok_or_else(|| bad(cmd, "no such grip"))?,
            };
            point_req(cmd, p, "to")? - base
        }
    };
    let others = if p.get("handles").is_some() { targets(s, p)? } else { s.selection() };
    let hs = stretch_grips(s, &hot, &others, delta, bool_or(p, "copy", false))?;
    if hs.is_empty() {
        return Err(bad(cmd, "no grip could be stretched (locked, missing, or the result would be degenerate)"));
    }
    Ok(json!({ "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

/// A multifunctional grip option (polyline Add/Remove Vertex, Convert to Arc/Line; line and arc
/// Lengthen; arc Radius), as the grip menu runs it.
fn run_grip_option(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "grip.option";
    let h = curves::handle_param(p, "handle").ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let i = index_param(cmd, p)?;
    let action: GripAction = p
        .get("option")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .ok_or_else(|| bad(cmd, "`option` must be addVertex, removeVertex, toArc, toLine, lengthen or radius"))?;
    if curves::is_locked(s, h) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let e = curves::entity(s, h)?;
    let value = p.get("value").and_then(Value::as_f64);
    let to = point_param(p, "to");
    let k = grip_action(&e.kind, i, action, to, value).ok_or_else(|| {
        let hint = grip_action_hint(&e.kind, i, action, to, value);
        bad(cmd, hint.unwrap_or("that option doesn't apply to this grip, or the result would be degenerate"))
    })?;
    s.doc_mut()?.modify_entity(h, |e| e.kind = k)?;
    Ok(json!({ "handle": h.hex() }))
}

fn run_grip(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(bad("grip", "GRIP is interactive; use grip.stretch, grip.move, grip.rotate, grip.scale or grip.mirror"))
}

/// At most this many grips or objects take part in one multi-grip stretch.
const MAX_GRIPS: usize = 1000;

/// The objects as they'd be after moving the grips `hot` by `delta`, with the grips of `others`
/// that sit on a hot grip's point (connected objects stay connected). In-place edits skip
/// passive image locks. Copy mode can place a copy of a locked image at the new position.
pub(super) fn stretched(s: &Session, hot: &[(Handle, usize)], others: &[Handle], delta: Vec2, copy: bool) -> Vec<(Handle, Entity)> {
    let Ok(d) = s.doc() else { return Vec::new() };
    let view = s.anno_view();
    // Every grip to move, per object, with its target point.
    let mut moves: Vec<(Handle, Vec<(usize, Vec2)>)> = Vec::new();
    let mut add = |h: Handle, i: usize, to: Vec2| match moves.iter_mut().find(|(x, _)| *x == h) {
        Some((_, v)) => {
            if !v.iter().any(|(j, _)| *j == i) {
                v.push((i, to));
            }
        }
        None => moves.push((h, vec![(i, to)])),
    };
    for &(h, i) in hot.iter().take(MAX_GRIPS) {
        let Some(from) = d.entity(h).and_then(|e| shown_grips(d, e, view).get(i).copied()) else { continue };
        add(h, i, from + delta);
        let tol = 1e-9 * (1.0 + from.len());
        for &o in others.iter().take(MAX_GRIPS) {
            if o == h {
                continue;
            }
            if let Some(j) = d
                .entity(o)
                .filter(|e| copy || !crate::image_lock::is_locked(e))
                .and_then(|e| shown_own_grips(d, e, view).iter().position(|g| g.near(from, tol)))
            {
                add(o, j, from + delta);
            }
        }
    }
    let mut out = Vec::new();
    for (h, mv) in moves {
        if curves::is_locked(s, h) {
            continue;
        }
        let Some(e) = d.entity(h) else { continue };
        let mut ne = (**e).clone();
        let mut changed = false;
        // A clipped reference's boundary grips come after its own: they move together, against the
        // boundary as it is. The targets are where the grips end up, so a reference moved in the same edit keeps them.
        let own = e.kind.grips().len();
        let (boundary, mv): (Vec<_>, Vec<_>) = mv.into_iter().partition(|(i, _)| *i >= own && matches!(e.kind, cadcraft_doc::EntityKind::Insert(_)));
        if let EntityKind::Arc(arc) = &e.kind
            && mv.len() > 1
        {
            // Every hot grip moves by the same delta. Moving the centre already moves all
            // three points, so fitting an endpoint first would apply the delta twice.
            if let Some(&(_, to)) = mv.iter().find(|(i, _)| *i == 3) {
                if let Some(moved) = stretch_shown(d, e, 3, to, view) {
                    out.push((h, moved));
                }
            } else if let Some(kind) = crate::grips::stretch_arc(arc, &mv, &mut ne.common.arc_continuation.clockwise) {
                ne.kind = kind;
                out.push((h, ne));
            }
            continue;
        }
        for (i, to) in mv {
            if let Some(n) = stretch_shown(d, &ne, i, to, view) {
                ne = n;
                changed = true;
            }
        }
        if !boundary.is_empty()
            && let Some(n) = crate::grips::stretch_boundary_grips(d, &ne, &boundary.iter().map(|(i, to)| (i - own, *to)).collect::<Vec<_>>())
        {
            ne = n;
            changed = true;
        }
        if changed {
            out.push((h, ne));
        }
    }
    out
}

/// Stretch the grips `hot` by `delta` (see [`stretched`]). With `copy` the stretched objects are
/// added as copies and the originals stay. Returns the edited (or new) objects.
pub(super) fn stretch_grips(s: &mut Session, hot: &[(Handle, usize)], others: &[Handle], delta: Vec2, copy: bool) -> Result<Vec<Handle>> {
    let edits = stretched(s, hot, others, delta, copy);
    crate::image_lock::refuse_entities(s, edits.iter().map(|(h, _)| *h), copy)?;
    // A copy is added to the drawing the command goes on in, so it is checked first, as in
    // `edit_entities`: a copy with infinite or undefined numbers is refused, the drawing untouched.
    if copy {
        let d = s.doc()?;
        if let Some((h, _)) = edits.iter().find(|(_, ne)| !crate::finite::entity_is_finite(d, ne)) {
            return Err(crate::EngineError::Other(crate::finite::too_large(*h)));
        }
    }
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    let mut copies = Vec::new();
    for (h, mut ne) in edits {
        if copy {
            let Some(sp) = d.space_of(h) else { continue };
            crate::assoc::refresh_copy(&mut ne, d);
            let nh = d.new_handle();
            if let Some(st) = d.space_mut(&sp) {
                super::blocks::roomtag::cut(&mut ne);
                st.push(Entity { handle: nh, ..ne });
                copies.push((h, nh));
                out.push(nh);
            }
        } else {
            d.modify_entity(h, |e| {
                e.kind = ne.kind;
                e.common.anno_moves = ne.common.anno_moves;
                e.common.arc_continuation = ne.common.arc_continuation;
            })?;
            out.push(h);
        }
    }
    super::blocks::roomtag::relink(d, &copies);
    Ok(out)
}

fn run_grip_move(s: &mut Session, p: &Value) -> Result<Value> {
    let mode_move = str_param(p, "mode").is_some_and(|m| m.eq_ignore_ascii_case("move")) || (p.get("index").is_none() && p.get("base").is_some());
    if !mode_move {
        return stretch(s, "grip.move", p);
    }
    let hs = targets(s, p)?;
    let base = base_point(s, "grip.move", p, &hs)?;
    let to = point_req("grip.move", p, "to")?;
    let m = mode_matrix(GripMode::Move, base, to).unwrap_or(Mat3::IDENTITY);
    apply(s, &hs, &m, bool_or(p, "copy", false))
}

fn run_grip_rotate(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let base = base_point(s, "grip.rotate", p, &hs)?;
    let m = match p.get("angle").and_then(Value::as_f64).filter(|a| a.is_finite()) {
        Some(a) => Mat3::rotate_about(base, a.to_radians()),
        None => mode_matrix(GripMode::Rotate, base, point_req("grip.rotate", p, "to")?).ok_or_else(|| bad("grip.rotate", "invalid point"))?,
    };
    apply(s, &hs, &m, bool_or(p, "copy", false))
}

fn run_grip_scale(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    // Why: Selected grip is the SCALE base point and must remain stationary in all three coordinates.
    let base = base_point_3d(s, "grip.scale", p, &hs)?;
    let f = match p.get("factor").and_then(Value::as_f64).filter(|a| a.is_finite()) {
        Some(f) if f > 1e-12 => f,
        Some(_) => return Err(bad("grip.scale", "factor must be positive")),
        None => {
            let f = base.xy().dist(point_req("grip.scale", p, "to")?);
            if f.is_finite() && f > 1e-12 { f } else { return Err(bad("grip.scale", "scale factor would be zero")) }
        }
    };
    let r = super::modify::scale_entities(s, &hs, base, f, bool_or(p, "copy", false))?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

fn run_grip_mirror(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let base = base_point(s, "grip.mirror", p, &hs)?;
    let to = point_req("grip.mirror", p, "to")?;
    let m = mode_matrix(GripMode::Mirror, base, to).ok_or_else(|| bad("grip.mirror", "the mirror line needs two distinct points"))?;
    apply(s, &hs, &m, bool_or(p, "copy", false))
}
