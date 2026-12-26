use super::{
    Accept, EntityKind, Handle, Input, Interactive, Line, Prompt, Result, Session, Step, Value, Vec2, added, bad, curves, json, line, other,
    point_req, targets,
};
use cadcraft_doc::LwPolyline;
use cadcraft_geom::{EPS, bulge_to_arc};

// =====================================================================================
// CENTERMARK / CENTERLINE
// =====================================================================================

/// Add a line on the CENTER linetype (loading it from the standard library when missing).
fn add_center_line(s: &mut Session, a: Vec2, b: Vec2) -> Result<Handle> {
    let d = s.doc_mut()?;
    if d.linetype("CENTER").is_none()
        && let Some(lt) = cadcraft_doc::library::standard_linetypes_for(d).into_iter().find(|l| l.name == "CENTER")
    {
        d.linetypes.push(lt);
    }
    let h = s.add_entity(line(a, b))?;
    s.doc_mut()?.modify_entity(h, |e| e.common.linetype = "CENTER".into())?;
    Ok(h)
}

fn center_ext(s: &Session) -> f64 {
    let d = s.try_doc();
    let metric = d.is_some_and(|d| d.header.i64("MEASUREMENT", 0) == 1);
    d.map(|d| d.header.f64("CENTEREXE", if metric { 3.5 } else { 0.12 })).unwrap_or(0.12)
}

fn center_mark(s: &mut Session, h: Handle) -> Result<Vec<String>> {
    let e = curves::entity(s, h)?;
    let (c, r) = match &e.kind {
        EntityKind::Circle(c) => (c.center.xy(), c.radius),
        EntityKind::Arc(a) => (a.center.xy(), a.radius),
        _ => return Err(other("Select a circle or arc.")),
    };
    let ext = r + center_ext(s);
    let h1 = add_center_line(s, c - Vec2::X * ext, c + Vec2::X * ext)?;
    let h2 = add_center_line(s, c - Vec2::Y * ext, c + Vec2::Y * ext)?;
    Ok(vec![h1.hex(), h2.hex()])
}

/// Keep each span's source bulge alongside its chord, including the closing span.
fn polyline_edges(polyline: &LwPolyline) -> impl Iterator<Item = (Line, f64)> + '_ {
    let vertices = &polyline.vertices;
    let count = if polyline.closed { vertices.len() } else { vertices.len().saturating_sub(1) };
    vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .take(count)
        .filter(|(start, end)| !(start.p.near(end.p, EPS) && start.bulge.abs() < 1e-12))
        .map(|(start, end)| (Line::new(start.p, end.p), start.bulge))
}

fn center_line_source(s: &Session, handle: Handle, pick: Option<Vec2>) -> Result<Line> {
    let kind = &s.doc()?.entity(handle).ok_or_else(|| other("no such object"))?.kind;
    let invalid = || other("Select a line or a straight polyline segment.");
    match kind {
        EntityKind::Line(l) => Ok(Line::new(l.a.xy(), l.b.xy())),
        EntityKind::LwPolyline(polyline) => {
            let mut edges = polyline_edges(polyline);
            let edge = match pick {
                Some(point) => edges
                    .map(|(line, bulge)| {
                        let closest = bulge_to_arc(line.a, line.b, bulge).map_or_else(|| line.closest(point), |(arc, _)| arc.closest(point));
                        ((line, bulge), closest.dist(point))
                    })
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(edge, _)| edge),
                None => {
                    let edge = edges.next();
                    if edges.next().is_some() {
                        return Err(other("Specify a pick point for the polyline segment."));
                    }
                    edge
                }
            };
            edge.filter(|(line, bulge)| *bulge == 0.0 && line.len() > EPS).map(|(line, _)| line).ok_or_else(invalid)
        }
        _ => Err(invalid()),
    }
}

fn center_line(s: &mut Session, first: Line, second: Line) -> Result<Handle> {
    let Line { a: a1, b: b1 } = first;
    let Line { a: mut a2, b: mut b2 } = second;
    if (b1 - a1).dot(b2 - a2) < 0.0 {
        std::mem::swap(&mut a2, &mut b2);
    }
    let (st, en) = (a1.mid(a2), b1.mid(b2));
    let dir = (en - st).normalized();
    if dir == Vec2::ZERO {
        return Err(other("The lines do not define a center line."));
    }
    let ext = center_ext(s);
    add_center_line(s, st - dir * ext, en + dir * ext)
}

pub(super) fn run_centermark(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    if hs.is_empty() {
        return Err(bad("centermark", "`handle` or `handles` is required"));
    }
    let mut out = Vec::new();
    for h in hs {
        out.extend(center_mark(s, h)?);
    }
    Ok(json!({ "handles": out }))
}

pub(super) fn run_centerline(s: &mut Session, p: &Value) -> Result<Value> {
    let h1 = curves::handle_param(p, "h1").ok_or_else(|| bad("centerline", "`h1` is required"))?;
    let h2 = curves::handle_param(p, "h2").ok_or_else(|| bad("centerline", "`h2` is required"))?;
    let p1 = p.get("p1").map(|_| point_req("centerline", p, "p1")).transpose()?;
    let p2 = p.get("p2").map(|_| point_req("centerline", p, "p2")).transpose()?;
    let first = center_line_source(s, h1, p1)?;
    let second = center_line_source(s, h2, p2)?;
    added(center_line(s, first, second)?)
}

pub(super) struct CenterM {
    pub(super) first: Option<(Handle, Vec2)>,
    pub(super) mark: bool,
}

impl Interactive for CenterM {
    fn holds_point(&self) -> bool {
        self.first.is_some()
    }
    fn name(&self) -> &'static str {
        if self.mark { "CENTERMARK" } else { "CENTERLINE" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.set_selection(Vec::new());
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (self.mark, self.first) {
            (true, _) => Prompt::new("Select circle or arc to add center mark", Accept::POINT),
            (false, None) => Prompt::new("Select first line", Accept::POINT),
            (false, Some(_)) => Prompt::new("Select second line", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Point(p) => {
                let h = curves::pick_at(s, p).ok_or_else(|| other("*Invalid selection*"))?;
                if self.mark {
                    center_mark(s, h)?;
                    return Ok(Step::Continue);
                }
                match self.first {
                    None => {
                        center_line_source(s, h, Some(p))?;
                        self.first = Some((h, p));
                        Ok(Step::Continue)
                    }
                    Some((h1, p1)) => {
                        let first = center_line_source(s, h1, Some(p1))?;
                        let second = center_line_source(s, h, Some(p))?;
                        center_line(s, first, second)?;
                        Ok(Step::Done)
                    }
                }
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}
