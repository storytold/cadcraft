use super::common::{hex_param, style};
use super::{
    Accept, DimKind, Dimension, EntityKind, Handle, Input, Interactive, Prompt, Result, SelOutcome, SelectPhase, Session, Step, Value, Vec2, Vec3,
    bad, json, point_param, str_param, targets, v3,
};
use crate::cmd::props::LeftOut;

pub(super) fn run_update(s: &mut Session, p: &Value) -> Result<Value> {
    let (hs, left_out) = LeftOut::split_dimensions_and_leaders(s, targets(s, p)?)?;
    let mut n = 0;
    // With no dimension or leader it may change the drawing is not touched, so no undo step is made.
    if !hs.is_empty() {
        let st = style(s);
        let d = s.doc_mut()?;
        for h in hs {
            let _ = d.modify_entity(h, |e| match &mut e.kind {
                EntityKind::Dimension(dm) => {
                    dm.style = st.clone();
                    dm.block = None;
                    n += 1;
                }
                EntityKind::Leader(l) => {
                    l.style = st.clone();
                    n += 1;
                }
                _ => {}
            });
        }
    }
    let mut r = json!({ "updated": n });
    left_out.add_to(&mut r, n);
    Ok(r)
}

/// DIMOVERRIDE: style overrides of dimensions and leaders (`clear` removes them); `text` sets the
/// text of the dimensions.
pub(super) fn run_override(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("text").is_none() {
        return crate::cmd::props::dim_and_leader_override(s, p);
    }
    // The dimensions it may not change are left out here, for the text and the variables alike.
    let all = targets(s, p)?;
    let (hs, mut left_out) = LeftOut::split_dimensions(s, all.clone())?;
    let t = str_param(p, "text").unwrap_or("").to_string();
    // Dimension variables given next to `text` are applied first, so an unknown name still errors before anything changes.
    let vars: serde_json::Map<String, Value> = p
        .as_object()
        .map(|o| o.iter().filter(|(k, _)| !matches!(k.as_str(), "text" | "handles" | "handle")).map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let mut ignored = Value::Null;
    // How many objects took the variables: the dimensions the text goes to, and the leaders.
    let mut overridden = 0;
    if !vars.is_empty() {
        let mut rest = vars;
        // Every target goes to the variables, which leave the same dimensions out, take leaders
        // too, and refuse a handle that names no object, as they did.
        left_out = LeftOut::split_dimensions_and_leaders(s, all.clone())?.1;
        rest.insert("handles".into(), json!(all.iter().map(|h| h.hex()).collect::<Vec<_>>()));
        let r = crate::cmd::props::dim_and_leader_override(s, &Value::Object(rest))?;
        overridden = r["changed"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        ignored = r.get("ignored").cloned().unwrap_or(Value::Null);
    }
    // The dimensions that took the text: an object among the targets that is no dimension is
    // left as it is and not counted, as for the variables (`dim_and_leader_override`). With none to change
    // the drawing is not touched, so no undo step is made.
    let mut changed = 0;
    if !hs.is_empty() {
        let d = s.doc_mut()?;
        for h in &hs {
            let _ = d.modify_entity(*h, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.text = t.clone();
                    dm.block = None;
                    changed += 1;
                }
            });
        }
    }
    let changed = overridden.max(changed);
    let mut r = match ignored {
        Value::Null => json!({ "changed": changed }),
        ig => json!({ "changed": changed, "ignored": ig }),
    };
    left_out.add_to(&mut r, changed);
    Ok(r)
}

pub(super) fn dims_of(s: &Session, hs: &[Handle]) -> Vec<Handle> {
    let Ok(d) = s.doc() else { return Vec::new() };
    hs.iter().copied().filter(|h| d.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Dimension(_)))).collect()
}

