//! `grip.*` commands: the undoable, scriptable form of grip editing (see `crate::grips`).

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};
use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde_json::{Value, json};

use super::curves;
use super::{CommandSpec, bad, bool_or, point_param, point_req, str_param, targets};

use crate::grips::{
    GripAction, GripMode, grip_action, grip_action_hint, grip_after, mleader_landing_grip, mode_matrix, orient_shown_mleader, polyline_reach,
    shown_grips, shown_own_grips, stretch_next, stretch_shown, stretch_shown_raw,
};
use crate::{EngineError, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("grip.move", "Grip Stretch", run_grip_move).params(
            "{handle?, handles?, index, to} (stretch the grip) | {handles?, index, baseHandle?, to, mode: \"move\", copy?} (move about the grip)",
        ),
        CommandSpec::new("grip.stretch", "Grip Stretch", run_grip_stretch).params(
            "{handle?, handles?, index, to} | {grips: [[handle, index], ...] (several hot grips), delta | to (+ base?), handles?, copy?}; \
             grips 0 to 3 of a picture (IMAGE, OLE2FRAME) are its corners and resize it in proportion, grip 4 is its centre and moves it",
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
    let mut ne = stretch_shown_raw(doc, &e, i, to, view).ok_or_else(|| bad(cmd, "no such grip, or the result would be degenerate"))?;
    let mut flipped = std::collections::HashSet::new();
    let did_flip = orient_shown_mleader(doc, &e, &mut ne, view);
    if did_flip {
        flipped.insert(h);
    }
    // A picture resizes in proportion, and a flipped multileader moves its landing across its text:
    // connected objects go where that grip really ended up, so they stay on it.
    let to = if e.kind.is_picture() || (did_flip && mleader_landing_grip(&e.kind) == Some(i)) {
        grip_after(doc, &e, &ne, i, view).unwrap_or(to)
    } else {
        to
    };
    let mut edits = vec![(h, ne)];
    // The other `handles` with a grip on the same point stretch with it (connected objects stay
    // connected); locked ones and edits that would be degenerate are left alone.
    let from = shown_grips(doc, &e, view).get(i).copied().unwrap_or(to);
    let tol = 1e-9 * (1.0 + from.len());
    let target_handles = targets(s, p)?;
    for &o in &target_handles {
        if o == h || edits.iter().any(|(x, _)| *x == o) || curves::is_locked(s, o) {
            continue;
        }
        let Some(oe) = curves::entity(s, o).ok().filter(|e| !crate::image_lock::is_locked(e)) else { continue };
        if let Some(j) = shown_own_grips(doc, &oe, view).iter().position(|g| g.near(from, tol)) {
            // A connected picture that cannot follow the corner stays where it is: the person is editing this
            // object, and a picture that keeps its shape can follow only along its diagonal.
            if let Some(mut ne) = stretch_shown_raw(doc, &oe, j, to, view)
                && lands_on(doc, &oe, &ne, j, to, view)
            {
                if orient_shown_mleader(doc, &oe, &mut ne, view) {
                    flipped.insert(o);
                }
                edits.push((o, ne));
            }
        }
    }
    if !flipped.is_empty() {
        let mut candidates = target_handles;
        candidates.push(h);
        follow_flipped_mleaders(s, doc, &mut edits, (&flipped, &[h], &candidates), (false, view));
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
        // The corners and the centre, from the picture's own axes (they can slope in Z).
        EntityKind::Image(i) => {
            let (fx, fy) = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.5, 0.5)].get(index).copied()?;
            Some(i.insert.z + i.u.z * i.size.x * fx + i.v.z * i.size.y * fy)
        }
        // An OLE frame is flat: its corner groups 30 and 31 hold its Z.
        EntityKind::Unknown(u) if kind.is_picture() => (index < 5).then(|| cadcraft_doc::ole_frame_z(&u.tags)),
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

/// The grip of a picture that moves it: the four corners come first.
const PICTURE_CENTRE: usize = 4;

/// At most this many grips or objects take part in one multi-grip stretch.
const MAX_GRIPS: usize = 1000;

/// Whether grip `j` of `new` (a stretched `old`) sits on `to`. Only a picture can miss: it resizes in proportion,
/// so its corner lands on the diagonal, which is not where a connected object's corner was sent.
fn lands_on(d: &Drawing, old: &Entity, new: &Entity, j: usize, to: Vec2, view: Option<f64>) -> bool {
    if !old.kind.is_picture() {
        return true;
    }
    shown_grips(d, new, view).get(j).is_some_and(|g| g.near(to, 1e-9 * (1.0 + to.len())))
}

/// A grip of an object and the point it must end on.
type Target = (Handle, usize, Vec2);

/// How many grips of the object, the dragged one included, go along by `delta` when `target`'s grip is dragged by it:
/// all of them for a line's middle, three for the middle of a polyline's segment, one for a vertex.
fn carried_along(d: &Drawing, &(h, j, _): &Target, delta: Vec2, view: Option<f64>) -> usize {
    let Some(e) = d.entity(h).filter(|e| !e.kind.is_picture()) else { return 0 };
    // Told from the shape alone: a drag that takes the length from a segment takes its middle grip away as well, and a
    // multileader's landing grip moves its content while orienting the landing can move that grip off `delta`.
    if let EntityKind::LwPolyline(p) = &e.kind {
        return polyline_reach(p, j);
    }
    if let EntityKind::MLeader(m) = &e.kind {
        let landing = m.leaders.iter().map(Vec::len).sum::<usize>();
        return match j.cmp(&landing) {
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => 2,
            std::cmp::Ordering::Greater => 0,
        };
    }
    let old = shown_grips(d, e, view);
    let Some(new) = old.get(j).and_then(|g| stretch_shown(d, e, j, *g + delta, view)) else { return 0 };
    let new = shown_grips(d, &new, view);
    old.iter().zip(&new).filter(|(a, b)| b.near(**a + delta, 1e-9 * (1.0 + b.len()))).count()
}

/// `targets` with those first whose grip takes the most of its object along: done after a grip that shapes the object,
/// they would carry that one off its point. Equals keep their order, and so do a picture's grips: a picture that ends
/// up off one of its points stays where it was.
fn broad_first(d: &Drawing, mut targets: Vec<Target>, delta: Vec2, view: Option<f64>) -> Vec<Target> {
    let mut per_object: std::collections::HashMap<Handle, usize> = std::collections::HashMap::new();
    for t in &targets {
        *per_object.entry(t.0).or_default() += 1;
    }
    // The order matters within an object only: one with a single target is not measured.
    targets
        .sort_by_cached_key(|t| std::cmp::Reverse(if per_object.get(&t.0).is_some_and(|n| *n > 1) { carried_along(d, t, delta, view) } else { 0 }));
    targets
}

/// `e`, an object that is not a picture, with its grips `moves` where they are sent, the broad moves first, then those
/// the pictures decided (`followed`). Returns the edited entity and whether a multileader's landing flipped, or `None`
/// when it refuses all of them.
fn reshaped(d: &Drawing, e: &Entity, moves: Vec<Target>, followed: Vec<Target>, (delta, view): (Vec2, Option<f64>)) -> Option<(Entity, bool)> {
    let mut moves = broad_first(d, moves, delta, view);
    moves.extend(broad_first(d, followed, delta, view));
    // The middle of a polyline's arc is shaped between the ends as they finally are, so also after the followed ones.
    if let EntityKind::LwPolyline(p) = &e.kind {
        moves.sort_by_cached_key(|t| polyline_reach(p, t.1) == 0);
    }
    let mut out = None;
    for (_, j, to) in moves {
        if let Some(n) = stretch_next(d, e, out.as_ref().unwrap_or(e), j, to, view) {
            out = Some(n);
        }
    }
    let mut flipped = false;
    if let Some(n) = &mut out {
        flipped = orient_shown_mleader(d, e, n, view);
    }
    out.map(|n| (n, flipped))
}

fn set_flipped(flipped: &mut std::collections::HashSet<Handle>, h: Handle, did_flip: bool) {
    if did_flip {
        flipped.insert(h);
    } else {
        flipped.remove(&h);
    }
}

/// Redo the edits in `out` of the dragged objects that `connected` moves too: the connected grips and the object's own
/// hot grips `sent`, then those the pictures decided (`followed`). So each hot grip ends where it was sent. The grips
/// used are taken out of `connected`.
fn redo_dragged(
    d: &Drawing,
    out: &mut Vec<(Handle, Entity)>,
    connected: &mut Vec<Target>,
    flipped: &mut std::collections::HashSet<Handle>,
    (sent, followed): (Vec<Vec<Target>>, &[Target]),
    by: (Vec2, Option<f64>),
) {
    let mut pulled: std::collections::HashMap<Handle, Vec<Target>> = std::collections::HashMap::new();
    for t in connected.iter() {
        pulled.entry(t.0).or_default().push(*t);
    }
    let mut done = std::collections::HashSet::new();
    for own in sent {
        let Some(&(h, ..)) = own.first() else { continue };
        let (Some(mut moves), Some(e)) = (pulled.remove(&h), d.entity(h)) else { continue };
        moves.extend(own);
        done.insert(h);
        let followed = followed.iter().copied().filter(|t| t.0 == h).collect();
        let Some((ne, did_flip)) = reshaped(d, e, moves, followed, by) else { continue };
        set_flipped(flipped, h, did_flip);
        match out.iter_mut().find(|(x, _)| *x == h) {
            Some((_, e)) => *e = ne,
            None => out.push((h, ne)),
        }
    }
    connected.retain(|(h, ..)| !done.contains(h));
}

/// Move the hot grips `rest` that share a point with one of the hot grips `pictures` to where the picture's grip landed
/// in `out`, the objects edited so far: the picture decides. `sent` are the hot grips each object was edited with.
/// Returns the grips moved this way.
fn follow_pictures(
    s: &Session,
    out: &mut [(Handle, Entity)],
    flipped: &mut std::collections::HashSet<Handle>,
    (pictures, rest): (&[(Handle, usize)], &[(Handle, usize)]),
    sent: &[Vec<Target>],
    delta: Vec2,
) -> Vec<Target> {
    let Ok(d) = s.doc() else { return Vec::new() };
    let view = s.anno_view();
    let rest: Vec<Target> = rest.iter().filter_map(|&(o, j)| Some((o, j, *shown_own_grips(d, d.entity(o)?, view).get(j)?))).collect();
    let mut targets: Vec<Target> = Vec::new();
    // The first picture at a grip decides, also one that landed where the drag says: another picture can still take the
    // object along by another grip.
    let mut decided = std::collections::HashSet::new();
    for &(h, i) in pictures {
        let Some(from) = d.entity(h).and_then(|e| shown_grips(d, e, view).get(i).copied()) else { continue };
        let Some(to) = out.iter().find(|(x, _)| *x == h).and_then(|(_, n)| shown_grips(d, n, view).get(i).copied()) else { continue };
        let tol = 1e-9 * (1.0 + from.len());
        for &(o, j, at) in &rest {
            if at.near(from, tol) && decided.insert((o, j)) {
                targets.push((o, j, to));
            }
        }
    }
    // Only an object the drag has edited is in `out`: a locked one stays.
    targets.retain(|t| out.iter().any(|(x, _)| *x == t.0));
    for own in sent {
        let Some(&(h, ..)) = own.first() else { continue };
        let followed: Vec<Target> = targets.iter().copied().filter(|t| t.0 == h).collect();
        if followed.is_empty() {
            continue;
        }
        let (Some(e), Some((_, edited))) = (d.entity(h), out.iter_mut().find(|(x, _)| *x == h)) else { continue };
        if let Some((n, did_flip)) = reshaped(d, e, own.clone(), followed, (delta, view)) {
            set_flipped(flipped, h, did_flip);
            *edited = n;
        }
    }
    targets
}

/// The objects as they'd be after moving the grips `hot` by `delta`, with the grips of `others`
/// that sit on a hot grip's point (connected objects stay connected). Locked objects and edits
/// that would be degenerate are left out; several hot grips of one object move together.
///
/// A picture resizes in proportion, so it can refuse a move that another object would take. When a hot picture
/// refuses, the answer is an empty list: nothing changes. A picture that is only connected to a hot grip and cannot
/// follow it stays where it is, and the other objects move. A picture with two or more hot grips moves as a whole.
/// Another object's hot grip at the same point as a hot picture grip goes where the picture's grip lands. The grips
/// of a locked object move nothing. When several grips of an object move, those that take the most of it along
/// go first, so the ones that shape it end where they were sent.
///
/// In-place edits skip passive image locks. Copy mode can place a copy of a locked image at the new position.
pub(super) fn stretched(s: &Session, hot: &[(Handle, usize)], others: &[Handle], delta: Vec2, copy: bool) -> Vec<(Handle, Entity)> {
    let Ok(d) = s.doc() else { return Vec::new() };
    let view = s.anno_view();
    let hot = &hot[..hot.len().min(MAX_GRIPS)];
    // The hot grips of each object, with the point each is dragged to.
    let mut groups: Vec<(Handle, Vec<(usize, Vec2)>)> = Vec::new();
    for &(h, i) in hot {
        let Some(from) = d.entity(h).and_then(|e| shown_grips(d, e, view).get(i).copied()) else { continue };
        match groups.iter_mut().find(|(x, _)| *x == h) {
            Some((_, v)) => {
                if !v.iter().any(|(j, _)| *j == i) {
                    v.push((i, from + delta));
                }
            }
            None => groups.push((h, vec![(i, from + delta)])),
        }
    }
    // First pass: the hot objects, edited one grip after the other.
    let mut out: Vec<(Handle, Entity)> = Vec::new();
    // Multileaders whose landing flipped during the stretch.
    let mut flipped: std::collections::HashSet<Handle> = std::collections::HashSet::new();
    // The hot grips on the boundary of each clipped reference, edited last.
    let mut boundaries: Vec<(Handle, Vec<(usize, Vec2)>)> = Vec::new();
    // The other hot grips of each object that is not a picture, with the point each was sent to.
    let mut sent: Vec<Vec<Target>> = Vec::new();
    for (h, mv) in groups {
        if curves::is_locked(s, h) {
            continue;
        }
        let Some(e) = d.entity(h) else { continue };
        if e.kind.is_picture() {
            // Corners resized one after the other would undo each other, so two or more hot grips of a picture move it
            // whole: each hot corner lands where it was sent and the size stays.
            let grip = match mv.as_slice() {
                [one] => Some(*one),
                _ => shown_grips(d, e, view).get(PICTURE_CENTRE).map(|c| (PICTURE_CENTRE, *c + delta)),
            };
            // The picture's proportion can have no result for this drag: the drag is refused, not worked around.
            let Some(n) = grip.and_then(|(i, to)| stretch_shown(d, e, i, to, view)) else { return Vec::new() };
            out.push((h, n));
            continue;
        }
        // A clipped reference's boundary grips come after its own: they move together, against the
        // boundary as it is. The targets are where the grips end up, so a reference moved in the same edit, by its own
        // grip or a connected one, keeps them: they come after both passes.
        let own = e.kind.grips().len();
        let (boundary, mv): (Vec<_>, Vec<_>) = mv.into_iter().partition(|(i, _)| *i >= own && matches!(e.kind, cadcraft_doc::EntityKind::Insert(_)));
        let mv: Vec<Target> = mv.into_iter().map(|(i, to)| (h, i, to)).collect();
        if let Some((n, did_flip)) = reshaped(d, e, mv.clone(), Vec::new(), (delta, view)) {
            set_flipped(&mut flipped, h, did_flip);
            out.push((h, n));
        }
        sent.push(mv);
        if !boundary.is_empty() {
            boundaries.push((h, boundary.into_iter().map(|(i, to)| (i - own, to)).collect()));
        }
    }
    // The objects the hot pass edited: only these are pictures dragged by their own grips.
    let edited: Vec<Handle> = out.iter().map(|(h, _)| *h).collect();
    // Pictures first: they decide where a point they share with another hot grip goes.
    let picture = |h: Handle| d.entity(h).is_some_and(|e| e.kind.is_picture());
    let (pictures, rest): (Vec<_>, Vec<_>) = hot.iter().copied().partition(|(h, _)| picture(*h));
    let followed = follow_pictures(s, &mut out, &mut flipped, (&pictures, &rest), &sent, delta);
    // The grips of connected objects and the point each must end on: where the hot grip really is once the hot
    // objects are edited (a picture's corner lands where its proportion puts it, and takes other hot objects along).
    let mut connected: Vec<Target> = Vec::new();
    // The grips already moving or sent to a point: each is recorded once, the first target found.
    let mut taken: std::collections::HashSet<(Handle, usize)> = hot.iter().copied().collect();
    for (h, i) in pictures.into_iter().chain(rest) {
        // A locked object did not move, so nothing follows its grip.
        if curves::is_locked(s, h) {
            continue;
        }
        let Some(e) = d.entity(h) else { continue };
        let Some(from) = shown_grips(d, e, view).get(i).copied() else { continue };
        let to = match out.iter().find(|(x, _)| *x == h) {
            Some((_, n)) if e.kind.is_picture() || flipped.contains(&h) || followed.iter().any(|t| t.0 == h) => {
                grip_after(d, e, n, i, view).unwrap_or(from + delta)
            }
            _ => from + delta,
        };
        let tol = 1e-9 * (1.0 + from.len());
        for &o in others.iter().take(MAX_GRIPS) {
            if o == h {
                continue;
            }
            let Some(j) = d
                .entity(o)
                .filter(|e| copy || !crate::image_lock::is_locked(e))
                .and_then(|e| shown_own_grips(d, e, view).iter().position(|g| g.near(from, tol)))
            else {
                continue;
            };
            if taken.insert((o, j)) {
                connected.push((o, j, to));
            }
        }
    }
    // Second pass: the connected objects go to those points.
    redo_dragged(d, &mut out, &mut connected, &mut flipped, (sent, &followed), (delta, view));
    let mut connected = broad_first(d, connected, delta, view);
    stretch_connected(s, d, &mut out, &connected, &edited, &mut flipped, view);
    if !flipped.is_empty() {
        let mut candidates: Vec<Handle> = others.iter().copied().take(MAX_GRIPS).collect();
        candidates.extend(hot.iter().map(|&(h, _)| h));
        for (o, j, to) in follow_flipped_mleaders(s, d, &mut out, (&flipped, &edited, &candidates), (copy, view)) {
            if let Some(t) = connected.iter_mut().find(|t| t.0 == o && t.1 == j) {
                t.2 = to;
            }
        }
    }
    // A later edit of a picture (its centre after its corner) can move a corner off the point sent to it: every
    // connected picture is checked against its final geometry, and one that is off stays where it was.
    let mut off: Vec<Handle> = Vec::new();
    for &(o, j, to) in &connected {
        let Some((_, fin)) = out.iter().find(|(x, _)| *x == o) else { continue };
        if fin.kind.is_picture() && !shown_grips(d, fin, view).get(j).is_some_and(|g| g.near(to, 1e-9 * (1.0 + to.len()))) {
            off.push(o);
        }
    }
    out.retain(|(o, _)| !off.contains(o) || edited.contains(o));
    for (h, moves) in boundaries {
        let at = out.iter_mut().find(|(x, _)| *x == h).map(|(_, e)| e);
        let Some(cur) = at.as_deref().or_else(|| d.entity(h).map(|e| &**e)) else { continue };
        let Some(n) = crate::grips::stretch_boundary_grips(d, cur, &moves) else { continue };
        match at {
            Some(e) => *e = n,
            None => out.push((h, n)),
        }
    }
    out
}

fn stretch_connected(
    s: &Session,
    d: &Drawing,
    out: &mut Vec<(Handle, Entity)>,
    connected: &[Target],
    edited: &[Handle],
    flipped: &mut std::collections::HashSet<Handle>,
    view: Option<f64>,
) {
    for &(o, j, to) in connected {
        if curves::is_locked(s, o) {
            continue;
        }
        let pos = out.iter().position(|(x, _)| *x == o);
        let Some(cur) = pos.map(|p| out[p].1.clone()).or_else(|| d.entity(o).map(|e| (**e).clone())) else { continue };
        // A picture dragged by its own grips is not pulled again by a hot object at another of its grips: a second
        // edit would carry the corner the connected objects were sent to away from them.
        if cur.kind.is_picture() && edited.contains(&o) {
            continue;
        }
        let Some(before) = d.entity(o) else { continue };
        let Some(n) = stretch_next(d, before, &cur, j, to, view) else { continue };
        // A connected picture that cannot land on its corner stays where it is.
        if !lands_on(d, &cur, &n, j, to, view) {
            continue;
        }
        match pos {
            Some(p) => out[p].1 = n,
            None => out.push((o, n)),
        }
    }
    for (o, e) in out.iter_mut() {
        if connected.iter().any(|t| t.0 == *o)
            && let Some(before) = d.entity(*o)
            && orient_shown_mleader(d, before, e, view)
        {
            flipped.insert(*o);
        }
    }
}

/// For every multileader in `out` whose landing flipped (`flipped`), move any coincident grip in
/// `candidates` (that sat on the multileader's original landing before the stretch) to the
/// multileader's final post-flip landing. Returns the `(handle, grip_index, target)` moves
/// applied so connected-picture checks compare against the final target.
fn follow_flipped_mleaders(
    s: &Session,
    d: &Drawing,
    out: &mut Vec<(Handle, Entity)>,
    (flipped, edited, candidates): (&std::collections::HashSet<Handle>, &[Handle], &[Handle]),
    (copy, view): (bool, Option<f64>),
) -> Vec<Target> {
    let moves: Vec<(Handle, Vec2, Vec2)> = out
        .iter()
        .filter(|(h, _)| flipped.contains(h))
        .filter_map(|(h, after)| {
            let before = d.entity(*h)?;
            let idx = mleader_landing_grip(&before.kind)?;
            let old_land = shown_own_grips(d, before, view).get(idx).copied()?;
            let new_land = grip_after(d, before, after, idx, view)?;
            (!old_land.near(new_land, 1e-12)).then_some((*h, old_land, new_land))
        })
        .collect();
    let mut seen: std::collections::HashSet<(Handle, usize)> = std::collections::HashSet::new();
    let mut applied: Vec<Target> = Vec::new();
    for (mh, old_land, new_land) in moves {
        let tol = 1e-9 * (1.0 + old_land.len());
        for &o in candidates {
            if o == mh || curves::is_locked(s, o) {
                continue;
            }
            let Some(before) = d.entity(o).filter(|e| copy || !crate::image_lock::is_locked(e)) else { continue };
            let Some(j) = shown_own_grips(d, before, view).iter().position(|g| g.near(old_land, tol)) else { continue };
            // Do not pull another multileader's landing grip (avoids cross-corrupting shared
            // landings or translating a sibling multileader's text during an arrow-only drag).
            if mleader_landing_grip(&before.kind) == Some(j) {
                continue;
            }
            if !seen.insert((o, j)) {
                continue;
            }
            let pos = out.iter().position(|(x, _)| *x == o);
            let cur = pos.map(|p| out[p].1.clone()).unwrap_or_else(|| (**before).clone());
            // Match `stretch_connected`: a picture dragged by its own hot grips is not pulled again.
            if cur.kind.is_picture() && edited.contains(&o) {
                continue;
            }
            if grip_after(d, before, &cur, j, view).is_some_and(|g| g.near(new_land, 1e-9 * (1.0 + new_land.len()))) {
                continue;
            }
            // Don't re-orient a second multileader here to avoid cascading flips across shared landings.
            let next = stretch_next(d, before, &cur, j, new_land, view).filter(|n| lands_on(d, &cur, n, j, new_land, view));
            let Some(n) = next else {
                if cur.kind.is_picture() {
                    if let Some(p) = pos {
                        out.remove(p);
                    }
                    applied.push((o, j, new_land));
                }
                continue;
            };
            match pos {
                Some(p) => out[p].1 = n,
                None => out.push((o, n)),
            }
            applied.push((o, j, new_land));
        }
    }
    applied
}

/// Stretch the grips `hot` by `delta` (see [`stretched`]). With `copy` the stretched objects are
/// added as copies and the originals stay. Copying is refused if the whole groups among the
/// copies would exceed the drawing's group limit. Returns the edited (or new) objects.
pub(super) fn stretch_grips(s: &mut Session, hot: &[(Handle, usize)], others: &[Handle], delta: Vec2, copy: bool) -> Result<Vec<Handle>> {
    let edits = stretched(s, hot, others, delta, copy);
    crate::image_lock::refuse_entities(s, edits.iter().map(|(h, _)| *h), copy)?;
    // A copy is added to the drawing the command goes on in, so it is checked first, as in
    // `edit_entities`: a copy with infinite or undefined numbers is refused, the drawing untouched.
    let groups = if copy {
        let d = s.doc()?;
        let mut cache = cadcraft_doc::BlockBoundsCache::default();
        if let Some((h, _)) = edits.iter().find(|(_, ne)| !crate::finite::entity_is_finite(d, ne, &mut cache)) {
            return Err(crate::EngineError::Other(crate::finite::too_large(*h)));
        }
        super::groups::prepare_group_copies(d, edits.iter().map(|(h, _)| *h), "grip.stretch")?
    } else {
        Vec::new()
    };
    let d = s.doc_mut()?;
    let had = d.groups.len();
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
            })?;
            out.push(h);
        }
    }
    super::blocks::roomtag::relink(d, &copies);
    if copy {
        super::groups::replicate_groups_from(d, &groups, &copies);
        super::groups::tell_added(s, had);
    }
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
