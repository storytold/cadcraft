use super::{
    Accept, Circle, EntityKind, Handle, Input, Interactive, Prompt, Result, Session, Step, TanObj, Value, Vec2, added, bad, circle, curves, f64_req,
    line, number, other, point_param, point_req, raised,
};
use crate::cmd::inquiry::fmt_d;
use cadcraft_doc::Entity;
use std::sync::Arc as Shared;

pub(super) fn run_circle_variant(s: &mut Session, p: &Value) -> Result<Value> {
    let c = if let (Some(c), Some(d)) = (point_param(p, "center"), p.get("diameter").and_then(Value::as_f64)) {
        Circle::new(c, d / 2.0)
    } else if let (Some(a), Some(b)) = (point_param(p, "p1"), point_param(p, "p2")) {
        match point_param(p, "p3") {
            Some(c3) => Circle::from_3_points(a, b, c3).ok_or_else(|| bad("circle", "points are collinear"))?,
            None => Circle::from_2_points(a, b),
        }
    } else {
        return Err(bad("circle", "give {center, diameter}, {p1, p2} or {p1, p2, p3}"));
    };
    if !(c.radius > 1e-12 && c.radius.is_finite()) {
        return Err(bad("circle", "radius must be positive"));
    }
    let h = s.add_entity(circle(c.center, c.radius))?;
    s.doc_mut()?.header.set_f64("CIRCLERAD", c.radius);
    added(h)
}

// ---------------- tangent circles ----------------

pub(super) fn tan_obj(s: &Session, h: Handle, pick: Vec2) -> Result<TanObj> {
    let e = curves::entity(s, h)?;
    TanObj::from_kind(&e.kind, pick).ok_or_else(|| other("Select a line, circle, arc or polyline segment."))
}

pub(super) fn pick_pair(cmd: &str, p: &Value, hk: &str, pk: &str) -> Result<(Handle, Vec2)> {
    let h = curves::handle_param(p, hk).ok_or_else(|| bad(cmd, format!("`{hk}` is required")))?;
    let q = point_req(cmd, p, pk)?;
    Ok((h, q))
}

pub(super) fn run_circle_ttr(s: &mut Session, p: &Value) -> Result<Value> {
    let (h1, p1) = pick_pair("circle.ttr", p, "h1", "p1")?;
    let (h2, p2) = pick_pair("circle.ttr", p, "h2", "p2")?;
    let r = f64_req("circle.ttr", p, "radius")?;
    let c = curves::ttr(tan_obj(s, h1, p1)?, p1, tan_obj(s, h2, p2)?, p2, r).ok_or_else(|| other("Circle does not exist."))?;
    let h = s.add_entity(circle(c.center, c.radius))?;
    s.doc_mut()?.header.set_f64("CIRCLERAD", c.radius);
    added(h)
}

pub(super) fn run_circle_ttt(s: &mut Session, p: &Value) -> Result<Value> {
    let (h1, p1) = pick_pair("circle.ttt", p, "h1", "p1")?;
    let (h2, p2) = pick_pair("circle.ttt", p, "h2", "p2")?;
    let (h3, p3) = pick_pair("circle.ttt", p, "h3", "p3")?;
    let objs = [(tan_obj(s, h1, p1)?, p1), (tan_obj(s, h2, p2)?, p2), (tan_obj(s, h3, p3)?, p3)];
    let c = curves::ttt(objs).ok_or_else(|| other("Circle does not exist."))?;
    added(s.add_entity(circle(c.center, c.radius))?)
}

/// Whether every picked object is still in the drawing as it was picked: not erased, and not
/// edited so that the object picked there now differs.
pub(super) fn picks_are_current(s: &Session, picks: &[(Shared<Entity>, (TanObj, Vec2))]) -> bool {
    let Some(space) = s.try_doc().and_then(|d| d.space(&s.space())) else { return false };
    picks.iter().all(|(source, (target, point))| {
        space.get(source.handle).is_some_and(|current| Shared::ptr_eq(source, current) || TanObj::from_kind(&current.kind, *point) == Some(*target))
    })
}

/// TTR (two picks + radius) or TTT (three picks). Also used by CIRCLE's `Ttr` option.
pub(crate) struct TanCircleM {
    radius_mode: bool,
    picks: Vec<(Shared<Entity>, (TanObj, Vec2))>,
    /// The Z of the first pick, which the circle lies at.
    z: f64,
}

