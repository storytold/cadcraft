//! SCALE's independent planar factors, adapted from Dievartis SCALEXY.
//! Source: Dievartis/cadcraft@4d51deaa8, crates/engine/src/cmd/scalexy.rs.
//! The fork provided the independent factors. This implementation routes them
//! through CADCraft SCALE and uses its UCS, dimension and hatch machinery.
use super::{EntityKind, Handle, Mat3, Result, Session, Value, Vec2, bad, json};
use cadcraft_doc::{DimKind, Drawing, Text};
use std::collections::{HashMap, HashSet};

pub(super) fn factor(v: f64) -> Result<f64> {
    if (1e-6..=1e6).contains(&v) { Ok(v) } else { Err(bad("scale", "Each factor must be between 0.000001 and 1000000")) }
}

// Principal axes of the transformed ellipse. Recover the endpoint parameters
// in that basis, including when the major and minor axes exchange places.
fn ellipse_scaled(e: &cadcraft_doc::Ellipse, m: &Mat3) -> Result<cadcraft_doc::Ellipse> {
    let u = m.apply_vec(e.major.xy());
    let v = m.apply_vec(e.major.xy().perp() * e.ratio);
    let xx = u.x * u.x + v.x * v.x;
    let yy = u.y * u.y + v.y * v.y;
    let xy = u.x * u.y + v.x * v.y;
    let major_radius = ((xx + yy + (xx - yy).hypot(2.0 * xy)) * 0.5).sqrt();
    let minor_radius = (u.x * v.y - u.y * v.x).abs() / major_radius;
    if !major_radius.is_finite() || !minor_radius.is_finite() || minor_radius <= 0.0 {
        return Err(bad("scale", "Ellipse becomes degenerate or exceeds numeric limits"));
    }
    let axis = Vec2::from_angle(0.5 * (2.0 * xy).atan2(xx - yy));
    let center = m.apply(e.center.xy());
    let param = |t: f64| {
        let p = u * t.cos() + v * t.sin();
        cadcraft_geom::norm_angle((p.dot(axis.perp()) / minor_radius).atan2(p.dot(axis) / major_radius))
    };
    let full = (cadcraft_geom::ccw_sweep(e.start, e.end) - std::f64::consts::TAU).abs() < 1e-9;
    Ok(cadcraft_doc::Ellipse {
        center: center.to3(e.center.z),
        major: (axis * major_radius).to3(0.0),
        ratio: minor_radius / major_radius,
        start: if full { 0.0 } else { param(e.start) },
        end: if full { std::f64::consts::TAU } else { param(e.end) },
    })
}

fn move_text(t: &mut Text, m: &Mat3) -> Mat3 {
    let anchor = t.align_pt.unwrap_or(t.insert).xy();
    let shift = Mat3::translate(m.apply(anchor) - anchor);
    t.insert = shift.apply(t.insert.xy()).to3(t.insert.z);
    if let Some(p) = &mut t.align_pt {
        *p = shift.apply(p.xy()).to3(p.z);
    }
    shift
}

