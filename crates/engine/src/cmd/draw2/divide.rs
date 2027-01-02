use super::{
    Accept, Chain, EntityKind, Handle, Input, Interactive, Line, MAX_GEN, Point, Prompt, Result, Session, Step, Value, Vec2, Vec3, bad, bool_or,
    curves, f64_req, json, number, other, point_param, str_param, targets,
};
use cadcraft_doc::Entity;
use cadcraft_geom::Segment;

// =====================================================================================
// DIVIDE / MEASURE
// =====================================================================================

/// A curve to put markers along: its segments as seen from above, and the heights each one starts
/// and ends at. Lengths along it are the curve's own, not those seen from above.
struct Course {
    plan: Chain,
    heights: Vec<(f64, f64)>,
}

impl Course {
    fn of(e: &Entity) -> Option<Course> {
        let spans: Vec<(Vec3, Vec3)> = match &e.kind {
            EntityKind::Line(l) => vec![(l.a, l.b)],
            EntityKind::Polyline3d(p) => {
                let closing = p.points.last().copied().zip(p.points.first().copied()).filter(|_| p.closed);
                p.points.windows(2).filter_map(|w| Some((*w.first()?, *w.get(1)?))).chain(closing).filter(|(a, b)| (*a - *b).len() > 1e-15).collect()
            }
            // The others lie flat.
            kind => {
                let plan = Chain::of(kind)?;
                let z = match kind {
                    EntityKind::Circle(c) => c.center.z,
                    EntityKind::Ellipse(e) => e.center.z,
                    _ => curves::end_heights(e).0,
                };
                return Some(Course { heights: vec![(z, z); plan.segs.len()], plan });
            }
        };
        let segs = spans.iter().map(|(a, b)| Segment::Line(Line::new(a.xy(), b.xy()))).collect();
        let closed = matches!(&e.kind, EntityKind::Polyline3d(p) if p.closed);
        (!spans.is_empty()).then(|| Course { plan: Chain { segs, closed }, heights: spans.iter().map(|(a, b)| (a.z, b.z)).collect() })
    }

    /// The length along the curve to the end of each segment.
    fn end_lengths(&self) -> Vec<f64> {
        self.plan
            .segs
            .iter()
            .zip(&self.heights)
            .scan(0.0, |acc, (s, (z0, z1))| {
                *acc += s.len().hypot(z1 - z0);
                Some(*acc)
            })
            .collect()
    }

    /// The point at length `d` along the curve, and its direction seen from above. `ends` is
    /// [`Self::end_lengths`].
    fn at(&self, ends: &[f64], d: f64) -> Option<Marker> {
        let (i, start) = curves::span_at(ends, d);
        let (i, t) = match ends.get(i) {
            Some(end) => (i, ((d - start) / (end - start)).clamp(0.0, 1.0)),
            None => (ends.len().checked_sub(1)?, 1.0),
        };
        let (s, (z0, z1)) = (self.plan.segs.get(i)?, self.heights.get(i)?);
        Some((s.at(t).to3(z0 + (z1 - z0) * t), s.tangent(t)))
    }

    fn reversed(&self) -> Course {
        Course { plan: self.plan.reversed(), heights: self.heights.iter().rev().map(|&(z0, z1)| (z1, z0)).collect() }
    }
}

/// Where a marker goes, and the direction of the curve there, seen from above.
type Marker = (Vec3, Vec2);

fn course_of(s: &Session, h: Handle) -> Result<Course> {
    Course::of(&curves::entity(s, h)?).ok_or_else(|| other("Cannot divide/measure that object."))
}

fn place_markers(s: &mut Session, at: &[Marker], block: Option<&str>, align: bool) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (p, t) in at {
        let h = match block {
            Some(b) => {
                let h = crate::cmd::blocks::insert(s, b, p.xy(), 1.0, if align { t.angle() } else { 0.0 }, &serde_json::Map::new())?;
                // As in AutoCAD, a marker leaves out the block's variable attributes.
                s.doc_mut()?.modify_entity(h, |e| {
                    if let EntityKind::Insert(i) = &mut e.kind {
                        i.attribs.clear();
                        i.insert.z = p.z;
                    }
                })?;
                h
            }
            None => s.add_entity(EntityKind::Point(Point { p: *p, angle: 0.0 }))?,
        };
        out.push(h.hex());
    }
    Ok(out)
}

