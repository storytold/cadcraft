//! EXPORTLAYOUT: a layout written to a new drawing with everything it shows in model space.
//!
//! The sheet's own objects are copied as they are, and model space as each viewport shows it is
//! brought onto the sheet at the viewport's scale and rotation. What lies inside a viewport stays
//! an ordinary object. What crosses its edge is trimmed there when it is a line or a curve, and
//! otherwise put in a clipped block. The open drawing is not changed.
//!
//! What a viewport shows of an object is decided as the renderer decides it
//! (`cadcraft_render::viewports`): the layers frozen in it, the layer properties set for it, its
//! annotation scale and PSLTSCALE.

mod place;
mod region;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::{
    AnnoDraw, AssocSnap, Block, Dimension, Drawing, Entity, EntityKind, EntityStore, HVal, Handle, Insert, Layer, Layout, Line, LwPolyline, MLeader,
    Space, TagKey, Unknown, Viewport, ViewportBounds, XrefStatus, anno_draw,
};
use cadcraft_geom::{Bounds2, PolyVertex, Vec2, Vec3};
use serde_json::{Value, json};

use super::super::blocks::{roomtag, wblock, xref};
use super::super::curves::KW;
use super::super::file::compare::rebase_drawing;
use super::super::file::{drops_unknown, dwg_notes, io, lost_writing, new_folder, own_version, report_dwg_notes, report_lost, report_new_folder};
use super::super::{CommandSpec, bad, str_param};
use super::layout_name;
use super::prompts::current_layout;
use super::saveas::{beside_drawing, store, taken};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use place::Placing;
use region::{Region, Where};

const CMD: &str = "exportlayout";

/// Most viewports of a layout that are drawn, and so exported ([`cadcraft_render`]).
const MAX_VIEWPORTS: usize = 256;
/// Most objects the export may make (a hostile file can show the same model space through hundreds
/// of viewports), and most corners of the clips around those that cross an edge. The blocks of the
/// drawing that it takes along as they are don't count: there is one of each, as in the drawing.
const MAX_OBJECTS: usize = 1_000_000;
const MAX_CLIP_POINTS: usize = 8_000_000;

/// Most points drawn to see whether objects near the edge of a viewport reach it. Past it they are
/// clipped without looking, which shows the same.
const MAX_LOOKED: usize = 50_000_000;

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new(CMD, "Export Layout to Model...", run)
        .menu(&["File", "Export Layout to Model..."])
        .params("{path: .dwg or .dxf file to create, overwrite?: bool (default false: a file already there is left as it is and the call fails), name?: layout (default: the current one)} → {name, path, bytes, objects, viewports, trimmed, clipped, bound?: [xref names], attached?: [xref names it still needs], leftOut?: {objects, viewports}}")
        .interactive(|_| Ok(Box::new(ExportM::default())))
        // It can open the new drawing, which is no edit of the one before.
        .noundo()
}

/// What the export made, for the answer and the command line.
#[derive(Clone, Debug, Default, PartialEq)]
struct Report {
    objects: usize,
    viewports: usize,
    trimmed: usize,
    clipped: usize,
    /// External references whose objects became the new drawing's own.
    bound: Vec<String>,
    /// Those the new drawing refers to still.
    attached: Vec<String>,
    /// Objects of another application without a picture, and viewports past [`MAX_VIEWPORTS`].
    lost_objects: usize,
    lost_viewports: usize,
}

/// A block made for the export; its objects get their handles at the end.
struct NewBlock {
    name: String,
    base: Vec3,
    /// The block it is a copy of.
    like: Option<String>,
    entities: Vec<Entity>,
}

/// The new blocks, their names, and the room left ([`MAX_OBJECTS`], [`MAX_CLIP_POINTS`]).
struct Made {
    blocks: Vec<NewBlock>,
    taken: HashSet<String>,
    next: HashMap<&'static str, usize>,
    /// The blocks of points drawn at a fixed size, by the angle's bits.
    points: HashMap<u64, String>,
    objects: usize,
    clip_points: usize,
}

impl Made {
    fn new(d: &Drawing) -> Made {
        let taken = d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
        Made { blocks: Vec::new(), taken, next: HashMap::new(), points: HashMap::new(), objects: 0, clip_points: 0 }
    }

    /// Count `n` more objects (or layers); an error past the most a new drawing takes.
    fn room(&mut self, n: usize) -> Result<()> {
        self.objects = self.objects.saturating_add(n);
        if self.objects > MAX_OBJECTS {
            return Err(bad(CMD, format!("the layout shows more than {MAX_OBJECTS} objects through its viewports")));
        }
        Ok(())
    }