fn scaled(d: &Drawing, mut kind: EntityKind, m: &Mat3, ucs_angle: f64, x: f64, y: f64) -> Result<EntityKind> {
    match &mut kind {
        EntityKind::Text(t) => {
            move_text(t, m);
        }
        EntityKind::AttDef(a) => {
            let shift = move_text(&mut a.text, m);
            a.transform_multiline(&shift);
        }
        EntityKind::MText(t) => t.insert = m.apply(t.insert.xy()).to3(t.insert.z),
        EntityKind::Insert(i) => {
            let relative = i.rotation - ucs_angle;
            let (sin, cos) = relative.sin_cos();
            let (u, v) = if sin.abs() <= 1e-15 {
                (Vec2::new(x, 0.0), Vec2::new(0.0, y))
            } else if cos.abs() <= 1e-15 {
                (Vec2::new(0.0, y), Vec2::new(-x, 0.0))
            } else {
                (Vec2::new(x * cos, y * sin), Vec2::new(-x * sin, y * cos))
            };
            if u.dot(v).abs() > 1e-10 * u.len() * v.len() {
                return Err(bad("scale", "XY would shear a rotated block. Align the UCS with the block first."));
            }
            i.insert = m.apply(i.insert.xy()).to3(i.insert.z);
            i.scale.x *= u.len();
            i.scale.y *= v.len();
            i.col_spacing *= u.len();
            i.row_spacing *= v.len();
            for a in &mut i.attribs {
                let shift = move_text(&mut a.text, m);
                a.transform_multiline(&shift);
            }
        }
        EntityKind::Dimension(dm) => {
            if x != y && matches!(dm.kind, DimKind::Radius | DimKind::Diameter | DimKind::ArcLength) {
                return Err(bad(
                    "scale",
                    "XY cannot scale a radius, diameter or arc length dimension: it would no longer measure a circle. Use equal factors.",
                ));
            }
            for p in [&mut dm.defpt, &mut dm.text_mid, &mut dm.p13, &mut dm.p14, &mut dm.p15, &mut dm.p16] {
                *p = m.apply(p.xy()).to3(p.z);
            }
            if let Some(j) = &mut dm.marks.jog_line {
                *j = m.apply(j.xy()).to3(j.z);
            }
            if let Some(j) = &mut dm.marks.jogged {
                j.center = m.apply(j.center.xy()).to3(j.center.z);
                j.jog = m.apply(j.jog.xy()).to3(j.jog.z);
            }
            for b in &mut dm.marks.breaks {
                b.at = m.apply(b.at.xy()).to3(b.at.z);
            }
            if let Some(a) = &mut dm.marks.oblique {
                *a = cadcraft_geom::norm_angle(m.apply_vec(Vec2::from_angle(*a)).angle());
            }
            if let DimKind::Linear { rotation } = &mut dm.kind {
                *rotation = m.apply_vec(Vec2::from_angle(*rotation)).angle();
            }
            dm.block = None;
            crate::assoc::remeasure(dm, d);
        }
        EntityKind::Circle(_) | EntityKind::Arc(_) | EntityKind::Ellipse(_) | EntityKind::LwPolyline(_) if x == y => kind.transform(m),
        EntityKind::Circle(c) => {
            let e = cadcraft_doc::Ellipse {
                center: c.center,
                major: Vec2::new(c.radius, 0.0).to3(0.0),
                ratio: 1.0,
                start: 0.0,
                end: std::f64::consts::TAU,
            };
            kind = EntityKind::Ellipse(ellipse_scaled(&e, m)?);
        }
        EntityKind::Ellipse(e) => {
            kind = EntityKind::Ellipse(ellipse_scaled(e, m)?);
        }
        EntityKind::Arc(a) => {
            let e = cadcraft_doc::Ellipse { center: a.center, major: Vec2::new(a.radius, 0.0).to3(0.0), ratio: 1.0, start: a.start, end: a.end };
            kind = EntityKind::Ellipse(ellipse_scaled(&e, m)?);
        }
        EntityKind::LwPolyline(p) => {
            if p.const_width != 0.0 || p.vertices.iter().any(|v| v.bulge != 0.0 || v.start_width != 0.0 || v.end_width != 0.0) {
                return Err(bad("scale", "Curved or wide polylines are not supported yet"));
            }
            kind.transform(m);
        }
        EntityKind::Line(_)
        | EntityKind::Polyline3d(_)
        | EntityKind::Point(_)
        | EntityKind::Image(_)
        | EntityKind::Spline(_)
        | EntityKind::Solid(_)
        | EntityKind::Trace(_) => kind.transform(m),
        _ => return Err(bad("scale", "Unsupported object for SCALE XY")),
    }
    Ok(kind)
}

// Center and endpoint snaps remain valid on ellipses. A circular measurement
// would instead keep a misleading value or lose its source altogether.
fn check_conversion(d: &Drawing, curves: &HashSet<Handle>, edits: &HashMap<Handle, EntityKind>, copy: bool) -> Result<()> {
    if !copy && d.constraints.iter().any(|c| c.refs.iter().any(|r| curves.contains(&r.handle))) {
        return Err(bad("scale", "XY cannot convert a constrained circle or arc to an ellipse. Use Copy or remove the constraint."));
    }
    for store in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)) {
        for e in store.iter() {
            let EntityKind::Dimension(dm) = &e.kind else { continue };
            if copy && !edits.contains_key(&e.handle) {
                continue;
            }
            if dm.assoc.iter().any(|a| {
                curves.contains(&a.handle)
                    && (matches!(dm.kind, DimKind::Radius | DimKind::Diameter | DimKind::ArcLength)
                        || matches!(a.snap, cadcraft_doc::AssocSnap::OnCircle { .. }))
            }) {
                return Err(bad(
                    "scale",
                    "XY cannot preserve this circular dimension on an ellipse. Use equal factors or copy the curve without its dimension.",
                ));
            }
        }
    }
    Ok(())
}

