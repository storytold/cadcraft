//! Grips of dynamic block references: `blocks.reference.grips` lists them, `blocks.reference.grip`
//! drags one (one undo step), and [`Session::start_dyn_grip`] starts the drag the UI's click on a
//! grip begins, with the reference re-evaluated under the cursor as its preview. Typing a number
//! at a distance's grip sets the distance, at a rotation grip the angle (degrees).

use cadcraft_doc::color::Color;
use cadcraft_doc::dynblock::{self, GripPart, GripShape};
use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, Lineweight, TagKey, Transparency};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::cmd::griphot::Base;
use crate::cmd::{bad, point_param, str_param};
use crate::{Accept, EngineError, Input, Interactive, PointHeight, Prompt, Result, Running, Session, Step};

/// Most objects one preview draws.
const MAX_PREVIEW: usize = 2000;

/// The grips of a dynamic block reference (an empty list for any other object).
pub(super) fn run_grips(s: &mut Session, p: &Value) -> Result<Value> {
    let h = super::super::curves::handle_param(p, "handle").ok_or_else(|| bad("blocks.reference.grips", "`handle` is required"))?;
    serde_json::to_value(dynblock::grips(s.doc()?, h)).map_err(|e| bad("blocks.reference.grips", e.to_string()))
}

/// Drag a grip of a dynamic block reference to a point (one undo step).
pub(super) fn run_grip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "blocks.reference.grip";
    let h = super::super::curves::handle_param(p, "handle").ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let node = p
        .get("node")
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| bad(cmd, "`node` (a parameter's graph id) is required"))?;
    let part =
        str_param(p, "part").and_then(GripPart::from_name).ok_or_else(|| bad(cmd, "`part` must be base, end, at, basex-endy or basey-endx"))?;
    let to = point_param(p, "to").ok_or_else(|| bad(cmd, "`to` [x, y] is required"))?;
    drag(s, h, node, part, to).map_err(|e| bad(cmd, e))?;
    let properties = dynblock::custom_properties(s.doc()?, h).map(|(_, p)| p).unwrap_or_default();
    Ok(json!({ "properties": properties }))
}

/// Drag grip (`node`, `part`) of reference `h` to `to` in the session's drawing.
fn drag(s: &mut Session, h: Handle, node: i32, part: GripPart, to: Vec2) -> std::result::Result<(), String> {
    if !matches!(s.doc().map_err(|e| e.to_string())?.entity(h).map(|e| &e.kind), Some(EntityKind::Insert(_))) {
        return Err("`handle` is not a block reference".into());
    }
    if super::super::curves::is_locked(s, h) {
        return Err("the reference is on a locked layer".into());
    }
    let mut d = s.doc().map_err(|e| e.to_string())?.clone();
    drag_in(s, &mut d, h, node, part, to)?;
    *s.doc_mut().map_err(|e| e.to_string())? = d;
    Ok(())
}

/// Drag grip (`node`, `part`) of reference `h` to `to` in drawing `d`; an alignment grip aligns
/// the reference with the object at the cursor (within the aperture), as AutoCAD does.
fn drag_in(s: &Session, d: &mut Drawing, h: Handle, node: i32, part: GripPart, to: Vec2) -> std::result::Result<(), String> {
    let alignment = dynblock::reference(d, h)
        .and_then(|r| dynblock::dynamic_block(d, &r.definition))
        .is_some_and(|m| m.parameters.iter().any(|p| p.node == node && matches!(p.kind, dynblock::ParameterKind::Alignment { .. })));
    if !alignment {
        return dynblock::drag_grip(d, h, node, part, to);
    }
    let aperture = s.pixel_size() * s.settings.aperture.max(1.0);
    let near = crate::snap::nearest_with_direction(d, &s.space(), to, aperture, s.viewport_frozen(), h);
    dynblock::align_grip(d, h, node, to, near)
}

/// The properties an object of a block draws with in reference `r`: on layer 0 it is on the
/// reference's layer, and its ByBlock colour, linetype, lineweight and transparency are the
/// reference's (as the renderer draws a block's contents).
fn under(c: &Common, r: &Common) -> Common {
    let mut c = c.clone();
    if c.layer == "0" {
        c.layer.clone_from(&r.layer);
    }
    if c.color == Color::ByBlock {
        c.color = r.color;
    }
    if c.linetype.eq_ignore_ascii_case("ByBlock") {
        c.linetype.clone_from(&r.linetype);
    }
    if c.lineweight == Lineweight::ByBlock {
        c.lineweight = r.lineweight;
    }
    if c.transparency == Transparency::ByBlock {
        c.transparency = r.transparency;
    }
    c
}