    /// The first free name `<prefix><n>` for an anonymous block (`*U`, `*D`).
    fn anonymous(&mut self, prefix: &'static str) -> String {
        let n = self.next.entry(prefix).or_insert(0);
        loop {
            *n += 1;
            let name = format!("{prefix}{n}");
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }

    /// A free name for a copy of block `name` as viewport `view` shows it.
    fn copy_of(&mut self, name: &str, view: usize) -> String {
        match name.get(..2) {
            Some("*D" | "*d") => return self.anonymous("*D"),
            Some(p) if p.starts_with('*') => return self.anonymous("*U"),
            _ => {}
        }
        let mut to = format!("{name}_VP{view}");
        let mut n = 1usize;
        while !self.taken.insert(to.to_ascii_uppercase()) {
            n += 1;
            to = format!("{name}_VP{view}_{n}");
        }
        to
    }

    /// A new anonymous block of `entities`; its name.
    fn block(&mut self, prefix: &'static str, base: Vec3, entities: Vec<Entity>) -> String {
        let name = self.anonymous(prefix);
        self.blocks.push(NewBlock { name: name.clone(), base, like: None, entities });
        name
    }
}

/// A viewport's own layers, read before external references are bound: binding renames layers and
/// linetypes but keeps their places in the tables.
struct OwnLayers {
    handle: Handle,
    /// Place in the layer table, the layer as the viewport shows it, its linetype's place.
    changed: Vec<(usize, Layer, Option<usize>)>,
    /// Places of the layers frozen in it.
    frozen: Vec<usize>,
}

impl OwnLayers {
    fn of(d: &Drawing, handle: Handle, vp: &Viewport) -> OwnLayers {
        let seen = cadcraft_doc::vp_layers::seen_through(d, handle);
        let colors: HashMap<String, Color> = vp.layer_colors.iter().rev().map(|(n, c)| (n.to_ascii_lowercase(), *c)).collect();
        let mut changed = Vec::new();
        if seen.is_some() || !colors.is_empty() {
            let layers = seen.as_ref().map_or(&d.layers, |s| &s.layers);
            for (at, (own, shown)) in d.layers.iter().zip(layers.iter()).enumerate() {
                let mut shown = shown.clone();
                if let Some(c) = colors.get(&own.name.to_ascii_lowercase()) {
                    shown.color = *c;
                }
                if shown != *own {
                    let lt = d.linetypes.position_by_name(&shown.linetype);
                    changed.push((at, shown, lt));
                }
            }
        }
        let frozen = vp.frozen_layers.iter().filter_map(|n| d.layers.position_by_name(n)).collect();
        OwnLayers { handle, changed, frozen }
    }
}

/// The block that `k` draws.
fn block_in(k: &EntityKind) -> Option<&str> {
    match k {
        EntityKind::Insert(ins) | EntityKind::MLeader(MLeader { block: Some(ins), .. }) => Some(&ins.block),
        EntityKind::Dimension(Dimension { block, .. }) => block.as_deref(),
        _ => None,
    }
}

/// How one viewport (or the sheet itself) shows objects.
struct View {
    /// Number in the names of layers and blocks made for it (from 1; the sheet: 0).
    number: usize,
    /// Lower-case names of the layers frozen here.
    frozen: HashSet<String>,
    /// Layers with properties of their own here: lower-case name to the name of the copy that has
    /// those properties.
    layers: HashMap<String, String>,
    /// What a block is called as shown here: itself, or a copy ([`Self::key`]).
    blocks: HashMap<(String, usize), String>,
    /// Whether a block has contents that look different here ([`Self::touches`]).
    touched: HashMap<(String, usize), bool>,
    /// How deep the blocks in a block go ([`Self::levels`]).
    levels: HashMap<String, usize>,
}

impl View {
    fn new(number: usize, frozen: HashSet<String>, layers: HashMap<String, String>) -> View {
        View { number, frozen, layers, blocks: HashMap::new(), touched: HashMap::new(), levels: HashMap::new() }
    }
    fn is_frozen(&self, layer: &str) -> bool {
        !self.frozen.is_empty() && self.frozen.contains(&layer.to_ascii_lowercase())
    }
    fn layer(&self, name: &str) -> Option<&String> {
        if self.layers.is_empty() { None } else { self.layers.get(&name.to_ascii_lowercase()) }
    }

    /// Whether block contents can look different here than in the drawing.
    fn differs(&self) -> bool {
        !self.frozen.is_empty() || !self.layers.is_empty()
    }

    /// How many blocks deep `name` is, itself included, up to the most that are drawn in each other.
    /// One that holds itself has that many, and so may one first met near that depth.
    fn levels(&mut self, d: &Drawing, name: &str, depth: usize) -> usize {
        let most = cadcraft_doc::MAX_BLOCK_DEPTH;
        if depth >= most {
            return most;
        }
        let key = name.to_ascii_uppercase();
        if let Some(n) = self.levels.get(&key) {
            return *n;
        }
        self.levels.insert(key.clone(), most);
        let mut levels = 1;
        for e in d.block(name).into_iter().flat_map(|b| b.entities.iter()) {
            let inner = match &e.kind {
                // Its picture is a level too.
                EntityKind::Unknown(u) => {
                    let inner = u.graphics.iter().filter_map(|g| block_in(&g.kind));
                    2 + inner.map(|b| self.levels(d, b, depth + 2)).max().unwrap_or(0)
                }
                k => block_in(k).map_or(0, |b| 1 + self.levels(d, b, depth + 1)),
            };
            levels = levels.max(inner);
        }
        let levels = levels.min(most);
        self.levels.insert(key, levels);
        levels
    }

    /// What is known of block `name` at `depth` is kept under this: its depth counts only where
    /// the blocks in it reach the depth at which no more are drawn.
    fn key(&mut self, d: &Drawing, name: &str, depth: usize) -> (String, usize) {
        let all = depth + self.levels(d, name, depth) <= cadcraft_doc::MAX_BLOCK_DEPTH;
        (name.to_ascii_uppercase(), if all { 0 } else { depth })
    }

    /// Whether anything in block `name`, or in the blocks in it, is on a layer that is frozen or
    /// has properties of its own here: looked at before a block is copied, as most have none.
    fn touches(&mut self, d: &Drawing, name: &str, depth: usize) -> bool {
        let Some(b) = d.block(name).filter(|_| depth < cadcraft_doc::MAX_BLOCK_DEPTH) else { return false };
        let key = self.key(d, name, depth);
        if let Some(t) = self.touched.get(&key) {
            return *t;
        }
        let on = |v: &View, l: &str| v.is_frozen(l) || v.layer(l).is_some();
        let own = |v: &View, ins: &Insert| ins.attribs.iter().filter_map(|a| a.props.layer.as_deref()).any(|l| on(v, l));
        let found = b.entities.iter().any(|e| {
            on(self, &e.common.layer)
                || match &e.kind {
                    EntityKind::Insert(ins) => own(self, ins) || self.touches(d, &ins.block, depth + 1),
                    EntityKind::Dimension(Dimension { block: Some(b), .. }) => self.touches(d, b, depth + 1),
                    EntityKind::MLeader(MLeader { block: Some(ins), .. }) => own(self, ins) || self.touches(d, &ins.block, depth + 1),
                    EntityKind::Unknown(u) => self.touches_picture(d, u, depth + 1),
                    _ => false,
                }
        });
        self.touched.insert(key, found);
        found
    }