// In place, the after-command pass retraces every associative hatch on the scaled
// sources, the unselected ones too, and unlinks one whose boundary no longer encloses an
// area. Run that pass on a preview first and refuse the edit instead of unlinking, or of moving a
// pattern origin out of the number range.
fn check_hatches(before: &std::sync::Arc<Drawing>, handles: &[Handle], edits: &HashMap<Handle, EntityKind>, m: &Mat3, uid: u64) -> Result<()> {
    // The associative hatches with closed loops on the scaled sources, and those with open paths only.
    let (mut linked, mut open) = (Vec::new(), Vec::new());
    for store in std::iter::once(&before.model).chain(before.layouts.iter().map(|l| &l.entities)) {
        for e in store.iter() {
            let EntityKind::Hatch(h) = &e.kind else { continue };
            if h.associative && h.loops.iter().flat_map(|l| &l.sources).any(|s| edits.contains_key(s)) {
                linked.push(e.handle);
            } else if h.associative && h.open_loops.iter().flat_map(|l| &l.sources).any(|s| edits.contains_key(s)) {
                open.push(e.handle);
            }
        }
    }
    if linked.is_empty() && open.is_empty() {
        return Ok(());
    }
    let mut preview = (**before).clone();
    for h in handles {
        preview.modify_entity(*h, |e| {
            if let Some(k) = edits.get(h) {
                e.kind = k.clone();
            }
            e.common.transform_moves(m);
        })?;
    }
    let mut after = std::sync::Arc::new(preview);
    let scale = crate::assoc::HatchScaleXY { before: before.clone(), uid, matrix: *m, sources: edits.clone() };
    crate::cmd::hatch::refill_associative(&mut after, before, Some(&scale), &[], &[]);
    if linked.iter().chain(&open).any(|h| matches!(after.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(f)) if !f.origin.is_finite())) {
        return Err(bad("scale", "Scaled geometry exceeds numeric limits"));
    }
    let unlinked: Vec<String> = linked
        .iter()
        .filter(|h| !matches!(after.entity(**h).map(|e| &e.kind), Some(EntityKind::Hatch(f)) if f.associative))
        .map(|h| h.hex())
        .collect();
    if unlinked.is_empty() {
        return Ok(());
    }
    Err(bad(
        "scale",
        format!("XY would unlink associative hatch {} because its boundary would no longer enclose an area. Use other factors.", unlinked.join(", ")),
    ))
}