pub(super) fn run_reassociate(s: &mut Session, p: &Value) -> Result<Value> {
    let (hs, left_out) = LeftOut::split_dimensions(s, targets(s, p)?)?;
    let space = s.space();
    let mut plan = Vec::new();
    {
        let d = s.doc()?;
        for h in &hs {
            if let Some(EntityKind::Dimension(dm)) = d.entity(*h).map(|e| &e.kind) {
                plan.push((*h, crate::assoc::reassociate(d, &space, dm)));
            }
        }
    }
    let mut points = 0;
    let mut n = 0;
    if !plan.is_empty() {
        let d = s.doc_mut()?;
        for (h, a) in plan {
            points += a.len();
            n += usize::from(!a.is_empty());
            let _ = d.modify_entity(h, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.assoc = a;
                }
            });
        }
    }
    let mut r =
        json!({ "dimensions": hs.len(), "associated": n, "points": points, "message": format!("{n} of {} dimension(s) associated.", hs.len()) });
    // Every dimension it could write to was given its points anew, attached or not.
    left_out.add_to(&mut r, hs.len());
    Ok(r)
}

pub(super) fn run_disassociate(s: &mut Session, p: &Value) -> Result<Value> {
    let (hs, left_out) = LeftOut::split_dimensions(s, targets(s, p)?)?;
    let mut n = 0;
    if !hs.is_empty() {
        let d = s.doc_mut()?;
        for h in &hs {
            let _ = d.modify_entity(*h, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind
                    && !dm.assoc.is_empty()
                {
                    dm.assoc.clear();
                    n += 1;
                }
            });
        }
    }
    let mut r = json!({ "disassociated": n, "message": format!("{n} disassociated.") });
    left_out.add_to(&mut r, n);
    Ok(r)
}

/// DIMTEDIT: move/rotate/justify dimension text.
pub(super) fn run_tedit(s: &mut Session, p: &Value, mode: &str) -> Result<Value> {
    let mut q = p.as_object().cloned().unwrap_or_default();
    q.insert("mode".into(), json!(mode));
    run_dimtedit(s, &Value::Object(q))
}

pub(super) fn run_dimtedit(s: &mut Session, p: &Value) -> Result<Value> {
    let all = dims_of(s, &targets(s, p)?);
    if all.is_empty() {
        return Err(bad("dimtedit", "select dimensions"));
    }
    let (hs, left_out) = LeftOut::split_dimensions(s, all)?;
    let mode = str_param(p, "mode").unwrap_or("").to_ascii_lowercase();
    let at = point_param(p, "at");
    let angle = p.get("angle").and_then(Value::as_f64).filter(|a| a.is_finite()).map(f64::to_radians);
    if mode == "angle" && angle.is_none() {
        return Err(bad("dimtedit", "`angle` (degrees) is required"));
    }
    // With no dimension it may change the drawing is not touched, so no undo step is made.
    if !hs.is_empty() {
        let d = s.doc_mut()?;
        let dimscale = d.header.f64("DIMSCALE", 1.0);
        for h in &hs {
            let st = match d.entity(*h).map(|e| &e.kind) {
                Some(EntityKind::Dimension(dm)) => d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides),
                _ => continue,
            };
            d.modify_entity(*h, |e| {
                let EntityKind::Dimension(dm) = &mut e.kind else { return };
                dm.block = None;
                if let Some(q) = at {
                    dm.text_mid = v3(q);
                    dm.user_text_pos = true;
                    // DIMTMOVE 0: the dimension line moves with the text.
                    st.follow_text(dm, dimscale);
                }
                match mode.as_str() {
                    "home" => {
                        dm.user_text_pos = false;
                        dm.text_rotation = 0.0;
                        dm.overrides.remove("textJust");
                        home_text_inside(dm);
                    }
                    "angle" => dm.text_rotation = angle.unwrap_or(0.0),
                    "left" | "center" | "right" => {
                        dm.user_text_pos = false;
                        let j = match mode.as_str() {
                            "left" => 1,
                            "right" => 2,
                            _ => 0,
                        };
                        dm.overrides.insert("textJust".into(), json!(j));
                        // DIMJUST only places text that is already between the extension lines; text
                        // that does not fit goes outside, so Left/Center/Right also keep it inside
                        // (DIMTIX) or nothing moves (#3114).
                        if matches!(dm.kind, DimKind::Linear { .. } | DimKind::Aligned) {
                            keep_text_inside(dm);
                        }
                    }
                    _ => {}
                }
            })?;
        }
    }
    let mut r = json!({ "changed": hs.len() });
    left_out.add_to(&mut r, hs.len());
    Ok(r)
}