    /// [`Self::touches`] for what another application's object draws.
    fn touches_picture(&mut self, d: &Drawing, u: &Unknown, depth: usize) -> bool {
        !u.is_ole_frame()
            && u.graphics.iter().any(|g| {
                self.is_frozen(&g.common.layer)
                    || self.layer(&g.common.layer).is_some()
                    || block_in(&g.kind).is_some_and(|b| self.touches(d, b, depth + 1))
            })
    }

    /// What another application's object draws, as this view shows it.
    fn picture(&mut self, d: &Drawing, made: &mut Made, u: &Unknown, depth: usize) -> Result<Vec<Entity>> {
        let mut parts = Vec::new();
        for g in &u.graphics {
            // Layer 0 in the picture is the object's, as in a block.
            if g.common.layer != "0" && self.is_frozen(&g.common.layer) {
                continue;
            }
            let mut g = g.clone();
            if g.common.layer != "0"
                && let Some(l) = self.layer(&g.common.layer)
            {
                g.common.layer.clone_from(l);
            }
            self.parts(d, made, &mut g, depth + 1)?;
            parts.push(g);
        }
        made.room(parts.len())?;
        Ok(parts)
    }

    /// The block to use for `name` as this view shows it: a copy without the objects on layers
    /// frozen here, and with the layers this view changes, when it has any; else the block itself.
    fn block(&mut self, d: &Drawing, made: &mut Made, name: &str, depth: usize) -> Result<String> {
        if !self.differs() || depth >= cadcraft_doc::MAX_BLOCK_DEPTH || !self.touches(d, name, depth) {
            return Ok(name.to_string());
        }
        let key = self.key(d, name, depth);
        if let Some(n) = self.blocks.get(&key) {
            return Ok(n.clone());
        }
        self.blocks.insert(key.clone(), name.to_string());
        let Some(b) = d.block(name) else { return Ok(name.to_string()) };
        let mut changed = false;
        let mut entities = Vec::new();
        for e in b.entities.iter() {
            // Layer 0 inside a block is the layer of the reference, which the caller looked at.
            if e.common.layer != "0" && self.is_frozen(&e.common.layer) {
                changed = true;
                continue;
            }
            let mut own = (**e).clone();
            let layer = if own.common.layer == "0" { None } else { self.layer(&own.common.layer).cloned() };
            if let Some(l) = layer {
                own.common.layer = l;
                changed = true;
            }
            changed |= self.parts(d, made, &mut own, depth + 1)?;
            entities.push(own);
        }
        if !changed {
            return Ok(name.to_string());
        }
        made.room(entities.len())?;
        let to = made.copy_of(name, self.number);
        made.blocks.push(NewBlock { name: to.clone(), base: b.base, like: Some(b.name.clone()), entities });
        self.blocks.insert(key, to.clone());
        Ok(to)
    }

    /// Give `e` the blocks and the attributes this view shows. Whether anything changed.
    fn parts(&mut self, d: &Drawing, made: &mut Made, e: &mut Entity, depth: usize) -> Result<bool> {
        if !self.differs() {
            return Ok(false);
        }
        Ok(match &mut e.kind {
            EntityKind::Insert(ins) => self.attributes(d, ins, depth == 0) | self.swap(d, made, &mut ins.block, depth)?,
            EntityKind::Dimension(Dimension { block: Some(b), .. }) => self.swap(d, made, b, depth)?,
            EntityKind::MLeader(MLeader { block: Some(ins), .. }) => {
                self.attributes(d, ins, depth == 0) | self.swap(d, made, &mut ins.block, depth)?
            }
            // The object writes itself as it was read, so what it draws here takes its place.
            EntityKind::Unknown(u) if depth < cadcraft_doc::MAX_BLOCK_DEPTH && self.touches_picture(d, u, depth) => {
                let parts = self.picture(d, made, u, depth)?;
                let block = made.block("*U", Vec3::ZERO, parts);
                e.kind = EntityKind::Insert(Insert { block, ..Default::default() });
                true
            }
            _ => false,
        })
    }

    /// [`Self::block`] for a block name in place. Whether it changed.
    fn swap(&mut self, d: &Drawing, made: &mut Made, name: &mut String, depth: usize) -> Result<bool> {
        let to = self.block(d, made, name, depth)?;
        let changed = to != *name;
        *name = to;
        Ok(changed)
    }