fn check_block(s: &Session, b: Option<&str>) -> Result<()> {
    if let Some(b) = b
        && s.doc()?.block(b).is_none()
    {
        return Err(other(format!("Block \"{b}\" not found.")));
    }
    Ok(())
}

fn divide_points(c: &Course, n: usize) -> Vec<Marker> {
    let ends = c.end_lengths();
    let l = ends.last().copied().unwrap_or(0.0);
    let range = if c.plan.closed { 0..n } else { 1..n };
    range.filter_map(|i| c.at(&ends, l * i as f64 / n as f64)).collect()
}

fn measure_points(c: &Course, step: f64) -> Vec<Marker> {
    let ends = c.end_lengths();
    let l = ends.last().copied().unwrap_or(0.0);
    let mut out = Vec::new();
    let mut k = 1usize;
    while (k as f64) * step < l - 1e-9 && out.len() < MAX_GEN {
        let d = k as f64 * step;
        out.extend(c.at(&ends, d));
        k += 1;
    }
    out
}

pub(super) fn run_divide(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("divide", "`handle` is required"))?;
    let n = p.get("segments").and_then(Value::as_u64).ok_or_else(|| bad("divide", "`segments` (2..32767) is required"))?;
    if !(2..=32767).contains(&n) {
        return Err(bad("divide", "segments must be 2..32767"));
    }
    let block = str_param(p, "block").map(str::to_string);
    check_block(s, block.as_deref())?;
    let c = course_of(s, h)?;
    let pts = divide_points(&c, n as usize);
    let hs = place_markers(s, &pts, block.as_deref(), bool_or(p, "align", true))?;
    Ok(json!({ "handles": hs }))
}