/// The reference `h` as drawn in drawing `d`: its block's shown objects placed by it, in the
/// block's order (fills under the outline and text), and its attributes, each with the
/// properties it draws with.
fn drawn(d: &Drawing, h: Handle) -> Vec<Entity> {
    let Some(e) = d.entity(h) else { return Vec::new() };
    let EntityKind::Insert(ins) = &e.kind else { return Vec::new() };
    let Some(b) = d.block(&ins.block) else { return Vec::new() };
    let r = &e.common;
    let m = ins.transform(b.base.xy());
    let mut out: Vec<Entity> = b
        .entities
        .iter()
        .filter(|e| e.common.visible && !matches!(&e.kind, EntityKind::AttDef(_) | EntityKind::Wipeout(_)))
        .take(MAX_PREVIEW)
        .map(|e| {
            let mut kind = e.kind.clone();
            kind.transform(&m);
            Entity { handle: Handle(0), common: under(&e.common, r), kind }
        })
        .collect();
    // An attribute draws with its definition's properties, except those set on it.
    let by_block = Common { layer: "0".into(), color: Color::ByBlock, linetype: "ByBlock".into(), lineweight: Lineweight::ByBlock, ..r.clone() };
    // The block's definitions by tag, gathered once for all the attributes (#1923).
    let defs = b.attdefs_by_tag();
    out.extend(ins.attribs.iter().filter(|a| a.shown()).map(|a| {
        let def = defs.get(&TagKey(&a.tag)).map(|e| &e.common);
        let own = a.props.over(def.unwrap_or(&by_block));
        let mut common = under(&own, r);
        // An attribute set on layer 0 itself stays there; only layer 0 from its definition is
        // the reference's layer.
        if a.props.layer.is_some() {
            common.layer.clone_from(&own.layer);
        }
        let kind = match a.multiline_text() {
            Some(m) => EntityKind::MText(m),
            None => EntityKind::Text(a.text.clone()),
        };
        Entity { handle: Handle(0), common, kind }
    }));
    out
}

/// A dynamic grip being dragged.
struct DynGripEdit {
    handle: Handle,
    node: i32,
    part: GripPart,
    /// Where the grip is, on the reference's plane (the rubber band's start, and what `@` is
    /// measured from).
    from: Base,
    /// The property it changes, and the grip's shape (a typed number sets a distance or angle).
    property: String,
    shape: GripShape,
    /// Where the grip can stop (a value list or increments): tick marks across its travel.
    stops: Vec<(Vec2, Vec2)>,
}

/// Half a tick mark's length, in pixels.
const TICK_PX: f64 = 6.0;

impl Interactive for DynGripEdit {
    fn name(&self) -> &'static str {
        "GRIP"
    }

    fn begin(&mut self, _s: &mut Session) -> Result<Step> {
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        let (msg, accept) = match self.shape {
            GripShape::Linear => ("** STRETCH ** Specify stretch point or distance", Accept::POINT_OR_NUMBER),
            GripShape::Rotation => ("** ROTATE ** Specify rotation point or angle", Accept::POINT_OR_NUMBER),
            GripShape::Alignment => ("Specify point location", Accept::POINT),
            _ => ("** STRETCH ** Specify stretch point", Accept::POINT),
        };
        let p = Prompt::new(msg, accept).kw(&["eXit"]).base(self.from.at);
        // A rotation grip asks for an angle: Dynamic Input shows one angle box.
        if self.shape == GripShape::Rotation { p.angle() } else { p }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let to = match i {
            Input::Point(p) => p,
            Input::Deferred(d) => d.at,
            Input::Text(t) if matches!(self.shape, GripShape::Linear | GripShape::Rotation) => {
                let mut d = s.doc()?.clone();
                dynblock::set_property(&mut d, self.handle, &self.property, t.trim()).map_err(EngineError::Other)?;
                *s.doc_mut()? = d;
                return Ok(Step::Done);
            }
            Input::Keyword(k) if k == "eXit" => return Ok(Step::Done),
            Input::Enter | Input::Cancel => return Ok(Step::Done),
            _ => return Err(EngineError::Other("Requires a point.".into())),
        };
        // After a refused point the next one is measured from the grip again.
        drag(s, self.handle, self.node, self.part, to).inspect_err(|_| s.measure_from(self.from)).map_err(EngineError::Other)?;
        Ok(Step::Done)
    }

    fn modifiers_dropped(&mut self, s: &mut Session) {
        s.measure_from(self.from);
    }

    /// The rubber band from the grip, and ticks at the stops of a value list or increments.
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let half = TICK_PX * s.pixel_size();
        let mut out: Vec<EntityKind> = self
            .stops
            .iter()
            .map(|(at, way)| {
                let n = way.perp() * half;
                crate::cmd::helpers::line(*at - n, *at + n)
            })
            .collect();
        out.push(crate::cmd::helpers::line(self.from.at, c));
        out
    }

    /// A rotation grip's angle at the cursor, as Properties will show it.
    fn live_value(&self, s: &Session, c: Vec2) -> Option<String> {
        if self.shape != GripShape::Rotation {
            return None;
        }
        // A scratch copy: the handles the drag takes must not raise the drawing's floor.
        let mut d = s.doc().ok()?.clone();
        d.detach_floor();
        dynblock::drag_grip(&mut d, self.handle, self.node, self.part, c).ok()?;
        let (_, props) = dynblock::custom_properties(&d, self.handle)?;
        props.into_iter().find(|p| p.name.eq_ignore_ascii_case(&self.property)).map(|p| format!("{}°", p.value))
    }

    /// The reference re-evaluated at the cursor, drawn as it will look (its own colours, so
    /// text stays readable on a filled block).
    fn preview_objects(&self, s: &Session, c: Vec2) -> Vec<Entity> {
        let Ok(d) = s.doc() else { return Vec::new() };
        let mut d = d.clone();
        d.detach_floor();
        match drag_in(s, &mut d, self.handle, self.node, self.part, c) {
            Ok(()) => drawn(&d, self.handle),
            Err(_) => Vec::new(),
        }
    }
}