    /// The attributes on layers of their own: gone on a frozen one, moved to a changed one's copy.
    /// One without a layer is on its definition's. Layer 0 is the reference's, but for an attribute
    /// set to it on a reference that is not in a block (`top`).
    fn attributes(&self, d: &Drawing, ins: &mut Insert, top: bool) -> bool {
        if ins.attribs.is_empty() {
            return false;
        }
        let before = ins.attribs.len();
        let block = d.block(&ins.block);
        let defs = block.map(|b| b.attdefs_by_tag()).unwrap_or_default();
        ins.attribs.retain(|a| match (&a.props.layer, defs.get(&TagKey(&a.tag))) {
            (Some(l), _) => !((top || l != "0") && self.is_frozen(l)),
            (None, Some(def)) => def.common.layer == "0" || !self.is_frozen(&def.common.layer),
            (None, None) => true,
        });
        let mut changed = ins.attribs.len() != before;
        for l in ins.attribs.iter_mut().filter_map(|a| a.props.layer.as_mut()).filter(|l| top || *l != "0") {
            if let Some(to) = self.layer(l) {
                l.clone_from(to);
                changed = true;
            }
        }
        changed
    }
}

/// Bind the loaded external references of `d`, so the new drawing doesn't need their files.
/// Returns their names. One that can't be bound stays attached.
fn bind_all(d: &mut Drawing) -> Vec<String> {
    let mut names: Vec<String> = d
        .blocks
        .values()
        .filter(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded && !b.name.contains('|'))
        .map(|b| b.name.clone())
        .collect();
    names.sort();
    let mut bound = Vec::new();
    while let Some(name) = names.pop() {
        let mut tried = d.clone();
        if xref::bind::bind(&mut tried, &name, false).is_err() {
            continue;
        }
        *d = tried;
        // A reference inside it is bound under its new name.
        let inner: Vec<String> = d
            .blocks
            .values()
            .filter(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded && !b.name.contains('|') && !names.contains(&b.name))
            .map(|b| b.name.clone())
            .filter(|n| n.len() > name.len() && n.starts_with(&name))
            .collect();
        names.extend(inner);
        if !name.contains('$') {
            bound.push(name);
        }
    }
    bound.sort();
    bound
}

/// Whether `d` shows `e` with the layers of `view` frozen: as the renderer, which still shows the
/// objects on other layers of a block reference whose own layer is off.
fn shown(d: &Drawing, view: &View, e: &Entity) -> bool {
    let c = &e.common;
    if !c.visible || d.is_hidden_object(e.handle) || view.is_frozen(&c.layer) {
        return false;
    }
    d.layer(&c.layer).is_none_or(|l| l.visible() || (!l.frozen && matches!(e.kind, EntityKind::Insert(_))))
}

/// The viewport's outline on the sheet, for a viewport that shows model space.
fn outline(d: &Drawing, e: &Entity, vp: &Viewport) -> Option<Region> {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    let c = vp.center.xy();
    let scale = vp.height / vp.view_height;
    if !(vp.on && ok(vp.width) && ok(vp.height) && ok(vp.view_height) && ok(scale) && c.is_finite() && vp.view_center.is_finite()) {
        return None;
    }
    match cadcraft_render::viewport_clip(d, e.handle, vp) {
        Some(p) => Region::polygon(p.polygon()),
        None => {
            let half = Vec2::new(vp.width / 2.0, vp.height / 2.0);
            Some(Region::rectangle(Bounds2::new(c - half, c + half)))
        }
    }
}

/// The border of an unclipped viewport (a clipped one's boundary is an object of the sheet).
fn border(vp: &Viewport) -> EntityKind {
    let (c, w, h) = (vp.center.xy(), vp.width / 2.0, vp.height / 2.0);
    let corners = [(-w, -h), (w, -h), (w, h), (-w, h)];
    let vertices = corners.iter().map(|(x, y)| PolyVertex::new(c + Vec2::new(*x, *y))).collect();
    EntityKind::LwPolyline(LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false })
}

/// `e` in a block of its own clipped to `region`.
fn clipped(made: &mut Made, mut e: Entity, region: &Region) -> Result<Entity> {
    made.room(1)?;
    let clip = region.clip();
    made.clip_points = made.clip_points.saturating_add(clip.points.len());
    if made.clip_points > MAX_CLIP_POINTS {
        return Err(bad(CMD, "too many objects cross the edge of a viewport with a detailed outline"));
    }
    // An attribute definition shows its tag in a drawing and nothing in a block.
    if let EntityKind::AttDef(a) = &e.kind {
        let mut t = a.text.clone();
        t.value.clone_from(&a.tag);
        e.kind = EntityKind::Text(t);
    }
    let common = place::around(&e.common);
    let handle = e.handle;
    let block = made.block("*U", Vec3::ZERO, vec![e]);
    Ok(Entity { handle, common, kind: EntityKind::Insert(Insert { block, clip: Some(clip), ..Default::default() }) })
}

/// The part of a ray or construction line that can show in `area` (both in the sheet's units).
fn within(k: &EntityKind, area: &Bounds2) -> Option<EntityKind> {
    let (EntityKind::Ray(r) | EntityKind::XLine(r)) = k else { return None };
    let room = area.expand(area.width() + area.height());
    let (a, b) = cadcraft_render::clip::clip_infinite(r.base.xy(), r.dir.xy(), matches!(k, EntityKind::Ray(_)), &room)?;
    Some(EntityKind::Line(Line { a: a.to3(r.base.z), b: b.to3(r.base.z) }))
}

/// How far an object may draw past its box: the box of text, and of what holds text, is a guess
/// that wide letters go far beyond.
fn slack(k: &EntityKind, b: &Bounds2, scale: f64) -> f64 {
    match k {
        EntityKind::Line(_)
        | EntityKind::Arc(_)
        | EntityKind::Circle(_)
        | EntityKind::Ellipse(_)
        | EntityKind::Spline(_)
        | EntityKind::Hatch(_)
        | EntityKind::Solid(_)
        | EntityKind::Image(_)
        | EntityKind::Wipeout(_) => 0.0,
        EntityKind::LwPolyline(p) => region::width(p) * scale,
        _ => b.width().max(b.height()),
    }
}

/// A box that holds all of the curve: that of its control points, which holds it when no weight is
/// zero or less. Empty when there is no such box. Its measured box can miss a bulge.
fn spline_box(c: &cadcraft_geom::Spline) -> Bounds2 {
    let sure = c.is_valid() && c.control.iter().all(|p| p.is_finite()) && c.weights.iter().all(|w| w.is_finite() && *w > 0.0);
    if sure { Bounds2::from_points(c.control.iter().copied()) } else { Bounds2::EMPTY }
}