/// The dimension's own DIMTIX override, under any spelling, taken out.
fn take_text_inside(dm: &mut Dimension) -> Option<Value> {
    let keys: Vec<String> = dm.overrides.keys().filter(|k| cadcraft_doc::DimStyle::field_name(k) == Some("textInside")).cloned().collect();
    keys.into_iter().filter_map(|k| dm.overrides.remove(&k)).last()
}

/// DIMTIX on for DIMTEDIT Left/Center/Right, remembering the override it replaces the first time.
fn keep_text_inside(dm: &mut Dimension) {
    let before = take_text_inside(dm);
    if !dm.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE) {
        dm.overrides.insert(Dimension::TEXT_INSIDE_BEFORE.into(), before.unwrap_or(Value::Null));
    }
    dm.overrides.insert("textInside".into(), json!(true));
}

/// Forget the DIMTIX override [`keep_text_inside`] saved once an explicit edit changes or clears
/// DIMTIX, so Home leaves the newer setting alone.
pub(in crate::cmd) fn forget_text_inside(dm: &mut Dimension) {
    dm.overrides.remove(Dimension::TEXT_INSIDE_BEFORE);
}

/// Home: undo [`keep_text_inside`]. A DIMTIX override it did not set, or one changed since, stays.
pub(super) fn home_text_inside(dm: &mut Dimension) {
    let Some(before) = dm.overrides.remove(Dimension::TEXT_INSIDE_BEFORE) else { return };
    match take_text_inside(dm) {
        Some(now) if now != json!(true) => {
            dm.overrides.insert("textInside".into(), now);
        }
        Some(_) if !before.is_null() => {
            dm.overrides.insert("textInside".into(), before);
        }
        _ => {}
    }
}

/// The direction of a linear or aligned dimension line, independent of its extension lines.
fn dimension_line_direction(dimension: &Dimension) -> Option<Vec2> {
    match dimension.kind {
        DimKind::Linear { rotation } => Some(Vec2::from_angle(rotation)),
        DimKind::Aligned => Some((dimension.p14.xy() - dimension.p13.xy()).normalized()),
        _ => None,
    }
    .filter(|dir| *dir != Vec2::ZERO && dir.is_finite())
}

struct AngularArc {
    vertex: Vec3,
    point: Vec3,
    radius: f64,
}

/// Read the vertex and the movable arc point without changing the angular dimension's legs.
fn angular_arc(dimension: &Dimension) -> Option<AngularArc> {
    let (vertex, point) = match dimension.kind {
        DimKind::Angular3P => (dimension.p15, dimension.defpt),
        DimKind::Angular => {
            // For a two-line dimension, defpt belongs to the second line and p16 places the arc.
            let (vertex, first, second) =
                cadcraft_geom::line_line_infinite(dimension.p13.xy(), dimension.p14.xy(), dimension.defpt.xy(), dimension.p15.xy())?;
            let first_z = dimension.p13.z + first * (dimension.p14.z - dimension.p13.z);
            let second_z = dimension.defpt.z + second * (dimension.p15.z - dimension.defpt.z);
            if !first_z.is_finite() || !second_z.is_finite() || (first_z - second_z).abs() > cadcraft_geom::EPS {
                return None;
            }
            (vertex.to3(first_z), dimension.p16)
        }
        _ => return None,
    };
    let radius = vertex.xy().dist(point.xy());
    (vertex.is_finite() && point.is_finite() && radius.is_finite() && radius > cadcraft_geom::EPS).then_some(AngularArc { vertex, point, radius })
}

