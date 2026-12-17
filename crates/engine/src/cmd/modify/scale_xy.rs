//! SCALE's independent planar factors, adapted from Dievartis SCALEXY.
use super::{EntityKind, Handle, Mat3, Result, Session, Value, Vec2, bad, json};
use cadcraft_doc::{Drawing, Text};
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

fn scaled(d: &Drawing, mut kind: EntityKind, m: &Mat3, uniform: bool) -> Result<EntityKind> {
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
            let dir = Vec2::from_angle(i.rotation);
            let u = m.apply_vec(dir);
            let v = m.apply_vec(dir.perp());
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
            dm.block = None;
            crate::assoc::remeasure(dm, d);
        }
        EntityKind::Circle(_) | EntityKind::Arc(_) | EntityKind::Ellipse(_) | EntityKind::LwPolyline(_) if uniform => kind.transform(m),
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
    let mut fixed = HashSet::new();
    if !copy && x != y {
        for c in &d.constraints {
            if c.kind == cadcraft_doc::ConstraintKind::Fix {
                fixed.extend(c.refs.iter().map(|r| r.handle));
            }
        }
    }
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
            } else if copy {
                fills.push((h, fill));
            }
            continue;
        }
        if fixed.contains(&h) && matches!(e.kind, EntityKind::Circle(_) | EntityKind::Arc(_)) {
            return Err(bad("scale", "XY cannot convert a fixed circle or arc to an ellipse. Use Copy or remove the Fix constraint."));
        }
        let bounds = cadcraft_doc::entity_bounds(d, e, 0);
        if !bounds.is_empty() && bounds.corners().iter().any(|p| !m.apply(*p).is_finite()) {
            return Err(bad("scale", "Scaled geometry exceeds numeric limits"));
        }
        edits.insert(h, scaled(d, e.kind.clone(), &m, x == y)?);
        handles.push(h);
    }
    for (h, fill) in fills {
        if fill.loops.iter().all(|l| !l.sources.is_empty() && l.sources.iter().all(|src| edits.contains_key(src))) {
            handles.push(h);
        } else {
            skipped.push(h.hex());
        }
    }
    let out = super::transform::edit_entities(s, &handles, copy, |e| {
        if let Some(k) = edits.get(&e.handle) {
            e.kind = k.clone();
        }
        e.common.transform_moves(&m);
    })?;
    if copy {
        let map: HashMap<_, _> = handles.iter().copied().zip(out.iter().copied()).collect();
        for (&old, &new) in handles.iter().zip(&out) {
            if !matches!(edits.get(&old), None | Some(EntityKind::Dimension(_))) {
                continue;
            }
            let d = s.doc()?;
            if let Some(EntityKind::Hatch(h)) = d.entity(new).map(|e| &e.kind) {
                let mut fill = h.clone();
                for l in &mut fill.loops {
                    for src in &mut l.sources {
                        *src = *map.get(src).ok_or_else(|| bad("scale", "Missing copied hatch boundary"))?;
                    }
                    for v in &mut l.vertices {
                        v.p = m.apply(v.p);
                    }
                    if x != y && !crate::cmd::hatch::retrace_copy(d, l) {
                        return Err(bad("scale", "Could not rebuild the copied hatch boundary"));
                    }
                }
                s.doc_mut()?.modify_entity(new, |e| e.kind = EntityKind::Hatch(fill))?;
                continue;
            }
            s.doc_mut()?.modify_entity(new, |e| {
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
    if !skipped.is_empty() {
        s.echo(format!("SCALE XY left out {} object(s).", skipped.len()));
    }
    Ok(json!({"handles":out.iter().map(|h|h.hex()).collect::<Vec<_>>(),"skipped":skipped}))
}