/// The viewports of `layout` that the export shows, and how many it leaves out ([`MAX_VIEWPORTS`]).
fn viewports(d: &Drawing, layout: &Layout) -> (HashSet<Handle>, usize) {
    let on_sheet = |e: &&Arc<Entity>| matches!(&e.kind, EntityKind::Viewport(vp) if vp.id != 1) && e.common.visible && !d.is_hidden_object(e.handle);
    let all: Vec<Handle> = layout.entities.iter().filter(on_sheet).map(|e| e.handle).collect();
    (all.iter().copied().take(MAX_VIEWPORTS).collect(), all.len().saturating_sub(MAX_VIEWPORTS))
}

/// The sheet's own view, whose frozen layers hide the sheet's objects.
fn main_view(layout: &Layout) -> Option<Handle> {
    layout.entities.iter().find(|e| matches!(&e.kind, EntityKind::Viewport(vp) if vp.id == 1)).map(|e| e.handle)
}

/// The drawing EXPORTLAYOUT writes for layout `name` of `src`.
fn exported(src: &Drawing, name: &str) -> Result<(Drawing, Report)> {
    let mut report = Report::default();
    let layout = src.layout(name).ok_or_else(|| bad(CMD, format!("no layout \"{name}\"")))?;
    let page_mm = cadcraft_render::paper::page_unit_mm(src, &layout.page);
    let paper_dashes = src.header.i64("PSLTSCALE", 1) != 0;
    let (through, left_out) = viewports(src, layout);
    report.lost_viewports = left_out;
    let main = main_view(layout);
    let own: Vec<OwnLayers> = layout
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(vp) if through.contains(&e.handle) || main == Some(e.handle) => Some(OwnLayers::of(src, e.handle, vp)),
            _ => None,
        })
        .collect();

    // A drawing of its own from here on: the open drawing's handles don't move.
    let mut d = src.clone();
    d.detach_floor();
    report.bound = bind_all(&mut d);

    // The layers each viewport shows in its own way, under names of their own.
    let mut made = Made::new(&d);
    let mut views: HashMap<Handle, View> = HashMap::new();
    for (i, o) in own.into_iter().enumerate() {
        let frozen = o.frozen.iter().filter_map(|at| d.layers.get(*at)).map(|l| l.name.to_ascii_lowercase()).collect();
        made.room(o.changed.len())?;
        let mut layers = HashMap::new();
        for (at, mut layer, lt) in o.changed {
            let Some(name) = d.layers.get(at).map(|l| l.name.clone()) else { continue };
            let mut to = format!("{name}_VP{i}");
            let mut n = 1usize;
            while d.layer(&to).is_some() {
                n += 1;
                to = format!("{name}_VP{i}_{n}");
            }
            if let Some(l) = lt.and_then(|at| d.linetypes.get(at)) {
                layer.linetype.clone_from(&l.name);
            }
            layer.name.clone_from(&to);
            d.layers.push(layer);
            layers.insert(name.to_ascii_lowercase(), to);
        }
        views.insert(o.handle, View::new(i, frozen, layers));
    }

    let layout = d.layout(name).ok_or_else(|| bad(CMD, format!("no layout \"{name}\"")))?;
    let mut job = Job { d: &d, paper_dashes, made, out: Vec::new(), lost: HashSet::new(), looked: 0, tests: 0, report };
    let frozen = main.and_then(|h| views.get(&h)).map(|v| v.frozen.clone()).unwrap_or_default();
    let mut sheet = View::new(0, frozen, HashMap::new());
    // The layers it freezes don't hide the borders of the other viewports.
    let border_view = View::new(0, HashSet::new(), HashMap::new());
    for e in layout.entities.iter() {
        let EntityKind::Viewport(vp) = &e.kind else {
            job.sheet(&mut sheet, e)?;
            continue;
        };
        if !through.contains(&e.handle) {
            continue;
        }
        if cadcraft_render::viewport_clip(&d, e.handle, vp).is_none() && shown(&d, &border_view, e) {
            job.push(Entity { handle: e.handle, common: e.common.clone(), kind: border(vp) })?;
        }
        if let (Some(region), Some(view)) = (outline(&d, e, vp), views.get_mut(&e.handle)) {
            job.report.viewports += 1;
            job.through(vp, region, view)?;
        }
    }
    let Job { made, out, lost, mut report, .. } = job;
    report.lost_objects = lost.len();
    if out.is_empty() {
        return Err(bad(CMD, format!("layout \"{name}\" shows nothing to export")));
    }

    let mut w = d.clone();
    for b in made.blocks {
        let mut block = match b.like.as_deref().and_then(|n| w.block(n)) {
            Some(like) => Block { entities: EntityStore::new(), ..(**like).clone() },
            None => Block::new(&b.name),
        };
        block.name.clone_from(&b.name);
        block.base = b.base;
        block.anonymous = b.name.starts_with('*');
        // The copy no longer follows the array or the file its original was made from.
        block.array = None;
        let made: Vec<(Handle, Handle)> = b.entities.iter().map(|e| (e.handle, w.new_handle())).collect();
        let copies = made.iter().copied().filter(|(old, _)| *old != Handle(0)).collect();
        for (mut e, (_, new)) in b.entities.into_iter().zip(made) {
            follow_copies(&mut e.kind, &copies);
            e.handle = new;
            block.entities.push(e);
        }
        w.blocks.insert(b.name, Arc::new(block));
    }
    report.objects = out.len();
    // What is on the sheet itself is there once. What a viewport shows is at another size: nothing
    // goes on following that.
    let on_sheet: HashSet<Handle> = layout.entities.iter().map(|e| e.handle).filter(|h| !through.contains(h)).collect();
    let before: Vec<Handle> = out.iter().map(|e| e.handle).collect();
    let mut new = wblock::with_objects(&w, out.into_iter());
    let after = new.model.handles();
    let copies: HashMap<Handle, Handle> = before.into_iter().zip(after).filter(|(old, _)| on_sheet.contains(old)).collect();
    let attached = |e: &Entity| matches!(&e.kind, EntityKind::Dimension(_) | EntityKind::Hatch(_)).then_some(());
    new.model.modify_each(attached, |e, ()| follow_copies(&mut e.kind, &copies));
    // The outlines, or the drawing's unit, are others now: the labels say what the sheet shows.
    roomtag::release(&mut new);
    new.plot_style_tables = src.plot_style_tables.clone();
    report.attached = new.blocks.values().filter(|b| b.xref_path.is_some() && !b.name.contains('|')).map(|b| b.name.clone()).collect();
    report.attached.sort();
    settings(&mut new, page_mm);
    Ok((new, report))
}