/// DIMSPACE's answer: how many dimensions it spaced, and how many it left as they are.
fn spaced(n: usize, left_out: &LeftOut) -> Value {
    let mut r = json!({ "spaced": n });
    left_out.add_to(&mut r, n);
    r
}

/// The distances from the base line that DIMSPACE gives the dimensions it may move: `free` holds
/// their distances now, nearest first, and the answer is in that order. Each goes `spacing` beyond
/// the line before it. A dimension it may not move (`held`) stays a line of the stack where it is:
/// the ones beyond it, and the ones whose place would reach it or lie less than half a spacing in
/// front of it, are spaced from it, so none is put on it or close in front of it.
fn spaced_places(free: &[f64], held: &[f64], spacing: f64) -> Vec<f64> {
    // A spacing of 0 puts them all on the base line, whatever else is there.
    if spacing <= cadcraft_geom::EPS {
        return vec![0.0; free.len()];
    }
    let mut held = held.to_vec();
    held.sort_by(f64::total_cmp);
    let (mut line, mut next) = (0.0, 0);
    free.iter()
        .map(|&now| {
            // One pass over `held` serves all of `free`: it is nearest first and `line` only moves
            // out, so a line at or before `line` is behind for good, and past the first one that is
            // out of reach they all are.
            while let Some(&h) = held.get(next) {
                if h > line {
                    // Beyond the next place, and by half a spacing or more, it leaves that place free.
                    let place = line + spacing;
                    let (on_it, close) = (h <= place + cadcraft_geom::EPS, h < place + spacing / 2.0 - cadcraft_geom::EPS);
                    if h > now && !on_it && !close {
                        break;
                    }
                    line = h;
                }
                next += 1;
            }
            line += spacing;
            line
        })
        .collect()
}

fn space_angular_dimensions(
    s: &mut Session,
    base: Handle,
    dimension: &Dimension,
    handles: &[Handle],
    held: &[Handle],
    spacing: f64,
    left_out: &LeftOut,
) -> Result<Value> {
    let base_arc = angular_arc(dimension).ok_or_else(|| bad("dimspace", "base dimension has no valid angular arc"))?;
    let drawing = s.doc()?;
    let space =
        drawing.space_of(base).and_then(|owner| drawing.space(&owner)).ok_or_else(|| bad("dimspace", "base dimension has no drawing space"))?;
    let arc_of = |handle: &Handle| {
        let EntityKind::Dimension(target) = &space.get(*handle)?.kind else { return None };
        let arc = angular_arc(target)?;
        ((arc.vertex - base_arc.vertex).len() <= cadcraft_geom::EPS).then_some(arc)
    };
    let mut arcs: Vec<_> = handles.iter().filter_map(|handle| Some((*handle, arc_of(handle)?))).collect();
    if arcs.is_empty() {
        return Ok(spaced(0, left_out));
    }
    arcs.sort_by(|(_, a), (_, b)| a.radius.total_cmp(&b.radius));
    // The arcs it may not move keep their radius, and no other arc is put on one.
    let beyond_base = |arc: &AngularArc| arc.radius - base_arc.radius;
    let held: Vec<f64> = held.iter().filter_map(arc_of).map(|arc| beyond_base(&arc)).collect();
    let places = spaced_places(&arcs.iter().map(|(_, arc)| beyond_base(arc)).collect::<Vec<_>>(), &held, spacing);

    // Keep each arc in its original quadrant and validate the whole edit before touching the drawing.
    let placements = arcs
        .into_iter()
        .zip(places)
        .map(|((handle, arc), place)| {
            let radius = base_arc.radius + place;
            let direction = (arc.point.xy() - arc.vertex.xy()) / arc.radius;
            let point = (arc.vertex.xy() + direction * radius).to3(arc.point.z);
            point.is_finite().then_some((handle, point)).ok_or_else(|| bad("dimspace", "spacing places a dimension outside the drawing range"))
        })
        .collect::<Result<Vec<_>>>()?;
    let drawing = s.doc_mut()?;
    for &(handle, point) in &placements {
        drawing.modify_entity(handle, |entity| {
            if let EntityKind::Dimension(target) = &mut entity.kind {
                if matches!(target.kind, DimKind::Angular) {
                    target.p16 = point;
                } else {
                    target.defpt = point;
                }
                target.user_text_pos = false;
                target.block = None;
            }
        })?;
    }
    Ok(spaced(placements.len(), left_out))
}