impl Session {
    /// Start dragging grip `part` of parameter `node` of dynamic block reference `handle` (the
    /// UI's click on a dynamic grip). A list grip (visibility, lookup) or a flip grip has no
    /// drag: the UI offers the choices, or flips, with `blocks.reference.set`.
    pub fn start_dyn_grip(&mut self, handle: Handle, node: i32, part: GripPart) -> Result<()> {
        // The value of an expression the frames are working out answers its prompt before the
        // command it was typed in is cancelled for the grip.
        self.lisp_settle_answer();
        if self.running.is_some() {
            self.cancel();
        }
        let g = dynblock::grips(self.doc()?, handle)
            .into_iter()
            .find(|g| g.node == node && g.part == part)
            .ok_or_else(|| EngineError::Other("no such grip".into()))?;
        if matches!(g.shape, GripShape::List | GripShape::Flip) {
            return Err(EngineError::Other("a list or flip grip is clicked, not dragged".into()));
        }
        let label = if g.shape == GripShape::Rotation { "** ROTATE **" } else { "** STRETCH **" };
        let stops = dynblock::grip_stops(self.doc()?, handle, node, part);
        let z = match self.doc()?.entity(handle).map(|e| &e.kind) {
            Some(EntityKind::Insert(i)) if i.insert.z.is_finite() => i.insert.z,
            _ => 0.0,
        };
        let from = Base { at: g.at, height: PointHeight::supplied(z) };
        let edit = DynGripEdit { handle, node, part, from, property: g.property, shape: g.shape, stops };
        let machine = crate::guard::Guarded::wrap(Box::new(edit));
        let st = self.state()?;
        let (before, selection_before) = (st.doc.clone(), st.selection.clone());
        let started = before.clone();
        let points_in = Some((st.uid, st.shown_drawing_id, st.edit_space()));
        self.running = Some(Running {
            id: "grip".into(),
            machine,
            before,
            started,
            selection_before,
            doc_uid: st.uid,
            drawing: st.shown_drawing_id,
            points_in,
            mods_in: None,
        });
        self.pending_window = None;
        self.clear_point_modifiers();
        self.measure_from(from);
        self.echo(label);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_attributes_are_previewed_without_comparing_every_pair_with_the_definitions() {
        // #1923: a reference with N attributes of a block with N definitions, the tags N long ones
        // alike up to their last characters, no attribute's a definition's. Looking for each
        // attribute's definition by comparing it with every one cost N x N comparisons of whole
        // tags for each preview (many seconds here); the definitions gathered by tag once cost
        // milliseconds.
        const N: usize = 4000;
        let tag = |kind: char, i: usize| format!("{}{kind}{i:05}", "T".repeat(1000));
        let attrib = |tag: String| cadcraft_doc::Attrib {
            tag,
            text: cadcraft_doc::Text {
                insert: cadcraft_geom::Vec3::ZERO,
                align_pt: None,
                height: 1.0,
                value: "v".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        };
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        for (h, i) in (1..).zip(0..N) {
            blk.entities.push(Entity::new(Handle(h), EntityKind::AttDef(attrib(tag('D', i)))));
        }
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let ins = cadcraft_doc::Insert { block: "B".into(), attribs: (0..N).map(|i| attrib(tag('A', i))).collect(), ..Default::default() };
        let h = d.add(&cadcraft_doc::Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(drawn(&d, h).len(), N);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }
}