/// Dimensions and hatches follow the `copies` (old handle to new) of the objects they were made on;
/// one whose object has no copy is let go, and stays as it is drawn.
fn follow_copies(k: &mut EntityKind, copies: &HashMap<Handle, Handle>) {
    let follow = |h: &mut Handle| copies.get(h).map(|new| *h = *new).is_some();
    match k {
        EntityKind::Dimension(dm) => {
            dm.assoc.retain_mut(|a| follow(&mut a.handle) && if let AssocSnap::Intersection { other } = &mut a.snap { follow(other) } else { true })
        }
        EntityKind::Hatch(h) => {
            let whole = h.loops.iter().flat_map(|l| &l.sources).all(|s| copies.contains_key(s));
            h.associative &= whole;
            for l in &mut h.loops {
                l.sources = l.sources.iter().filter(|_| whole).filter_map(|s| copies.get(s).copied()).collect();
            }
        }
        _ => {}
    }
}

/// The export of one layout as it goes.
struct Job<'a> {
    /// The drawing, with its external references bound and the viewports' own layers added.
    d: &'a Drawing,
    paper_dashes: bool,
    made: Made,
    out: Vec<Entity>,
    /// Objects without a picture that were left out.
    lost: HashSet<Handle>,
    /// Points looked at ([`MAX_LOOKED`]).
    looked: usize,
    /// Edges of outlines tested ([`region::MAX_TESTS`]).
    tests: usize,
    report: Report,
}

impl Job<'_> {
    fn push(&mut self, e: Entity) -> Result<()> {
        self.made.room(1)?;
        self.out.push(e);
        Ok(())
    }

    /// An object of the sheet itself.
    fn sheet(&mut self, view: &mut View, e: &Entity) -> Result<()> {
        if !shown(self.d, view, e) {
            return Ok(());
        }
        let e = match self.d.anno_draw(e) {
            AnnoDraw::Plain => e.clone(),
            AnnoDraw::Hidden => return Ok(()),
            AnnoDraw::Scaled { factor, by } => self.d.anno_placed(e, factor, by),
        };
        let handle = e.handle;
        match Placing::sheet().put(self.d, view, &mut self.made, e)? {
            Some(e) => self.push(e)?,
            None => {
                self.lost.insert(handle);
            }
        }
        Ok(())
    }

    /// Where what `e` draws through a viewport lies.
    fn drawn(&mut self, placing: &Placing, frozen: &[String], region: &Region, e: &Entity) -> Where {
        if self.looked > MAX_LOOKED {
            return Where::Across;
        }
        let o = cadcraft_render::Options { tolerance: 1e-4 * region.bounds().height() / placing.scale(), linetypes: false, ..Default::default() };
        let list = cadcraft_render::build_entities_in_viewport(self.d, [e], &o, frozen);
        self.looked = self.looked.saturating_add(list.verts.len() + list.tris.len() + list.expanded + 1);
        if list.truncated {
            return Where::Across;
        }
        let corners = list.images.iter().flat_map(|i| i.corners());
        let b = Bounds2::from_points(list.verts.iter().chain(&list.tris).copied().chain(corners).map(|p| placing.matrix().apply(p)));
        if b.is_empty() { Where::Outside } else { region.find(&b, &mut self.tests) }
    }

    /// What viewport `vp` shows of model space.
    fn through(&mut self, vp: &Viewport, region: Region, view: &mut View) -> Result<()> {
        let d = self.d;
        let placing = Placing::through(vp, self.paper_dashes);
        let scale = vp.height / vp.view_height;
        let frozen: Vec<String> = view.frozen.iter().cloned().collect();
        let mut boxes = ViewportBounds::new(&frozen);
        let all_scales = d.anno_all_visible();
        let point_size = place::point_size(d).unwrap_or(0.0);
        for e in d.model.iter() {
            if matches!(e.kind, EntityKind::Viewport(_)) || !shown(d, view, e) {
                continue;
            }
            let sized;
            let e: &Entity = match anno_draw(e, 1.0 / scale, all_scales) {
                AnnoDraw::Plain => e,
                AnnoDraw::Hidden => continue,
                AnnoDraw::Scaled { factor, by } => {
                    let mut at = d.anno_placed(e, factor, by);
                    at.common.anno_scales.clear();
                    sized = at;
                    &sized
                }
            };
            let endless = matches!(e.kind, EntityKind::Ray(_) | EntityKind::XLine(_));
            let place = if endless {
                Where::Across
            } else {
                let b = if let EntityKind::Spline(c) = &e.kind { spline_box(c) } else { boxes.entity_bounds(d, e) };
                if b.is_empty() {
                    Where::Across
                } else {
                    let on_sheet = Bounds2::from_points(b.corners().map(|p| placing.matrix().apply(p)));
                    let slack = if matches!(e.kind, EntityKind::Point(_)) { point_size * scale } else { slack(&e.kind, &on_sheet, scale) };
                    match region.find(&on_sheet.expand(slack), &mut self.tests) {
                        // Its box is a guess: see what it draws.
                        Where::Across if slack > 0.0 => self.drawn(&placing, &frozen, &region, e),
                        place => place,
                    }
                }
            };
            if place == Where::Outside {
                continue;
            }
            let handle = e.handle;
            let Some(mut e) = placing.put(d, view, &mut self.made, e.clone())? else {
                self.lost.insert(handle);
                continue;
            };
            if endless {
                let Some(k) = within(&e.kind, region.bounds()) else { continue };
                e.kind = k;
            }
            if place == Where::Inside {
                self.push(e)?;
                continue;
            }
            match region.trim(d, &e.kind, &mut self.tests) {
                Some(parts) => {
                    // An object whose box alone reaches the edge comes back whole, or not at all.
                    self.report.trimmed += usize::from(!parts.is_empty() && !matches!(parts.as_slice(), [one] if *one == e.kind));
                    for kind in parts {
                        self.push(Entity { handle, common: e.common.clone(), kind })?;
                    }
                }
                None => {
                    let e = clipped(&mut self.made, e, &region)?;
                    self.report.clipped += 1;
                    self.push(e)?;
                }
            }
        }
        Ok(())
    }
}