/// DIMSPACE: equal spacing of parallel linear dimensions or angular dimensions with a common vertex.
/// [Auto spacing](https://help.autodesk.com/cloudhelp/2023/ENU/AutoCAD-LT-MAC/files/GUID-18DF8B02-3E43-4531-ACE0-75FA7161F209.htm)
/// uses twice the base dimension's text height.
pub(super) fn run_dimspace(s: &mut Session, p: &Value) -> Result<Value> {
    let base = hex_param(p, "base").ok_or_else(|| bad("dimspace", "`base` dimension is required"))?;
    // The base is only read, so it may be on a locked layer; the others are moved.
    let others: Vec<Handle> = dims_of(s, &targets(s, p)?).into_iter().filter(|h| *h != base).collect();
    let (hs, left_out) = LeftOut::split_dimensions(s, others.clone())?;
    // The ones it may not move stay where they are, and no other dimension is put on one.
    let movable: std::collections::HashSet<Handle> = hs.iter().copied().collect();
    let held: Vec<Handle> = others.into_iter().filter(|h| !movable.contains(h)).collect();
    let d = s.doc()?;
    let Some(EntityKind::Dimension(b)) = d.entity(base).map(|e| e.kind.clone()) else { return Err(bad("dimspace", "`base` is not a dimension")) };
    let spacing = p.get("spacing").and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or_else(|| {
        let st = d.dim_style(&b.style).cloned().unwrap_or_default().with_overrides(&b.overrides);
        let text_height = d
            .text_style(&st.text_style)
            .map(|style| style.height)
            .filter(|height| height.is_finite() && *height > 0.0)
            .unwrap_or_else(|| st.text_height * st.effective_scale(d.header.f64("DIMSCALE", 1.0)));
        2.0 * text_height
    });
    if matches!(b.kind, DimKind::Angular | DimKind::Angular3P) {
        return space_angular_dimensions(s, base, &b, &hs, &held, spacing, &left_out);
    }
    let dir = dimension_line_direction(&b).ok_or_else(|| bad("dimspace", "base must be a linear, aligned, or angular dimension"))?;
    let n = dir.perp();
    let base_off = (b.defpt.xy() - b.p13.xy()).dot(n);
    let side = if base_off >= 0.0 { 1.0 } else { -1.0 };
    // Order the others by their current distance from the base line.
    let beyond_base = |h: &Handle| match d.entity(*h).map(|e| &e.kind) {
        Some(EntityKind::Dimension(o)) if dimension_line_direction(o).is_some_and(|target| dir.cross(target).abs() <= cadcraft_geom::EPS) => {
            Some((o.defpt.xy() - b.defpt.xy()).dot(n) * side)
        }
        _ => None,
    };
    let mut others: Vec<(Handle, f64)> = hs.iter().filter_map(|h| Some((*h, beyond_base(h)?))).collect();
    if others.is_empty() {
        return Ok(spaced(0, &left_out));
    }
    others.sort_by(|a, c| a.1.total_cmp(&c.1));
    let held: Vec<f64> = held.iter().filter_map(beyond_base).collect();
    let places = spaced_places(&others.iter().map(|o| o.1).collect::<Vec<_>>(), &held, spacing);
    let line_pt = b.defpt.xy();
    let dm = s.doc_mut()?;
    for ((h, _), place) in others.iter().zip(places) {
        let target = line_pt + n * (side * place);
        dm.modify_entity(*h, |e| {
            if let EntityKind::Dimension(o) = &mut e.kind {
                let cur = o.defpt.xy();
                let moved = cur + n * (target - cur).dot(n);
                o.defpt = v3(moved);
                o.user_text_pos = false;
                o.block = None;
            }
        })?;
    }
    Ok(spaced(others.len(), &left_out))
}

