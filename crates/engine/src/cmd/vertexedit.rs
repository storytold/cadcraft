//! Windowed node editing restricted to an explicit object selection.
use std::collections::BTreeSet;

use super::{CommandSpec, bad, point_req, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("vertexedit", "Edit Selected Vertices", run)
            .menu(&["Modify", "Edit Selected Vertices..."])
            .params("{handles?, delta:[x,y], first:[x,y], second:[x,y]} or replace both corners with vertices:[{handle,index}] (zero-based)")
            .interactive(|s| {
                let hs = checked(s, &Value::Null)?;
                let doc = s.doc()?;
                let originals = hs.iter().filter_map(|h| doc.entity(*h).cloned()).collect();
                Ok(Box::new(Edit { originals, hs, phase: Phase::Select, selected: BTreeSet::new() }))
            }),
    ]
}
fn checked(s: &Session, p: &Value) -> Result<Vec<Handle>> {
    let mut hs = targets(s, p)?;
    hs.sort_unstable();
    hs.dedup();
    if hs.is_empty() {
        return Err(bad("vertexedit", "Select lines or polylines before starting this command"));
    }
    let mut vertex_count = 0usize;
    for h in &hs {
        let e = s.doc()?.entity(*h).ok_or_else(|| bad("vertexedit", "Object no longer exists"))?;
        if !matches!(e.kind, EntityKind::Line(_) | EntityKind::LwPolyline(_) | EntityKind::Polyline3d(_)) {
            return Err(bad("vertexedit", "Only lines and polylines are supported"));
        }
        if s.doc()?.layer(&e.common.layer).is_some_and(|l| l.locked) {
            return Err(bad("vertexedit", "Selection contains a locked layer"));
        }
        // Bound the handles drawn and hit-tested on every interactive frame.
        vertex_count = vertex_count.saturating_add(match &e.kind {
            EntityKind::Line(_) => 2,
            EntityKind::LwPolyline(_) if cadcraft_geom::Mat4::ocs(e.common.extrusion) != cadcraft_geom::Mat4::IDENTITY => {
                return Err(bad("vertexedit", "Cannot edit vertices of a lightweight polyline in a tilted plane"));
            }
            EntityKind::LwPolyline(p) => p.vertices.len(),
            EntityKind::Polyline3d(p) => p.points.len(),
            _ => 0,
        });
        if vertex_count > 50_000 {
            return Err(bad("vertexedit", "Select at most 50000 vertices per operation"));
        }
    }
    Ok(hs)
}
fn apply(s: &mut Session, hs: &[Handle], delta: Vec2, inside: impl Fn(Handle, usize, Vec2) -> bool) -> Result<Value> {
    if !delta.is_finite() {
        return Err(bad("vertexedit", "Points must be finite"));
    }
    let mut count = 0usize;
    let mut edits = Vec::new();
    for h in hs {
        let before = count;
        let mut e = (**s.doc()?.entity(*h).ok_or_else(|| bad("vertexedit", "Object no longer exists"))?).clone();
        let mut move3 = |index: usize, p: &mut cadcraft_geom::Vec3| {
            if inside(*h, index, p.xy()) {
                p.x += delta.x;
                p.y += delta.y;
                count += 1;
            }
        };
        match &mut e.kind {
            EntityKind::Line(l) => {
                move3(0, &mut l.a);
                move3(1, &mut l.b);
            }
            EntityKind::Polyline3d(p) => p.points.iter_mut().enumerate().for_each(|(i, p)| move3(i, p)),
            EntityKind::LwPolyline(p) => {
                for (index, v) in p.vertices.iter_mut().enumerate() {
                    if inside(*h, index, v.p) {
                        v.p += delta;
                        count += 1;
                    }
                }
            }
            _ => {}
        }
        if count == before {
            continue;
        }
        if e.kind.grips().iter().any(|p| !p.is_finite()) {
            return Err(bad("vertexedit", "Displacement exceeds numeric limits"));
        }
        edits.push((*h, e.kind));
    }
    if count == 0 {
        return Err(bad("vertexedit", "No vertices selected"));
    }
    for (h, kind) in edits {
        s.doc_mut()?.modify_entity(h, |entity| entity.kind = kind)?;
    }
    Ok(json!({"vertices":count}))
}
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = checked(s, p)?;
    let delta = point_req("vertexedit", p, "delta")?;
    if let Some(vertices) = p.get("vertices") {
        if p.get("first").is_some() || p.get("second").is_some() {
            return Err(bad("vertexedit", "Choose a window or explicit vertices"));
        }
        let entries = vertices
            .as_array()
            .filter(|entries| entries.len() <= 50_000)
            .ok_or_else(|| bad("vertexedit", "Expected an array of at most 50000 vertices"))?;
        let available: BTreeSet<_> = nodes(s, &hs).into_iter().map(|(h, i, _)| (h, i)).collect();
        let mut selected = BTreeSet::new();
        for entry in entries {
            let h = entry.get("handle").and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)));
            let index = entry.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
            let vertex = h
                .zip(index)
                .filter(|v| available.contains(v))
                .ok_or_else(|| bad("vertexedit", "Vertex is outside the selection or its index is invalid"))?;
            selected.insert(vertex);
        }
        return apply(s, &hs, delta, |h, i, _| selected.contains(&(h, i)));
    }
    let a = point_req("vertexedit", p, "first")?;
    let b = point_req("vertexedit", p, "second")?;
    let area = Bounds2::new(a, b);
    apply(s, &hs, delta, |_, _, p| area.contains(p))
}
struct Edit {
    originals: Vec<std::sync::Arc<cadcraft_doc::Entity>>,
    hs: Vec<Handle>,
    phase: Phase,
    selected: BTreeSet<(Handle, usize)>,
}