/// The settings of the new drawing: its units are the sheet's, it is seen at 1:1 in the World
/// UCS, and the clips around cut objects draw no frame.
fn settings(d: &mut Drawing, page_mm: f64) {
    let h = &mut d.header;
    h.set_i64("INSUNITS", if page_mm == 1.0 { 4 } else { 1 });
    h.set_str("CANNOSCALE", "1:1");
    h.set_i64("XCLIPFRAME", 0);
    h.set("UCSORG", HVal::Point(Vec3::ZERO));
    h.set("UCSXDIR", HVal::Point(Vec3::new(1.0, 0.0, 0.0)));
    h.set("UCSYDIR", HVal::Point(Vec3::new(0.0, 1.0, 0.0)));
    h.set_str("UCSNAME", "");
    let b = d.extents(&Space::Model);
    if !b.is_empty() && b.width().is_finite() && b.height().is_finite() {
        // All of it shows in a drawing area at least as wide as it is high.
        let height = b.height().max(b.width());
        if height > 0.0 {
            d.header.set_saved_view(b.center(), height * 1.05);
        }
    }
}

/// `path` without the spaces and quotes around it, in any order: what is left stays as it is when
/// it is looked at again, so the file asked about is the file written.
fn bare(path: &str) -> &str {
    path.trim_matches(|c: char| c == '"' || c.is_whitespace())
}

/// Whether EXPORTLAYOUT writes to `path` just as it is given.
pub fn keeps_export_path(path: &str) -> bool {
    drawing_path(path).is_ok_and(|p| p == path)
}

/// Whether EXPORTLAYOUT is asking now whether to replace a file.
pub fn asks_to_replace(s: &Session) -> bool {
    s.current_prompt().is_some_and(|p| p.message.ends_with(REPLACE))
}

/// `path` with `.dwg` added when it has no extension; an error for any other file type.
fn drawing_path(path: &str) -> Result<String> {
    let path = bare(path);
    if path.is_empty() {
        return Err(bad(CMD, "`path` is empty"));
    }
    match Path::new(path).extension() {
        None => Ok(format!("{path}.dwg")),
        Some(e) if e.eq_ignore_ascii_case("dwg") || e.eq_ignore_ascii_case("dxf") => Ok(path.to_string()),
        Some(_) => Err(bad(CMD, "the new drawing is a .dwg or .dxf file")),
    }
}

/// Whether `a` and `b` are one file.
fn same_file(a: &str, b: &str) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The absolute folder of the file at `path`.
fn folder(path: &str) -> Option<std::path::PathBuf> {
    let parent = Path::new(path).parent()?;
    std::path::absolute(if parent.as_os_str().is_empty() { Path::new(".") } else { parent }).ok()
}

/// `exportlayout {path, name?, overwrite?}`: write a layout as a drawing of its own.
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let path = drawing_path(str_param(p, "path").ok_or_else(|| bad(CMD, "`path` is required"))?)?;
    if s.doc()?.refedit.is_some() {
        return Err(bad(CMD, "A block reference is being edited in place: finish with REFCLOSE (Save or Discard) before exporting."));
    }
    #[cfg(not(target_arch = "wasm32"))]
    crate::file_access::check_write(&path).map_err(|e| bad(CMD, e))?;
    if s.docs.iter().filter_map(|d| d.path.as_deref()).any(|open| same_file(open, &path)) {
        return Err(bad(CMD, format!("{path} is open: export to another file")));
    }
    let overwrite = crate::cmd::file::overwrite_param(CMD, p)?;
    // Before the work; `store` sees to a file that turns up meanwhile.
    if !overwrite && exists(&path) {
        return Err(taken(CMD, &path));
    }
    let name = match str_param(p, "name") {
        Some(n) => n.to_string(),
        None => current_layout(s).ok_or_else(|| bad(CMD, "the drawing has no layout"))?,
    };
    // A file is the drawing outside the Block Editor.
    let d = s.state()?.drawing();
    let name = layout_name(CMD, d, &name)?;
    let (mut new, report) = exported(d, &name)?;
    // Paths relative to the drawing's folder don't lead anywhere from another one.
    let home = s.state()?.path.as_deref().and_then(folder);
    if home.is_some() && home != folder(&path) {
        rebase_drawing(&mut new, home.as_deref());
    }
    let hooks = io().ok_or_else(|| bad(CMD, "file formats are not available in this build"))?;
    let bytes = (hooks.write)(&new, &path).map_err(|e| bad(CMD, e))?;
    let made_folder = new_folder(&path);
    store(CMD, &path, &bytes, overwrite)?;

    let mut r = json!({
        "name": name, "path": path, "bytes": bytes.len(), "objects": report.objects, "viewports": report.viewports,
        "trimmed": report.trimmed, "clipped": report.clipped,
    });
    s.echo(format!("Layout \"{name}\" exported to {path}: {} object(s), from the sheet and {} viewport(s).", report.objects, report.viewports));
    if let Some(o) = r.as_object_mut() {
        if !report.bound.is_empty() {
            s.echo(format!("External references are part of the new drawing: {}.", report.bound.join(", ")));
            o.insert("bound".into(), json!(report.bound));
        }
        if !report.attached.is_empty() {
            s.echo(format!("Still external references, whose files the new drawing needs: {}.", report.attached.join(", ")));
            o.insert("attached".into(), json!(report.attached));
        }
        if report.lost_objects + report.lost_viewports > 0 {
            s.echo(format!(
                "Left out: {} object(s) of other applications without a picture, {} viewport(s) past the first {MAX_VIEWPORTS}.",
                report.lost_objects, report.lost_viewports
            ));
            o.insert("leftOut".into(), json!({ "objects": report.lost_objects, "viewports": report.lost_viewports }));
        }
    }
    report_new_folder(s, &mut r, made_folder);
    let version = own_version(&new, &path);
    let lost = lost_writing(&new, &path, version);
    report_lost(s, &mut r, &path, version, &lost);
    if drops_unknown(&path) {
        report_dwg_notes(s, &mut r, dwg_notes(&new));
    }
    Ok(r)
}