pub(super) fn apply(s: &mut Session, hs: &[Handle], base: Vec2, x: f64, y: f64, copy: bool) -> Result<Value> {
    let (x, y) = (factor(x)?, factor(y)?);
    let frame = s.ucs();
    if !frame.is_planar() {
        return Err(bad("scale", "XY requires a planar UCS"));
    }
    let a = frame.rotation();
    let m = Mat3::translate(base)
        .then_before(Mat3::rotate(a))
        .then_before(Mat3::scale(x, y))
        .then_before(Mat3::rotate(-a))
        .then_before(Mat3::translate(-base));
    let d = s.doc()?;
    let mut converting = HashSet::new();
    let mut seen = HashSet::new();
    let mut edits = HashMap::new();
    let mut handles = Vec::new();
    let mut skipped = Vec::new();
    let mut fills = Vec::new();
    // Validate the whole selection before creating copies or modifying the drawing.
    for &h in hs {
        if !seen.insert(h) {
            continue;
        }
        let e = d.entity(h).ok_or_else(|| bad("scale", "Object no longer exists"))?;
        if !copy && d.layer(&e.common.layer).is_some_and(|l| l.locked) {
            skipped.push(h.hex());
            continue;
        }
        if let EntityKind::Hatch(fill) = &e.kind {
            // In place, the normal after-command pass retraces the changed sources.
            if !fill.associative {
                skipped.push(h.hex());
            } else {
                fills.push((h, fill));
                handles.push(h);
            }
            continue;
        }
        if x != y && matches!(e.kind, EntityKind::Circle(_) | EntityKind::Arc(_)) {
            // An ellipse is neither drawn nor saved with a thickness.
            if e.common.thickness != 0.0 {
                return Err(bad("scale", "XY cannot keep the thickness of a circle or arc it turns into an ellipse. Use equal factors."));
            }
            converting.insert(h);
        }
        let bounds = cadcraft_doc::entity_bounds(d, e, 0);
        if !bounds.is_empty() && bounds.corners().iter().any(|p| !m.apply(*p).is_finite()) {
            return Err(bad("scale", "Scaled geometry exceeds numeric limits"));
        }
        edits.insert(h, scaled(d, e.kind.clone(), &m, a, x, y)?);
        handles.push(h);
    }
    if !super::transform::clip_pairs(s, &handles).is_empty() {
        return Err(bad("scale", "XY does not support clipped viewports or their boundaries"));
    }
    if !converting.is_empty() {
        check_conversion(d, &converting, &edits, copy)?;
    }
    // Trace against a temporary view with the original handles. All geometry
    // errors must be reported before edit_entities allocates the first copy.
    let mut copied_fills = 0;
    let mut preview = None;
    for (h, fill) in fills {
        if !copy {
            let mut sources = fill.loops.iter().flat_map(|l| &l.sources).chain(fill.open_loops.iter().flat_map(|l| &l.sources));
            if !sources.any(|src| edits.contains_key(src)) {
                skipped.push(h.hex());
            }
            continue;
        }
        // The closed loops decide it, or the open paths of a hatch that has no others.
        let mut paths: Vec<&Vec<Handle>> = fill.loops.iter().map(|l| &l.sources).collect();
        if paths.is_empty() {
            paths = fill.open_loops.iter().map(|l| &l.sources).collect();
        }
        if paths.is_empty() || paths.iter().any(|p| p.is_empty() || !p.iter().all(|src| edits.contains_key(src))) {
            skipped.push(h.hex());
            continue;
        }
        copied_fills += 1;
        if copied_fills > crate::cmd::hatch::MAX_NEW_CHECKED {
            return Err(bad("scale", "XY Copy exceeds the associative hatch limit. Split the selection into smaller batches."));
        }
        let mut fill = fill.clone();
        fill.origin = m.apply(fill.origin);
        let frozen = d.entity(h).map(|e| crate::cmd::hatch::traced_without(e)).unwrap_or_default();
        for l in &mut fill.open_loops {
            l.transform(&m);
        }
        for l in &mut fill.loops {
            if x == y {
                for v in &mut l.vertices {
                    v.p = m.apply(v.p);
                }
            } else {
                let after = preview.get_or_insert_with(|| d.clone());
                for src in &l.sources {
                    after.modify_entity(*src, |e| e.kind = edits[src].clone())?;
                }
                if !crate::cmd::hatch::retrace_copy(d, after, l, &m, &frozen) {
                    return Err(bad("scale", "Could not rebuild the copied hatch boundary"));
                }
            }
        }
        edits.insert(h, EntityKind::Hatch(fill));
    }
    // Copies are drawn in the order of `handles`, so a copied hatch keeps its place in the
    // selection. Drop only the hatches this command does not scale itself.
    handles.retain(|h| edits.contains_key(h));
    let before = (!copy).then(|| std::sync::Arc::new(d.clone()));
    if let Some(before) = &before {
        check_hatches(before, &handles, &edits, &m, s.state()?.uid)?;
    }
    let out = super::transform::edit_entities(s, &handles, copy, &[], |e| {
        if let Some(k) = edits.get(&e.handle) {
            e.kind = k.clone();
        }
        e.common.transform_moves(&m);
    })?;
    if copy {
        let map: HashMap<_, _> = handles.iter().copied().zip(out.iter().copied()).collect();
        for (&old, &new) in handles.iter().zip(&out) {
            if !matches!(edits.get(&old), Some(EntityKind::Hatch(_) | EntityKind::Dimension(_))) {
                continue;
            }
            s.doc_mut()?.modify_entity(new, |e| {
                if let EntityKind::Hatch(fill) = &mut e.kind {
                    for src in fill.loops.iter_mut().flat_map(|l| &mut l.sources) {
                        *src = map[src];
                    }
                    for l in &mut fill.open_loops {
                        // Linked to all of its objects or to none: some alone aren't what it came from.
                        l.sources = l.sources.iter().map(|src| map.get(src).copied()).collect::<Option<_>>().unwrap_or_default();
                    }
                    return;
                }
                let EntityKind::Dimension(dm) = &mut e.kind else { return };
                dm.assoc.retain_mut(|a| {
                    let Some(&src) = map.get(&a.handle) else { return false };
                    a.handle = src;
                    if let cadcraft_doc::AssocSnap::Intersection { other } = &mut a.snap {
                        let Some(&target) = map.get(other) else { return false };
                        *other = target;
                    }
                    true
                });
            })?;
        }
    }
    if let Some(before) = before.filter(|_| !out.is_empty()) {
        let uid = s.state()?.uid;
        let applied: HashSet<_> = out.iter().copied().collect();
        edits.retain(|h, _| applied.contains(h));
        s.hatch_scale_xy = Some(crate::assoc::HatchScaleXY { before, uid, matrix: m, sources: edits });
    }
    if !skipped.is_empty() {
        s.echo(format!("SCALE XY left out {} object(s).", skipped.len()));
    }
    Ok(json!({"handles":out.iter().map(|h|h.hex()).collect::<Vec<_>>(),"skipped":skipped}))
}