#[derive(Clone, Copy)]
enum Phase {
    Select,
    Window(Vec2),
    Toggle(Option<Vec2>),
    Base,
    Destination(Vec2),
}

fn nodes(s: &Session, hs: &[Handle]) -> Vec<(Handle, usize, Vec2)> {
    let mut out = Vec::new();
    for h in hs {
        if let Ok(d) = s.doc()
            && let Some(e) = d.entity(*h)
        {
            let points: Vec<_> = match &e.kind {
                EntityKind::Line(l) => vec![l.a.xy(), l.b.xy()],
                EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| v.p).collect(),
                EntityKind::Polyline3d(p) => p.points.iter().map(|p| p.xy()).collect(),
                _ => Vec::new(),
            };
            out.extend(points.into_iter().enumerate().map(|(index, p)| (*h, index, p)));
        }
    }
    out
}
impl Interactive for Edit {
    fn vertex_markers(&self, s: &Session) -> Vec<(Vec2, bool)> {
        nodes(s, &self.hs).into_iter().map(|(h, i, p)| (p, self.selected.contains(&(h, i)))).collect()
    }
    /// Whether the pending point identifies a vertex directly under the pointer.
    fn picks_raw_vertex(&self) -> bool {
        matches!(self.phase, Phase::Toggle(_))
    }

    fn name(&self) -> &'static str {
        "vertexedit"
    }
    fn prompt(&self, _: &Session) -> Prompt {
        let prompt = |text| Prompt::new(text, Accept::POINT);
        match self.phase {
            Phase::Select if self.selected.is_empty() => prompt("Specify first corner of vertex window").kw(&["Toggle"]),
            Phase::Select => prompt("Select more vertices or press Enter to move them").kw(&["Toggle"]),
            Phase::Window(a) => prompt("Specify opposite corner of vertex window").kw(&["Toggle"]).corner(a),
            Phase::Toggle(_) => prompt("Specify vertex to add or remove"),
            Phase::Base => prompt("Specify displacement base point"),
            Phase::Destination(a) => prompt("Specify displacement destination").base_opt(Some(a)),
        }
    }
    fn input(&mut self, s: &mut Session, input: Input) -> Result<Step> {
        let doc = s.doc()?;
        if self.originals.iter().any(|e| doc.entity(e.handle).is_none_or(|current| !std::sync::Arc::ptr_eq(e, current))) {
            return Err(bad("vertexedit", "Selected objects changed. Restart VERTEXEDIT."));
        }
        match (self.phase, input) {
            (Phase::Select | Phase::Window(_), Input::Keyword(k)) if k == "Toggle" => {
                self.phase = Phase::Toggle(match self.phase {
                    Phase::Window(a) => Some(a),
                    _ => None,
                });
            }
            (Phase::Select | Phase::Window(_), Input::Enter) => {
                if self.selected.is_empty() {
                    s.echo("Select at least one vertex");
                } else {
                    self.phase = Phase::Base;
                }
            }
            (Phase::Select, Input::Point(a)) => self.phase = Phase::Window(a),
            (Phase::Window(a), Input::Point(b)) => {
                let area = Bounds2::new(a, b);
                self.selected.extend(nodes(s, &self.hs).into_iter().filter(|(_, _, q)| area.contains(*q)).map(|(h, i, _)| (h, i)));
                s.echo(format!("Vertices selected: {}", self.selected.len()));
                self.phase = Phase::Select;
            }
            (Phase::Toggle(corner), Input::Point(p)) => {
                let aperture = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
                if let Some((h, i, _)) =
                    nodes(s, &self.hs).into_iter().filter(|(_, _, q)| q.dist(p) <= aperture).min_by(|a, b| a.2.dist(p).total_cmp(&b.2.dist(p)))
                {
                    if !self.selected.remove(&(h, i)) {
                        self.selected.insert((h, i));
                    }
                    s.echo(format!("Vertices selected: {}", self.selected.len()));
                } else {
                    s.echo("No vertex at that point");
                }
                self.phase = corner.map_or(Phase::Select, Phase::Window);
            }
            (Phase::Base, Input::Point(a)) => self.phase = Phase::Destination(a),
            (Phase::Destination(a), Input::Point(b)) => {
                checked(s, &json!({"handles":self.hs.iter().map(|h|h.hex()).collect::<Vec<_>>()}))?;
                let result = apply(s, &self.hs, b - a, |h, i, _| self.selected.contains(&(h, i)))?;
                s.echo(format!("Vertices moved: {}", result["vertices"]));
                return Ok(Step::Done);
            }
            _ => {}
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _: &Session, cursor: Vec2) -> Vec<EntityKind> {
        if let Phase::Window(a) = self.phase {
            let b = cursor;
            let corners = [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y), a];
            return corners.windows(2).map(|w| super::helpers::line(w[0], w[1])).collect();
        }
        Vec::new()
    }
}