impl TanCircleM {
    pub(crate) fn new(radius_mode: bool) -> Self {
        TanCircleM { radius_mode, picks: Vec::new(), z: 0.0 }
    }
}

impl Interactive for TanCircleM {
    fn name(&self) -> &'static str {
        "CIRCLE"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let n = self.picks.len();
        if self.radius_mode {
            match n {
                0 => Prompt::new("Specify point on object for first tangent of circle", Accept::POINT),
                1 => Prompt::new("Specify point on object for second tangent of circle", Accept::POINT),
                _ => {
                    let r = s.try_doc().map(|d| d.header.f64("CIRCLERAD", 0.0)).unwrap_or(0.0);
                    let p = Prompt::new("Specify radius of circle", Accept::POINT_OR_NUMBER).base_opt(self.picks.last().map(|x| x.1.1)).distance();
                    if r > 0.0 { p.default(fmt_d(s, r)) } else { p }
                }
            }
        } else {
            let m = ["Specify first point on circle: _tan to", "Specify second point on circle: _tan to", "Specify third point on circle: _tan to"];
            Prompt::new(m.get(n).copied().unwrap_or(""), Accept::POINT)
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let need = if self.radius_mode { 2 } else { 3 };
        if self.picks.len() < need && matches!(i, Input::Enter) {
            return Ok(Step::Cancel);
        }
        if !self.picks.is_empty() && !picks_are_current(s, &self.picks) {
            self.picks.clear();
            s.refuse("A tangent object changed. Select the objects again.");
            return Ok(Step::Continue);
        }
        if self.picks.len() < need {
            return match i {
                Input::Point(p) => {
                    let source = curves::pick_at(s, p).and_then(|h| s.try_doc()?.entity(h)).cloned().ok_or_else(|| other("*Invalid selection*"))?;
                    let o = tan_obj(s, source.handle, p)?;
                    if self.picks.is_empty() {
                        self.z = s.point_z();
                    }
                    self.picks.push((source, (o, p)));
                    if !self.radius_mode && self.picks.len() == 3 {
                        let (Some(a), Some(b), Some(c)) = (self.picks.first(), self.picks.get(1), self.picks.get(2)) else {
                            return Ok(Step::Cancel);
                        };
                        let c = curves::ttt([a.1, b.1, c.1]).ok_or_else(|| {
                            self.picks.clear();
                            other("Circle does not exist.")
                        })?;
                        s.add_entity(raised(circle(c.center, c.radius), self.z))?;
                        return Ok(Step::Done);
                    }
                    Ok(Step::Continue)
                }
                _ => Err(other("Select an object.")),
            };
        }
        let r = match i {
            Input::Point(p) => self.picks.last().map(|x| x.1.1.dist(p)).unwrap_or(0.0),
            Input::Text(t) => number(&t).ok_or_else(|| other("Requires numeric distance or second point."))?,
            Input::Enter => s.doc()?.header.f64("CIRCLERAD", 0.0),
            _ => return Ok(Step::Continue),
        };
        if r.is_nan() || r <= 0.0 {
            return Err(other("Value must be positive and nonzero."));
        }
        let ((o1, p1), (o2, p2)) = match (self.picks.first(), self.picks.get(1)) {
            (Some(a), Some(b)) => (a.1, b.1),
            _ => return Ok(Step::Cancel),
        };
        match curves::ttr(o1, p1, o2, p2, r) {
            Some(c) => {
                s.add_entity(raised(circle(c.center, c.radius), self.z))?;
                s.doc_mut()?.header.set_f64("CIRCLERAD", r);
                Ok(Step::Done)
            }
            None => {
                s.echo("Circle does not exist.");
                Ok(Step::Done)
            }
        }
    }
    /// While the radius is open: the circle a click at the cursor would draw, and the line from
    /// the second pick whose length is its radius.
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if !self.radius_mode || !picks_are_current(s, &self.picks) {
            return Vec::new();
        }
        let (Some(&(_, (o1, p1))), Some(&(_, (o2, p2)))) = (self.picks.first(), self.picks.get(1)) else {
            return Vec::new();
        };
        let mut out = vec![line(p2, c)];
        out.extend(curves::ttr(o1, p1, o2, p2, p2.dist(c)).map(|k| raised(circle(k.center, k.radius), self.z)));
        out
    }
}