/// The file EXPORTLAYOUT suggests: `<drawing>_<layout>.dwg` beside the drawing.
fn default_path(s: &Session, layout: &str) -> String {
    let title = s.try_state().map(|st| st.title.clone()).unwrap_or_default();
    let stem = Path::new(&title).file_stem().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty());
    beside_drawing(s, &format!("{}_{layout}", stem.unwrap_or_else(|| "Drawing".into())), "dwg")
}

/// The layout EXPORTLAYOUT exports now and the file name a save dialog suggests for it; `None` with
/// no layout to export.
pub fn suggested_export(s: &Session) -> Option<(String, String)> {
    let layout = current_layout(s)?;
    let name = Path::new(&default_path(s, &layout)).file_name()?.to_string_lossy().into_owned();
    Some((layout, name))
}

/// Whether a file is there to replace; the web has no file system.
fn exists(path: &str) -> bool {
    // Outside the automation roots the answer would say whether a file is there; the write that
    // follows is refused anyway.
    cfg!(not(target_arch = "wasm32")) && crate::file_access::check_write(path).is_ok() && Path::new(path).exists()
}

/// The end of the question whether to replace a file.
const REPLACE: &str = " already exists, do you want to replace it?";

/// EXPORTLAYOUT at the command line: the file, whether to replace one, whether to open it.
#[derive(Default)]
enum ExportM {
    #[default]
    File,
    Replace(String),
    Open(String),
}

impl ExportM {
    /// `overwrite`: the user said to replace the file there.
    fn write(&mut self, s: &mut Session, path: &str, overwrite: bool) -> Result<Step> {
        match run(s, &json!({ "path": path, "overwrite": overwrite })) {
            // The web build hands the file to the browser: there is no path to open.
            Ok(_) if cfg!(target_arch = "wasm32") => Ok(Step::Done),
            Ok(r) => {
                *self = ExportM::Open(str_param(&r, "path").unwrap_or(path).to_string());
                Ok(Step::Continue)
            }
            Err(e) => {
                s.echo(e.to_string());
                *self = ExportM::File;
                Ok(Step::Continue)
            }
        }
    }
}

impl Interactive for ExportM {
    fn name(&self) -> &'static str {
        "EXPORTLAYOUT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        match current_layout(s) {
            Some(n) => s.echo(format!("Exporting layout \"{n}\".")),
            None => return Err(bad(CMD, "the drawing has no layout")),
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self {
            ExportM::File => {
                Prompt::new("Enter name of drawing to create", Accept::TEXT).default(default_path(s, &current_layout(s).unwrap_or_default()))
            }
            ExportM::Replace(path) => Prompt::new(format!("{path}{REPLACE}"), KW).kw(&["Yes", "No"]).default("N"),
            ExportM::Open(_) => Prompt::new("Open the new drawing?", KW).kw(&["Yes", "No"]).default("N"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match std::mem::take(self) {
            ExportM::File => {
                let typed = match &i {
                    Input::Text(t) if !bare(t).is_empty() => t.clone(),
                    Input::Text(_) | Input::Enter => default_path(s, &current_layout(s).unwrap_or_default()),
                    _ => return Ok(Step::Continue),
                };
                let path = match drawing_path(&typed) {
                    Ok(p) => p,
                    Err(e) => {
                        s.echo(e.to_string());
                        return Ok(Step::Continue);
                    }
                };
                if exists(&path) {
                    *self = ExportM::Replace(path);
                    return Ok(Step::Continue);
                }
                self.write(s, &path, false)
            }
            ExportM::Replace(path) => match &i {
                Input::Keyword(k) if k == "Yes" => self.write(s, &path, true),
                // No, the default: another name.
                Input::Keyword(_) | Input::Enter => Ok(Step::Continue),
                _ => {
                    *self = ExportM::Replace(path);
                    Ok(Step::Continue)
                }
            },
            ExportM::Open(path) => match &i {
                Input::Keyword(k) if k == "Yes" => {
                    s.execute("open", &json!({ "path": path }))?;
                    Ok(Step::Done)
                }
                Input::Keyword(_) | Input::Enter => Ok(Step::Done),
                _ => {
                    *self = ExportM::Open(path);
                    Ok(Step::Continue)
                }
            },
        }
    }
}