pub(super) fn run_measure(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("measure", "`handle` is required"))?;
    let step = f64_req("measure", p, "length")?;
    let mut c = course_of(s, h)?;
    if step.is_nan() || step <= 0.0 || c.end_lengths().last().copied().unwrap_or(0.0) / step > MAX_GEN as f64 {
        return Err(bad("measure", "length must be positive (and not tiny)"));
    }
    let block = str_param(p, "block").map(str::to_string);
    check_block(s, block.as_deref())?;
    // AutoCAD measures from the end the pick is nearer by the curve's parameter (segment index
    // plus the fraction along it), not by distance: an open curve from its end once the pick is
    // halfway or further, a closed one from its first vertex, backwards from halfway on. A
    // circle always runs counterclockwise from angle 0.
    if let Some(from) = point_param(p, "from") {
        let past_half = match curves::entity(s, h)?.kind {
            EntityKind::Circle(_) => false,
            // At an arc's centre, where a bare name given from AutoLISP stands (its DXF group 10
            // point), every point of it is as near: AutoCAD measures from its end.
            EntityKind::Arc(a) if from.dist(a.center.xy()) <= a.radius * 1e-9 => true,
            // A spline by its own parameter: its tessellation drops zero-length pieces, so the
            // segment count is not the spline's parameter range.
            EntityKind::Spline(sp) => {
                let (lo, hi) = sp.domain();
                curves::spline_param_of(&sp, from) >= (lo + hi) / 2.0
            }
            // Polylines by their vertices, coincident ones included (one parameter unit each,
            // as in AutoCAD), which the chain drops.
            EntityKind::LwPolyline(pl) => {
                let n = pl.vertices.len();
                let spans: Vec<_> = (0..if pl.closed { n } else { n.saturating_sub(1) })
                    .filter_map(|i| Some((pl.vertices.get(i)?.p, pl.vertices.get((i + 1) % n)?.p, pl.vertices.get(i)?.bulge)))
                    .collect();
                curves::vertex_param_of(&spans, from) >= spans.len() as f64 / 2.0
            }
            EntityKind::Polyline3d(pl) => {
                let n = pl.points.len();
                let spans: Vec<_> = (0..if pl.closed { n } else { n.saturating_sub(1) })
                    .filter_map(|i| Some((pl.points.get(i)?.xy(), pl.points.get((i + 1) % n)?.xy(), 0.0)))
                    .collect();
                curves::vertex_param_of(&spans, from) >= spans.len() as f64 / 2.0
            }
            _ => c.plan.param_of(from) >= c.plan.segs.len() as f64 / 2.0,
        };
        if past_half {
            c = c.reversed();
        }
    }
    let pts = measure_points(&c, step);
    let hs = place_markers(s, &pts, block.as_deref(), bool_or(p, "align", true))?;
    Ok(json!({ "handles": hs }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DivPhase {
    Object,
    Value,
    BlockName,
    Align,
}

pub(super) struct DivideM {
    measure: bool,
    obj: Option<(Handle, Vec2)>,
    phase: DivPhase,
    block: Option<String>,
    align: bool,
}

impl DivideM {
    pub(super) fn new(measure: bool) -> Self {
        DivideM { measure, obj: None, phase: DivPhase::Object, block: None, align: true }
    }

    /// The JSON form's parameters for the picked object, before the count or length.
    fn params(&self, h: Handle, pick: Vec2) -> Value {
        let mut params = json!({ "handle": h.hex(), "align": self.align, "from": [pick.x, pick.y] });
        if let Some(b) = &self.block {
            params["block"] = json!(b);
        }
        params
    }
}

impl Interactive for DivideM {
    fn name(&self) -> &'static str {
        if self.measure { "MEASURE" } else { "DIVIDE" }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.phase {
            DivPhase::Object => Prompt::new(if self.measure { "Select object to measure" } else { "Select object to divide" }, Accept::POINT),
            DivPhase::Value => {
                let m = if self.measure { "Specify length of segment" } else { "Enter the number of segments" };
                let p = Prompt::new(m, if self.measure { Accept::POINT_OR_NUMBER } else { Accept::NUMBER });
                let p = if self.measure { p.base_opt(self.obj.map(|o| o.1)) } else { p };
                if self.block.is_some() { p } else { p.kw(&["Block"]) }
            }
            DivPhase::BlockName => Prompt::new("Enter name of block to insert", Accept::TEXT).quoted_name(),
            DivPhase::Align => Prompt::new("Align block with object?", curves::KW).kw(&["Yes", "No"]).default("Y"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.phase, i) {
            (DivPhase::Object, Input::Point(p)) => {
                let h = curves::pick_at(s, p).ok_or_else(|| other("*Invalid selection*"))?;
                course_of(s, h)?;
                self.obj = Some((h, p));
                self.phase = DivPhase::Value;
                Ok(Step::Continue)
            }
            (DivPhase::Value, Input::Keyword(k)) if k == "Block" => {
                self.phase = DivPhase::BlockName;
                Ok(Step::Continue)
            }
            (DivPhase::BlockName, Input::Text(t) | Input::Keyword(t)) => {
                let name = t.trim().to_string();
                check_block(s, Some(&name))?;
                self.block = Some(name);
                self.phase = DivPhase::Align;
                Ok(Step::Continue)
            }
            (DivPhase::Align, Input::Keyword(k) | Input::Text(k)) => {
                self.align = !k.trim().to_ascii_lowercase().starts_with('n');
                self.phase = DivPhase::Value;
                Ok(Step::Continue)
            }
            (DivPhase::Align, Input::Enter) => {
                self.phase = DivPhase::Value;
                Ok(Step::Continue)
            }
            (DivPhase::Value, inp @ (Input::Text(_) | Input::Point(_))) if self.measure => {
                let Some((h, pick)) = self.obj else { return Ok(Step::Cancel) };
                let v = match inp {
                    Input::Text(t) => number(&t).ok_or_else(|| other("Requires a number."))?,
                    Input::Point(q) => pick.dist(q),
                    _ => return Ok(Step::Continue),
                };
                let mut params = self.params(h, pick);
                params["length"] = json!(v);
                run_measure(s, &params)?;
                Ok(Step::Done)
            }
            (DivPhase::Value, inp) if !self.measure => {
                // A whole number as typed: AutoCAD 2024 takes +5 and 05 here and refuses 5.0, 5.,
                // 1e1, 4.5, 1, 32768, x, Enter and a point, naming the Block keyword while the
                // prompt still offers it (measured).
                let n = match inp {
                    Input::Text(t) => t.trim().parse::<u64>().ok().filter(|n| (2..=32767).contains(n)),
                    _ => None,
                }
                .ok_or_else(|| {
                    other(if self.block.is_some() {
                        "Requires an integer between 2 and 32767."
                    } else {
                        "Requires an integer between 2 and 32767, or option keyword."
                    })
                })?;
                let Some((h, pick)) = self.obj else { return Ok(Step::Cancel) };
                let mut params = self.params(h, pick);
                params["segments"] = json!(n);
                run_divide(s, &params)?;
                Ok(Step::Done)
            }
            (_, Input::Enter) => Ok(Step::Cancel),
            _ => Err(other("Invalid input.")),
        }
    }
}