/// DIMSPACE at the command line: select the base dimension, select the dimensions to space, then
/// the spacing (Enter or Auto uses the base dimension's text height).
#[derive(Default)]
pub(super) struct DimSpaceM {
    base: Option<Handle>,
    sel: SelectPhase,
    spacing_phase: bool,
}

impl DimSpaceM {
    fn apply(&self, s: &mut Session, base: Handle, spacing: Option<f64>) -> Result<Step> {
        let mut p = serde_json::Map::new();
        p.insert("base".into(), json!(base.hex()));
        p.insert("handles".into(), json!(self.sel.picked.iter().map(|h| h.hex()).collect::<Vec<_>>()));
        if let Some(v) = spacing {
            p.insert("spacing".into(), json!(v));
        }
        let r = run_dimspace(s, &Value::Object(p))?;
        s.set_selection(Vec::new());
        s.echo(format!("{} dimension(s) spaced.", r.get("spaced").and_then(Value::as_u64).unwrap_or(0)));
        if let Some(m) = r.get("message").and_then(Value::as_str) {
            s.echo(m.to_string());
        }
        Ok(Step::Done)
    }
}

impl Interactive for DimSpaceM {
    fn name(&self) -> &'static str {
        "DIMSPACE"
    }
    fn begin(&mut self, _s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::single();
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.spacing_phase {
            return Prompt::new("Enter value", Accept::NUMBER).kw(&["Auto"]).default("Auto");
        }
        if self.base.is_none() {
            return Prompt::new("Select base dimension", Accept::SELECT);
        }
        Prompt::new("Select dimensions to space", Accept::SELECT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.spacing_phase {
            let Some(base) = self.base else { return Ok(Step::Cancel) };
            return match i {
                Input::Enter => self.apply(s, base, None),
                Input::Keyword(k) | Input::Text(k) if k.trim().eq_ignore_ascii_case("a") || k.trim().eq_ignore_ascii_case("auto") => {
                    self.apply(s, base, None)
                }
                Input::Text(t) => match crate::cmd::machines::number(&t).filter(|v| v.is_finite() && *v >= 0.0) {
                    Some(v) => self.apply(s, base, Some(v)),
                    None => {
                        s.echo("Requires a non-negative number or Auto.");
                        Ok(Step::Continue)
                    }
                },
                _ => Ok(Step::Continue),
            };
        }
        match self.sel.feed(s, &i)? {
            SelOutcome::More => Ok(Step::Continue),
            SelOutcome::Empty => Ok(Step::Done),
            SelOutcome::Done(hs) => {
                if self.base.is_none() {
                    match hs.first().copied().filter(|h| !dims_of(s, &[*h]).is_empty()) {
                        Some(b) => {
                            self.base = Some(b);
                            self.sel = SelectPhase::default();
                        }
                        None => {
                            s.refuse("Select a dimension.");
                            self.sel = SelectPhase::single();
                        }
                    }
                } else {
                    self.sel.picked = hs;
                    self.spacing_phase = true;
                }
                Ok(Step::Continue)
            }
        }
    }
}

/// DIMOVERRIDE at the command line: variable, value (repeat), Enter, then select dimensions.
pub(super) struct OverrideM {
    vars: serde_json::Map<String, Value>,
    var: Option<String>,
    clear: bool,
    selecting: Option<crate::cmd::machines::SelectPhase>,
}

impl OverrideM {
    pub(super) fn new(_s: &Session) -> Self {
        OverrideM { vars: serde_json::Map::new(), var: None, clear: false, selecting: None }
    }
    fn apply(&self, s: &mut Session, hs: Vec<Handle>) -> Result<Step> {
        let mut p = self.vars.clone();
        p.insert("handles".into(), json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>()));
        if self.clear {
            p.insert("clear".into(), json!(true));
        }
        let r = crate::cmd::props::dim_and_leader_override(s, &Value::Object(p))?;
        s.echo(format!("{} object(s) changed.", r.get("changed").and_then(Value::as_u64).unwrap_or(0)));
        // A variable it refused (an unusable value) is named, not left to look as taken.
        let ignored: Vec<&str> = r.get("ignored").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        if !ignored.is_empty() {
            s.echo(format!("Not taken: {}.", ignored.join(", ")));
        }
        if let Some(m) = r.get("message").and_then(Value::as_str) {
            s.echo(m.to_string());
        }
        let ignored = r.get("ignored").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let ignored: Vec<String> = ignored.map(str::to_ascii_uppercase).collect();
        if !ignored.is_empty() {
            s.echo(format!("Ignored invalid value for: {}.", ignored.join(", ")));
        }
        Ok(Step::Done)
    }
}

impl Interactive for OverrideM {
    fn name(&self) -> &'static str {
        "DIMOVERRIDE"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if let Some(sel) = &self.selecting {
            return sel.prompt();
        }
        match &self.var {
            Some(v) => Prompt::new(format!("Enter new value for dimension variable {}", v.to_ascii_uppercase()), Accept::TEXT),
            None => Prompt::new("Enter dimension variable name to override", Accept::TEXT).kw(&["Clear overrides"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(sel) = &mut self.selecting {
            return match sel.feed(s, &i)? {
                crate::cmd::machines::SelOutcome::More => Ok(Step::Continue),
                crate::cmd::machines::SelOutcome::Empty => Ok(Step::Done),
                crate::cmd::machines::SelOutcome::Done(hs) => self.apply(s, hs),
            };
        }
        match (self.var.take(), i) {
            (None, Input::Keyword(k)) if k.starts_with("Clear") => {
                self.clear = true;
                self.selecting = Some(crate::cmd::machines::SelectPhase::default());
            }
            (None, Input::Text(t)) => {
                let t = t.trim().to_string();
                if t.eq_ignore_ascii_case("c") {
                    self.clear = true;
                    self.selecting = Some(crate::cmd::machines::SelectPhase::default());
                } else if cadcraft_doc::DimStyle::field_name(&t).is_some() {
                    self.var = Some(t);
                } else {
                    s.echo(format!("Unknown dimension variable \"{t}\"."));
                }
            }
            (None, Input::Enter) => {
                if self.vars.is_empty() {
                    return Ok(Step::Cancel);
                }
                self.selecting = Some(crate::cmd::machines::SelectPhase::default());
            }
            (Some(v), Input::Text(t)) => {
                let val = t.trim().parse::<f64>().map(|x| json!(x)).unwrap_or_else(|_| json!(t.trim()));
                // The value entered last is the one taken: it replaces one given before under
                // another spelling (`arrowsize`, `DIMASZ`), which the map would otherwise keep
                // and might prefer, being ordered by name.
                let field = cadcraft_doc::DimStyle::field_name(&v);
                self.vars.retain(|k, _| cadcraft_doc::DimStyle::field_name(k) != field);
                self.vars.insert(v, val);
            }
            (Some(v), _) => self.var = Some(v),
            _ => {}
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _s: &Session, _c: Vec2) -> Vec<EntityKind> {
        Vec::new()
    }
}
