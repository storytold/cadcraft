//! Pick attribute text between its strokes for the Attribute Editor.
//!
//! The ordinary pick tests a reference's drawn strokes, and the box around its attribute text
//! unless an XCLIP boundary is active; it measures text as the document does. This extra test
//! uses conservative text extents to find candidates, then the renderer's layout and visibility
//! rules. It checks candidates in
//! draw order from the top and gives the ordinary hit priority over anything below it.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cadcraft_doc::{AnnoDraw, Attrib, Block, Drawing, Entity, EntityKind, EntityStore, HAlign, Handle, Insert, TagKey};
use cadcraft_geom::{Bounds2, Vec2};

use crate::clip;
use crate::text_entity::{layout_mtext_contents, layout_mtext_entity, place_text_entity};

/// Limit text layouts on one double-click, including when many text extents overlap.
const MAX_LAYOUTS_PER_CLICK: usize = 128;
/// Limit how much of a changed store to index on one double-click. Later clicks can finish it.
const MAX_ENTITIES_PER_CLICK: usize = 8192;

/// Conservative text reach in text heights per byte, plus room for height and justification.
const REACH_HEIGHTS_PER_BYTE: f64 = 4.0;

/// What the view draws and where the user double-clicked.
#[derive(Clone, Copy, Debug)]
pub struct AttribClick<'a> {
    pub at: Vec2,
    pub aperture: f64,
    /// The topmost object the ordinary pick hit at `at`.
    pub picked: Option<Handle>,
    /// The layers frozen in the active MSPACE viewport (empty elsewhere).
    pub frozen: &'a [String],
    pub anno: AnnoView,
}

/// The annotation scale used to draw attribute text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnnoView {
    /// A layout's sheet, where every annotative object is at 1:1.
    Sheet,
    /// Model space on its own, at CANNOSCALE.
    Model,
    /// Model space through a layout viewport, in drawing units per paper unit.
    Viewport(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reach {
    Within(Bounds2),
    /// The stored anchors do not bound this text, such as multiline or aligned text.
    Anywhere,
}

impl Reach {
    fn contains(self, p: Vec2, aperture: f64) -> bool {
        match self {
            Self::Within(b) => b.expand(aperture).contains(p),
            Self::Anywhere => true,
        }
    }
}

#[derive(Clone, Debug)]
struct Target {
    local: usize,
    entity: Arc<Entity>,
    reach: Reach,
}

#[derive(Clone, Debug)]
struct TargetChunk {
    key: usize,
    len: usize,
    offset: usize,
    /// The number of objects already indexed in this chunk.
    built: usize,
    extent: Bounds2,
    anywhere: bool,
    refs: Vec<Target>,
}

impl TargetChunk {
    fn extend(&mut self, d: &Drawing, items: &[Arc<Entity>], remaining: &mut usize) {
        let end = self.built.saturating_add(*remaining).min(items.len());
        for (local, e) in items.iter().enumerate().take(end).skip(self.built) {
            let Some(reach) = target_reach(d, e) else { continue };
            match reach {
                Reach::Within(b) => self.extent = self.extent.union(&b),
                Reach::Anywhere => self.anywhere = true,
            }
            self.refs.push(Target { local, entity: e.clone(), reach });
        }
        *remaining -= end - self.built;
        self.built = end;
    }
}

/// Candidate extents for one store. The snapshot keeps the chunk identity keys alive.
/// The canvas drops this cache when the active drawing changes.
#[derive(Clone, Debug, Default)]
pub struct AttribTargets {
    store: EntityStore,
    chunks: Vec<TargetChunk>,
    complete: bool,
}

impl AttribTargets {
    fn refresh(&mut self, d: &Drawing, store: &EntityStore, mut remaining: usize) -> bool {
        if self.complete && self.store.same_as(store) {
            return true;
        }
        let mut old: HashMap<_, _> = self.chunks.drain(..).map(|chunk| (chunk.key, chunk)).collect();
        let mut offset = 0;
        for (key, items) in store.chunk_slices() {
            let mut chunk = old.remove(&key).unwrap_or_else(|| TargetChunk {
                key,
                len: items.len(),
                offset,
                built: 0,
                extent: Bounds2::EMPTY,
                anywhere: false,
                refs: Vec::new(),
            });
            chunk.offset = offset;
            chunk.extend(d, items, &mut remaining);
            self.chunks.push(chunk);
            offset += items.len();
        }
        self.store = store.clone();
        self.complete = self.chunks.iter().all(|chunk| chunk.built == chunk.len);
        self.complete
    }

    fn find(&self, d: &Drawing, above: Option<usize>, click: AttribClick<'_>, attmode: i64) -> Option<Handle> {
        let mut search = TextSearch::new(d, click, attmode);
        for chunk in self.chunks.iter().rev() {
            if above.is_some_and(|i| chunk.offset + chunk.len <= i + 1) {
                break;
            }
            if !chunk.anywhere && !chunk.extent.expand(click.aperture).contains(click.at) {
                continue;
            }
            for target in chunk.refs.iter().rev() {
                if above.is_some_and(|i| chunk.offset + target.local <= i) {
                    return None;
                }
                if target.reach.contains(click.at, click.aperture) && search.hits(&target.entity)? {
                    return Some(target.entity.handle);
                }
            }
        }
        None
    }
}

/// The ordinary pick takes a block reference only when it has an attribute the dialog can edit.
fn editable(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::Insert(ins) if ins.attribs.iter().any(|a| !a.constant))
}

/// The block reference to edit on a double-click. Attribute text can win above the ordinary hit.
/// An editable ordinary hit takes the click if no text hits or the layout limit is reached.
pub fn attribute_reference_at(d: &Drawing, store: &EntityStore, click: AttribClick<'_>, targets: &mut AttribTargets) -> Option<Handle> {
    let fallback = click.picked.filter(|h| store.get(*h).is_some_and(|e| editable(e)));
    let attmode = d.header.i64("ATTMODE", 1);
    if attmode == 0 || !targets.refresh(d, store, MAX_ENTITIES_PER_CLICK) {
        return fallback;
    }
    let above = match click.picked {
        Some(h) => Some(store.position(h)?),
        None => None,
    };
    targets.find(d, above, click, attmode).or(fallback)
}

struct BlockInfo<'a> {
    block: &'a Block,
    definitions: BTreeMap<TagKey<'a>, &'a Entity>,
}

/// Visibility and layout state for one click. Text styles and definitions can change between clicks.
struct TextSearch<'a> {
    drawing: &'a Drawing,
    click: AttribClick<'a>,
    attmode: i64,
    scale: Option<f64>,
    all_visible: bool,
    remaining: usize,
    blocks: HashMap<&'a str, Option<BlockInfo<'a>>>,
}

impl<'a> TextSearch<'a> {
    fn new(drawing: &'a Drawing, click: AttribClick<'a>, attmode: i64) -> Self {
        let scale = match click.anno {
            AnnoView::Sheet => None,
            AnnoView::Model => Some(drawing.current_anno_scale().factor()),
            AnnoView::Viewport(f) => Some(f),
        };
        Self { drawing, click, attmode, scale, all_visible: drawing.anno_all_visible(), remaining: MAX_LAYOUTS_PER_CLICK, blocks: HashMap::new() }
    }

    /// True for visible text at the point, or None when the layout limit stops this search.
    fn hits(&mut self, e: &'a Entity) -> Option<bool> {
        let EntityKind::Insert(ins) = &e.kind else { return Some(false) };
        let d = self.drawing;
        let AttribClick { at, aperture, frozen, .. } = self.click;
        if self.attmode == 0 || d.is_hidden_object(e.handle) || !e.common.visible || !layer_shown(d, &e.common.layer, frozen) {
            return Some(false);
        }
        let (f, by) = match self.scale {
            Some(scale) => match cadcraft_doc::anno_draw(e, scale, self.all_visible) {
                AnnoDraw::Hidden => return Some(false),
                AnnoDraw::Scaled { factor, by } => (factor, by),
                AnnoDraw::Plain => (1.0, Vec2::ZERO),
            },
            None => (1.0, e.common.moved_at_factor(1.0)),
        };
        // Test in the reference's scaled coordinates by undoing its per-scale translation.
        let at = at - by;
        let mut in_clip = None;
        for a in &ins.attribs {
            // A visibility state hides an attribute whatever ATTMODE says, as the renderer does.
            if a.invisible && self.attmode != 2 || a.modes.hidden || !attrib_reach(d, ins, a, (f, f)).is_some_and(|b| b.contains(at, aperture)) {
                continue;
            }
            let info = self
                .blocks
                .entry(&ins.block)
                .or_insert_with(|| d.block(&ins.block).map(|block| BlockInfo { block, definitions: block.attdefs_by_tag() }));
            let def = info.as_ref().and_then(|info| info.definitions.get(&TagKey(&a.tag)).copied());
            if !attribute_shown(d, e, a, def, frozen) {
                continue;
            }
            self.remaining = self.remaining.checked_sub(1)?;
            let b = text_box(d, ins, a, f);
            if !b.is_empty() && b.expand(aperture).contains(at) && *in_clip.get_or_insert_with(|| clip_keeps(ins, info.as_ref(), f, at)) {
                return Some(true);
            }
        }
        Some(false)
    }
}

fn layer_shown(d: &Drawing, layer: &str, frozen: &[String]) -> bool {
    d.layer(layer).is_none_or(|l| l.visible()) && !frozen.iter().any(|f| f.eq_ignore_ascii_case(layer))
}

/// Use the attribute's own layer, then the definition's layer. Layer 0 from the definition takes
/// the reference's layer; an attribute set on layer 0 itself stays on layer 0, as the renderer
/// and ordinary selection resolve it.
fn attribute_shown(d: &Drawing, e: &Entity, a: &Attrib, def: Option<&Entity>, frozen: &[String]) -> bool {
    if def.is_none() && a.props.is_empty() {
        return true;
    }
    if def.is_some_and(|def| !def.common.visible) {
        return false;
    }
    let from_definition = || def.map(|def| def.common.layer.as_str()).filter(|layer| *layer != "0");
    layer_shown(d, a.props.layer.as_deref().or_else(from_definition).unwrap_or(&e.common.layer), frozen)
}

fn clip_keeps(ins: &Insert, info: Option<&BlockInfo<'_>>, f: f64, p: Vec2) -> bool {
    let Some(c) = ins.clip.as_ref().filter(|c| c.enabled) else { return true };
    let Some(info) = info else { return true };
    let m = ins.transform(info.block.base.xy());
    let o = ins.insert.xy();
    let world: Vec<Vec2> = c.polygon().iter().map(|q| scaled(o, m.apply(*q), f)).collect();
    clip::polygon_contains(&world, p).is_none_or(|inside| inside != c.inverted)
}

/// The renderer's layout box, empty for text that draws no marks.
fn text_box(d: &Drawing, ins: &Insert, a: &Attrib, f: f64) -> Bounds2 {
    let edited = a.multiline.as_ref().is_some_and(|ml| a.text.value != ml.read_as);
    let scaled;
    let a = if f == 1.0 {
        a
    } else {
        scaled = scaled_text_copy(d, a, ins, f);
        &scaled
    };
    if let Some(ml) = &a.multiline {
        let m = &ml.mtext;
        let layout = if edited { layout_mtext_contents(d, m, &cadcraft_doc::mtext_literal(&a.text.value)) } else { layout_mtext_entity(d, m) };
        if layout.pieces.iter().any(|p| has_ink(&p.shaped)) { layout.bounds } else { Bounds2::EMPTY }
    } else {
        let (shaped, bounds) = place_text_entity(d, &a.text, &a.text.value);
        if has_ink(&shaped) { bounds } else { Bounds2::EMPTY }
    }
}

fn has_ink(shaped: &cadcraft_fonts::Shaped) -> bool {
    shaped.strokes.iter().chain(shaped.glyphs.iter().flatten()).any(|path| path.len() >= 2)
}

/// A reference's text extents over its annotation scales and their position offsets.
fn target_reach(d: &Drawing, e: &Entity) -> Option<Reach> {
    let EntityKind::Insert(ins) = &e.kind else { return None };
    if !editable(e) {
        return None;
    }
    let scales = draw_scales(e);
    let mut bounds = Bounds2::EMPTY;
    for a in &ins.attribs {
        match attrib_reach(d, ins, a, scales) {
            Some(Reach::Anywhere) => return Some(Reach::Anywhere),
            Some(Reach::Within(b)) => bounds = bounds.union(&b),
            None => {}
        }
    }
    if bounds.is_empty() {
        return None;
    }
    // Include every possible translation as well as the reference's shared placement.
    let mut moves = Bounds2::new(Vec2::ZERO, Vec2::ZERO);
    for by in e.common.anno_moves.iter().map(|m| m.by).filter(|by| by.is_finite()) {
        moves.add(by);
    }
    Some(Reach::Within(Bounds2 { min: bounds.min + moves.min, max: bounds.max + moves.max }))
}

fn draw_scales(e: &Entity) -> (f64, f64) {
    if !cadcraft_doc::is_annotative(e) {
        return (1.0, 1.0);
    }
    let (mut lo, mut hi) = (1.0f64, 1.0f64);
    for s in &e.common.anno_scales {
        let f = s.factor();
        if f.is_finite() && f > 0.0 {
            lo = lo.min(f);
            hi = hi.max(f);
        }
    }
    (lo * (1.0 - 1e-8), hi * (1.0 + 1e-8))
}

/// Where attribute `a` of `ins` can draw its text, at any scale in `scales` (smallest, largest),
/// from their own data only: `None` when nowhere (no finite anchor point).
///
/// Single-line text reaches its insertion and alignment points (scaled about the reference's
/// insertion point, as an annotative reference draws them), widened by [`REACH_HEIGHTS_PER_BYTE`]
/// heights per byte of its value and as many more. Fit text spans its two points at its own
/// height, and a backwards style mirrors that span about the insertion point, so both sides of it
/// are anchors too. Multiline text (inline codes change heights, widths and fonts, and lines wrap)
/// and aligned text (its height follows its width) have no such bound and are candidates
/// anywhere. So is text with no usable height of its own, stored or once scaled: it draws at its
/// style's height or TEXTSIZE ([`Drawing::text_height`]), which the list does not keep.
/// A finite anchor that is not finite once scaled reaches anywhere too: the box of the scales
/// that stay finite would miss text drawn at a scale in between.
fn attrib_reach(d: &Drawing, ins: &Insert, a: &Attrib, (lo, hi): (f64, f64)) -> Option<Reach> {
    // The renderer scales the stored height, then draws a height too small to use at the style's
    // height or TEXTSIZE. The smallest scale gives the smallest height.
    let usable_at_smallest = || {
        let mut t = a.text.clone();
        t.height *= lo;
        d.text_height(&t) == t.height
    };
    if a.multiline.is_some() || a.text.halign == HAlign::Aligned || d.text_height(&a.text) != a.text.height || (lo < 1.0 && !usable_at_smallest()) {
        return Some(Reach::Anywhere);
    }
    let t = &a.text;
    let height = [lo, hi].iter().map(|f| t.height * f).fold(0.0, f64::max);
    let wf = t.width_factor.abs();
    let wf = if wf.is_finite() { wf.max(1.0) } else { 1.0 };
    let bytes = t.value.len() as f64;
    let r = height * (REACH_HEIGHTS_PER_BYTE * (bytes + 1.0) * wf + REACH_HEIGHTS_PER_BYTE);
    if !r.is_finite() {
        return Some(Reach::Anywhere);
    }
    let (o, at) = (ins.insert.xy(), t.insert.xy());
    let span = t.align_pt.filter(|_| t.halign == HAlign::Fit).map(|q| at - (q.xy() - at));
    let mut b = Bounds2::EMPTY;
    let mut overflow = false;
    for q in std::iter::once(at).chain(t.align_pt.map(|q| q.xy())).chain(span) {
        // An anchor that is not finite is nowhere. One that overflows when scaled has no box.
        if !q.is_finite() {
            continue;
        }
        for f in [lo, hi] {
            let p = scaled(o, q, f);
            if p.is_finite() {
                b.add(p);
            } else {
                overflow = true;
            }
        }
    }
    if overflow {
        return Some(Reach::Anywhere);
    }
    (!b.is_empty()).then_some(Reach::Within(b.expand(r)))
}

/// `q` scaled by `f` about `o`, as an annotative reference draws its attributes; `q` itself at 1.
fn scaled(o: Vec2, q: Vec2, f: f64) -> Vec2 {
    if f == 1.0 { q } else { o + (q - o) * f }
}

/// Attribute `a` of `ins` scaled by `f` as the renderer draws an annotative reference's attributes
/// (`scale_annotative_attrib`), copying only its text and multiline text: the tag, prompt,
/// properties, and the multiline value it was read as stay behind. A text stored without a height
/// of its own is scaled from the height it is drawn at, as [`Drawing::anno_scaled`] scales it.
fn scaled_text_copy(d: &Drawing, a: &Attrib, ins: &Insert, f: f64) -> Attrib {
    let mut s = Attrib {
        tag: String::new(),
        text: a.text.clone(),
        invisible: a.invisible,
        constant: a.constant,
        prompt: String::new(),
        props: cadcraft_doc::AttribProps::default(),
        multiline: a.multiline.as_ref().map(|ml| cadcraft_doc::MultilineAttrib { mtext: ml.mtext.clone(), read_as: String::new() }),
        modes: a.modes,
    };
    s.text.height = d.text_height(&a.text);
    if let Some(ml) = &mut s.multiline {
        ml.mtext.height = d.mtext_height(&ml.mtext);
    }
    cadcraft_doc::scale_annotative_attrib(&mut s, ins.insert, f);
    s
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::{Attrib, AttribModes, AttribProps, Common, Drawing, EntityKind, HAlign, Insert, Text, TextStyle, VAlign};
    use cadcraft_geom::{Vec2, Vec3};
    use serde_json::json;

    use super::{AnnoView, AttribClick, Reach, TextSearch, attrib_reach};

    /// Whether the renderer draws anything of reference `e` inside `b`: what a display list of the
    /// reference alone holds there (its block's own geometry is far away).
    fn renderer_draws_in(d: &Drawing, e: &cadcraft_doc::Entity, b: &cadcraft_geom::Bounds2) -> bool {
        let list = crate::build_entities(d, std::iter::once(e), &crate::Options::default());
        list.prims.iter().any(|p| list.points(p).iter().any(|q| b.contains(*q)))
    }

    /// One visibility case: ATTMODE, the attribute's invisible flag, whether a visibility state
    /// hides it, its own layer, its definition's layer and visibility, the reference's layer,
    /// whether layer 0 is on, and the reference's clip boundary.
    type Case = (i64, bool, bool, Option<&'static str>, (Option<&'static str>, bool), &'static str, bool, Option<cadcraft_doc::ClipBoundary>);

    /// Every combination of the visibility settings the renderer draws attributes by.
    fn visibility_cases() -> Vec<Case> {
        let square = |x0: f64, inverted: bool| {
            let mut c =
                cadcraft_doc::ClipBoundary::new(vec![Vec2::new(x0, 0.0), Vec2::new(x0 + 20.0, 0.0), Vec2::new(x0 + 20.0, 20.0), Vec2::new(x0, 20.0)]);
            c.inverted = inverted;
            c
        };
        let clips = [None, Some(square(-5.0, false)), Some(square(30.0, false)), Some(square(-5.0, true)), Some(square(30.0, true))];
        let mut out = Vec::new();
        for attmode in [0, 1, 2] {
            for invisible in [false, true] {
                for hidden in [false, true] {
                    for own in [None, Some("ON"), Some("OFF"), Some("FRZ"), Some("0")] {
                        for def in [(None, true), (Some("0"), true), (Some("OFF"), true), (Some("ON"), false)] {
                            for reference in ["0", "ON", "OFF"] {
                                for zero_on in [true, false] {
                                    out.extend(clips.iter().map(|c| (attmode, invisible, hidden, own, def, reference, zero_on, c.clone())));
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Block "B": a line far from the attribute text and, with `def` set, the attribute's
    /// definition on that layer and with that visibility.
    fn block_with_definition(def: (Option<&str>, bool)) -> cadcraft_doc::Block {
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(900),
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-50.0, -50.0, 0.0), b: Vec3::new(-49.0, -50.0, 0.0) }),
        ));
        if let (Some(layer), visible) = def {
            let mut e = cadcraft_doc::Entity::new(cadcraft_doc::Handle(901), EntityKind::AttDef(attrib(text(Vec3::ZERO, "d", 1.0))));
            e.common.layer = layer.into();
            e.common.visible = visible;
            blk.entities.push(e);
        }
        blk
    }

    /// The pick takes attribute text exactly where the renderer draws it: ATTMODE, the invisible
    /// flag, a visibility state that hides the attribute, the attribute's own layer or its
    /// definition's (layer 0 from the definition being the reference's, layer 0 set on the
    /// attribute staying layer 0), the definition's visibility, layers off and frozen, layer 0 on
    /// or off, the reference's own visibility and layer, and its XCLIP boundary, normal and
    /// inverted (7,200 cases). Each case is drawn, and picked at the middle of the attribute's box.
    #[test]
    fn the_pick_takes_attribute_text_exactly_where_the_renderer_draws_it() {
        let mut d = Drawing::default();
        for (name, on, frozen) in [("ON", true, false), ("OFF", false, false), ("FRZ", true, true)] {
            d.ensure_layer(name);
            let l = d.layer_mut(name).unwrap();
            l.on = on;
            l.frozen = frozen;
        }
        let value = attrib(text(Vec3::new(5.0, 5.0, 0.0), "WWW", 1.0));
        let drawn_box = crate::place_text_entity(&d, &value.text, &value.text.value).1;
        let at = drawn_box.center();
        let cases = visibility_cases();
        let case_count = cases.len();
        let mut drawn_cases = 0;
        for (attmode, invisible, hidden, own, def, reference, zero_on, clip) in cases {
            d.header.set("ATTMODE", cadcraft_doc::HVal::Int(attmode));
            d.blocks.insert("B".into(), std::sync::Arc::new(block_with_definition(def)));
            d.ensure_layer("0");
            d.layer_mut("0").unwrap().on = zero_on;
            let mut a = value.clone();
            a.invisible = invisible;
            a.modes.hidden = hidden;
            a.props.layer = own.map(Into::into);
            let ins = Insert { block: "B".into(), insert: Vec3::ZERO, attribs: vec![a], clip, ..Insert::default() };
            let mut e = cadcraft_doc::Entity::new(cadcraft_doc::Handle(1000), EntityKind::Insert(ins));
            e.common.layer = reference.into();
            let drawn = renderer_draws_in(&d, &e, &drawn_box);
            let click = AttribClick { at, aperture: 0.0, picked: None, frozen: &[], anno: AnnoView::Model };
            let picked = TextSearch::new(&d, click, attmode).hits(&e);
            assert_eq!(
                picked,
                Some(drawn),
                "ATTMODE {attmode}, invisible {invisible}, hidden {hidden}, own layer {own:?}, definition {def:?}, reference on {reference}, layer 0 on {zero_on}, {e:?}"
            );
            drawn_cases += usize::from(drawn);
        }
        assert!(drawn_cases > 0 && drawn_cases < case_count, "both outcomes are exercised: {drawn_cases} drawn");
    }

    /// Layers a layout viewport freezes hide the attribute text the viewport would draw: the
    /// reference's own layer and the attribute's.
    #[test]
    fn layers_the_viewport_freezes_hide_attribute_text() {
        let mut d = Drawing::default();
        d.ensure_layer("VP");
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(900),
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-50.0, -50.0, 0.0), b: Vec3::new(-49.0, -50.0, 0.0) }),
        ));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let a = attrib(text(Vec3::new(5.0, 5.0, 0.0), "WWW", 1.0));
        let at = crate::place_text_entity(&d, &a.text, &a.text.value).1.center();
        let frozen = vec!["vp".to_string()];
        for (own, reference, shown) in [(None, "0", true), (Some("VP"), "0", false), (None, "VP", false), (Some("0"), "VP", false)] {
            let mut a = a.clone();
            a.props.layer = own.map(Into::into);
            let mut e = cadcraft_doc::Entity::new(
                cadcraft_doc::Handle(1000),
                EntityKind::Insert(Insert { block: "B".into(), attribs: vec![a], ..Insert::default() }),
            );
            e.common.layer = reference.into();
            let click = AttribClick { at, aperture: 0.0, picked: None, frozen: &frozen, anno: AnnoView::Viewport(1.0) };
            assert_eq!(TextSearch::new(&d, click, 1).hits(&e), Some(shown), "own {own:?}, reference on {reference}");
        }
    }

    fn mtext_at(insert: Vec3, height: f64, width: f64, contents: &str) -> cadcraft_doc::MText {
        serde_json::from_value(json!({ "insert": insert, "height": height, "width": width, "contents": contents })).unwrap()
    }

    fn text(at: Vec3, value: &str, height: f64) -> Text {
        Text {
            insert: at,
            align_pt: None,
            height,
            value: value.into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }
    }

    fn attrib(t: Text) -> Attrib {
        Attrib {
            tag: "T".into(),
            text: t,
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: AttribProps::default(),
            multiline: None,
            modes: AttribModes::default(),
        }
    }

    /// Every text of `variants` with each of `values` set by `set`.
    fn vary<T: Copy>(variants: &[Text], values: &[T], set: impl Fn(&mut Text, T)) -> Vec<Text> {
        let mut out = Vec::with_capacity(variants.len() * values.len());
        for t in variants {
            for v in values {
                let mut t = t.clone();
                set(&mut t, *v);
                out.push(t);
            }
        }
        out
    }

    /// The reach holds the box the renderer lays single-line attribute text out in, across the
    /// justifications, turns, width factors, heights, text lengths, Fit spans and the style flags
    /// that mirror or turn the text: 19,200 combinations. A height the text is not drawn at (0 or
    /// below: it takes TEXTSIZE) reaches anywhere instead.
    #[test]
    fn the_reach_holds_every_box_the_renderer_lays_single_line_text_out_in() {
        let styles: [(&str, bool, bool, bool); 4] =
            [("Standard", false, false, false), ("Back", true, false, false), ("Down", false, true, false), ("Up", false, false, true)];
        let mut d = Drawing::default();
        for (name, backwards, upside_down, vertical) in styles {
            d.text_styles.push(TextStyle { name: name.into(), backwards, upside_down, vertical, ..TextStyle::default() });
        }
        let ins = Insert { block: "B".into(), insert: Vec3::new(3.0, -2.0, 0.0), ..Insert::default() };
        let base = Text { align_pt: Some(Vec3::new(30.0, -4.0, 0.0)), ..text(Vec3::new(10.0, 5.0, 0.0), "W", 1.0) };
        let v = vary(&[base], &[HAlign::Left, HAlign::Center, HAlign::Right, HAlign::Middle, HAlign::Fit], |t, h| t.halign = h);
        let v = vary(&v, &[VAlign::Baseline, VAlign::Bottom, VAlign::Middle, VAlign::Top], |t, x| t.valign = x);
        let v = vary(&v, &styles.map(|s| s.0), |t, s| t.style = s.into());
        let v = vary(&v, &[0.0, 0.7, -2.5], |t, r| t.rotation = r);
        let v = vary(&v, &[1.0, 0.3, 3.5, -2.0], |t, w| t.width_factor = w);
        let v = vary(&v, &[1.0, 0.05, 40.0, 0.0, -3.0], |t, h| t.height = h);
        let v = vary(&v, &["W", "WWWWWWWWWWWW", "%%c50 Ø ü 漢字", " "], |t, s| t.value = s.into());
        assert_eq!(v.len(), 19_200);
        for t in v {
            let a = attrib(t);
            let drawn = crate::place_text_entity(&d, &a.text, &a.text.value).1;
            match attrib_reach(&d, &ins, &a, (1.0, 1.0)) {
                Some(Reach::Within(reach)) => assert!(drawn.is_empty() || reach.contains_box(&drawn), "{drawn:?} outside {reach:?} for {:?}", a.text),
                Some(Reach::Anywhere) => assert!(a.text.height <= 0.0, "only a text without its own height reaches anywhere: {:?}", a.text),
                None => panic!("single-line text with an anchor has a reach: {:?}", a.text),
            }
        }
    }

    /// The list keeps nothing a layout reads: after a text style change, the next click lays the
    /// attribute out with the new style. Its unwrapped multiline text widens with the style's
    /// width factor and is found on the widened part.
    #[test]
    fn a_kept_list_sees_a_text_style_change() {
        let mut d = Drawing::default();
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let mtext = mtext_at(Vec3::new(100.0, 0.0, 0.0), 1.0, 0.0, "AAAA");
        let mut a = attrib(text(Vec3::new(100.0, 0.0, 0.0), "AAAA", 1.0));
        a.multiline = Some(cadcraft_doc::MultilineAttrib { mtext: mtext.clone(), read_as: "AAAA".into() });
        let ins = Insert { block: "B".into(), insert: Vec3::new(100.0, 0.0, 0.0), attribs: vec![a], ..Insert::default() };
        let h = d.add(&cadcraft_doc::Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let narrow = crate::layout_mtext_entity(&d, &mtext).bounds;
        let mut targets = super::AttribTargets::default();
        let click = |at: Vec2| AttribClick { at, aperture: 0.01, picked: None, frozen: &[], anno: AnnoView::Model };
        let store = d.model.clone();
        let blank = super::attribute_reference_at(&d, &store, click(Vec2::new(130.0, 15.0)), &mut targets);
        assert_eq!(blank, None);
        if let Some(st) = d.text_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case("Standard")) {
            st.width_factor = 10.0;
        } else {
            d.text_styles.push(TextStyle { width_factor: 10.0, ..TextStyle::default() });
        }
        let wide = crate::layout_mtext_entity(&d, &mtext).bounds;
        let at = Vec2::new(f64::midpoint(narrow.max.x, wide.max.x), wide.center().y);
        assert!(wide.contains(at) && !narrow.expand(2.0).contains(at), "{narrow:?} {wide:?} {at:?}");
        let found = super::attribute_reference_at(&d, &store, click(at), &mut targets);
        assert_eq!(found, Some(h));
    }

    /// An annotative reference draws its attributes scaled about its insertion point: the reach
    /// covers every scale it lists.
    #[test]
    fn an_annotative_reach_holds_the_text_at_each_of_its_scales() {
        let d = Drawing::default();
        let ins = Insert { block: "B".into(), insert: Vec3::new(100.0, 100.0, 0.0), ..Insert::default() };
        let a = attrib(text(Vec3::new(104.0, 101.0, 0.0), "TAG-01", 2.5));
        let Some(Reach::Within(reach)) = attrib_reach(&d, &ins, &a, (0.5, 4.0)) else { panic!("bounded") };
        for f in [0.5, 1.0, 2.0, 4.0] {
            let mut e = cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), EntityKind::Insert(Insert { attribs: vec![a.clone()], ..ins.clone() }));
            e.common = Common::default();
            let scaled = cadcraft_doc::anno_scaled(&e, f);
            let EntityKind::Insert(s) = &scaled.kind else { panic!("an insert") };
            let t = &s.attribs.first().map(|a| a.text.clone()).unwrap_or_else(|| panic!("an attribute"));
            let drawn = crate::place_text_entity(&d, t, &t.value).1;
            assert!(reach.contains_box(&drawn), "scale {f}: {drawn:?} outside {reach:?}");
        }
    }

    /// A text with no usable height of its own draws at its style's fixed height, else at TEXTSIZE:
    /// one stored at 0 or at the 1e-9 a file reader keeps for 0, and one that an annotation scale
    /// makes that small (the renderer scales the stored height, then finds it too small). The pick
    /// finds such text where the renderer draws it, also far beyond what the stored height would
    /// reach, and a kept list finds it again where it draws after TEXTSIZE changes.
    #[test]
    fn text_without_a_usable_height_is_found_where_the_renderer_draws_it() {
        let mut cases = Vec::new();
        for stored in [0.0, 1e-9] {
            for fixed in [0.0, 60.0] {
                cases.extend([(stored, fixed, ("1:1", 1.0, 1.0)), (stored, fixed, ("1:2", 1.0, 2.0))]);
            }
        }
        cases.extend([(2e-9, 0.0, ("2:1", 2.0, 1.0)), (2e-9, 60.0, ("2:1", 2.0, 1.0))]);
        for (stored, fixed, (name, paper, drawing)) in cases {
            let case = format!("{name}, height {stored}, style height {fixed}");
            let mut d = Drawing::default();
            d.header.set("TEXTSIZE", cadcraft_doc::HVal::Real(40.0));
            match d.text_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case("Standard")) {
                Some(st) => st.height = fixed,
                None => d.text_styles.push(TextStyle { height: fixed, ..TextStyle::default() }),
            }
            let scale = cadcraft_doc::AnnoScale::new(name, paper, drawing);
            if d.anno_scale(name).is_none() {
                d.scales.push(scale.clone());
            }
            d.header.set("CANNOSCALE", cadcraft_doc::HVal::Str(name.into()));
            d.blocks.insert("B".into(), std::sync::Arc::new(block_with_definition((None, true))));
            let a = attrib(text(Vec3::new(5.0, 5.0, 0.0), "WWW", stored));
            let common = Common { anno_scales: vec![scale], ..Common::default() };
            let ins = Insert { block: "B".into(), insert: Vec3::ZERO, attribs: vec![a], ..Insert::default() };
            let h = d.add(&cadcraft_doc::Space::Model, common, EntityKind::Insert(ins)).unwrap();
            // The text as the renderer draws it: everything it draws except the block's line.
            let drawn = |d: &Drawing| {
                let e = d.model.get(h).unwrap();
                let list = crate::build_entities(d, std::iter::once(&**e), &crate::Options::default());
                let mut b = cadcraft_geom::Bounds2::EMPTY;
                for q in list.prims.iter().flat_map(|p| list.points(p).iter().copied()).filter(|q| q.x > -40.0) {
                    b.add(q);
                }
                b
            };
            let far = |b: cadcraft_geom::Bounds2| Vec2::new(b.min.x + b.width() * 0.9, b.center().y);
            let click = |at: Vec2| AttribClick { at, aperture: 0.0, picked: None, frozen: &[], anno: AnnoView::Model };
            let store = d.model.clone();
            let mut targets = super::AttribTargets::default();
            let first = drawn(&d);
            assert!(first.width() > 20.0, "{case}: drawn at the fallback height: {first:?}");
            let found = super::attribute_reference_at(&d, &store, click(far(first)), &mut targets);
            assert_eq!(found, Some(h), "{case}: at {:?} in {first:?}", far(first));
            let beyond = Vec2::new(first.max.x + first.width(), first.center().y);
            assert_eq!(super::attribute_reference_at(&d, &store, click(beyond), &mut targets), None, "{case}: beyond the text");
            // A larger TEXTSIZE draws the text that takes it larger; the kept list finds it there.
            d.header.set("TEXTSIZE", cadcraft_doc::HVal::Real(120.0));
            let second = drawn(&d);
            assert!(fixed > 0.0 || second.width() > first.width() * 2.0, "{case}: drawn at the new TEXTSIZE: {second:?}");
            let found = super::attribute_reference_at(&d, &store, click(far(second)), &mut targets);
            assert_eq!(found, Some(h), "{case}: after TEXTSIZE changes, at {:?} in {second:?}", far(second));
        }
    }

    /// Multiline and aligned text have no bound from their own data: candidates anywhere. Text
    /// with no finite anchor is nowhere.
    #[test]
    fn multiline_and_aligned_text_reach_anywhere_and_text_without_an_anchor_nowhere() {
        let d = Drawing::default();
        let ins = Insert::default();
        let mut aligned = attrib(text(Vec3::ZERO, "A", 1.0));
        aligned.text.halign = HAlign::Aligned;
        assert_eq!(attrib_reach(&d, &ins, &aligned, (1.0, 1.0)), Some(Reach::Anywhere));
        let mut multi = attrib(text(Vec3::ZERO, "A", 1.0));
        let mtext = mtext_at(Vec3::ZERO, 1.0, 0.0, "A");
        multi.multiline = Some(cadcraft_doc::MultilineAttrib { mtext, read_as: "A".into() });
        assert_eq!(attrib_reach(&d, &ins, &multi, (1.0, 1.0)), Some(Reach::Anywhere));
        let nowhere = attrib(text(Vec3::new(f64::NAN, 0.0, 0.0), "A", 1.0));
        assert_eq!(attrib_reach(&d, &ins, &nowhere, (1.0, 1.0)), None);
        let huge = attrib(text(Vec3::ZERO, "A", f64::MAX));
        assert_eq!(attrib_reach(&d, &ins, &huge, (1.0, 1.0)), Some(Reach::Anywhere), "a reach too large to box is anywhere");
    }

    /// An annotative reference's multiline columns keep the gutter and column height the renderer
    /// keeps (position, text height and width scale; the column lengths do not). The second column
    /// is found where [`crate::build_entities`] draws it, at a scale below 1 and a scale above 1.
    #[test]
    fn annotative_multiline_columns_are_found_where_the_renderer_draws_them() {
        // Factor 0.5 is the review's click. Factor 2 is the same columns drawn larger.
        for (name, paper, drawing) in [("2:1", 2.0, 1.0), ("1:2", 1.0, 2.0)] {
            let factor = drawing / paper;
            let mut d = Drawing::default();
            let scale = cadcraft_doc::AnnoScale::new(name, paper, drawing);
            d.scales.push(scale.clone());
            d.header.set("CANNOSCALE", cadcraft_doc::HVal::Str(name.into()));
            let mut blk = cadcraft_doc::Block::new("B");
            blk.entities.push(cadcraft_doc::Entity::new(
                cadcraft_doc::Handle(900),
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-1_000.0, -1_000.0, 0.0), b: Vec3::new(-999.0, -1_000.0, 0.0) }),
            ));
            d.blocks.insert("B".into(), std::sync::Arc::new(blk));
            let mut mtext = mtext_at(Vec3::ZERO, 1.0, 1.0, "A\\NB");
            mtext.columns = Some(cadcraft_doc::MTextColumns {
                kind: cadcraft_doc::MTextColumnType::Static,
                count: 2,
                gutter: 100.0,
                height: 10.0,
                ..cadcraft_doc::MTextColumns::default()
            });
            let mut a = attrib(text(Vec3::ZERO, "A\nB", 1.0));
            a.multiline = Some(cadcraft_doc::MultilineAttrib { mtext, read_as: "A\nB".into() });
            let ins = Insert { block: "B".into(), insert: Vec3::ZERO, attribs: vec![a], ..Insert::default() };
            let common = Common { anno_scales: vec![scale], ..Common::default() };
            let h = d.add(&cadcraft_doc::Space::Model, common, EntityKind::Insert(ins)).expect("added");
            let e = d.model.get(h).expect("stored").as_ref().clone();
            let scaled = cadcraft_doc::anno_scaled(&e, factor);
            let EntityKind::Insert(sins) = &scaled.kind else { panic!("an insert") };
            let laid = sins.attribs.first().and_then(|at| at.multiline_text()).expect("multiline");
            let layout = crate::layout_mtext_entity(&d, &laid).bounds;
            assert!(layout.max.x > 100.0 && layout.max.x < 150.0, "the renderer keeps the gutter of 100 at factor {factor}: {layout:?}");
            let list = crate::build_entities(&d, std::iter::once(&e), &crate::Options::default());
            assert!(list.prims.iter().flat_map(|p| list.points(p)).any(|q| q.x > 100.0), "build_entities draws the second column at factor {factor}");
            let store = d.model.clone();
            let mut targets = super::AttribTargets::default();
            let mut pick = |at: Vec2| {
                let click = AttribClick { at, aperture: 0.0, picked: None, frozen: &[], anno: AnnoView::Model };
                super::attribute_reference_at(&d, &store, click, &mut targets)
            };
            let inside = layout.center();
            assert_eq!(pick(inside), Some(h), "factor {factor} centre {inside:?} of {layout:?}");
            let past = Vec2::new(layout.max.x + 10.0, inside.y);
            assert_eq!(pick(past), None, "factor {factor}: {past:?} is outside the rendered box {layout:?}");
            if factor < 1.0 {
                let at = Vec2::new(100.6, -0.25);
                assert!(layout.contains(at), "the review click {at:?} is inside the rendered box {layout:?}");
                assert_eq!(pick(at), Some(h), "a click at {at:?} opens the editor");
            }
        }
    }

    /// Scaling an annotative attribute for the pick copies only the text the budget has paid for:
    /// an oversized tag, prompt or multiline read-as value is not copied, and the text and
    /// multiline text come out exactly as the renderer's transform leaves them.
    #[test]
    fn a_scaled_attribute_copy_leaves_its_metadata_behind() {
        let big = "T".repeat(2_000_000);
        let mut a = attrib(text(Vec3::new(10.0, 0.0, 0.0), "A", 1.0));
        a.tag = big.clone();
        a.prompt = big.clone();
        a.props.layer = Some(big.clone());
        let mtext = mtext_at(Vec3::new(10.0, 0.0, 0.0), 1.0, 4.0, "A");
        a.multiline = Some(cadcraft_doc::MultilineAttrib { mtext, read_as: big });
        let ins = Insert { block: "B".into(), insert: Vec3::new(2.0, 0.0, 0.0), attribs: vec![], ..Insert::default() };
        let copy = super::scaled_text_copy(&Drawing::default(), &a, &ins, 0.5);
        assert!(copy.tag.is_empty() && copy.prompt.is_empty() && copy.props.layer.is_none(), "metadata is not copied");
        let ml = copy.multiline.as_ref().expect("multiline text kept");
        assert!(ml.read_as.is_empty(), "the read-as value is not copied");
        let mut full = a.clone();
        cadcraft_doc::scale_annotative_attrib(&mut full, ins.insert, 0.5);
        assert_eq!(copy.text, full.text, "the text scales as the renderer scales it");
        assert_eq!(Some(&ml.mtext), full.multiline.as_ref().map(|m| &m.mtext), "the multiline text scales as the renderer scales it");
    }

    #[test]
    fn a_chunk_larger_than_one_refresh_can_finish_on_a_later_click() {
        let mut d = Drawing::default();
        d.blocks.insert("B".into(), std::sync::Arc::new(cadcraft_doc::Block::new("B")));
        let mut last = None;
        for i in 0..12 {
            let x = f64::from(i) * 100.0;
            let a = attrib(text(Vec3::new(x, 1.0, 0.0), "A", 1.0));
            let at = crate::place_text_entity(&d, &a.text, &a.text.value).1.center();
            let ins = Insert { block: "B".into(), insert: Vec3::new(x, 0.0, 0.0), attribs: vec![a], ..Insert::default() };
            let h = d.add(&cadcraft_doc::Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
            last = Some((h, at));
        }
        let (h, at) = last.unwrap();
        let batch = d.model.len() / 2;
        let mut targets = super::AttribTargets::default();
        assert!(!targets.refresh(&d, &d.model, batch));
        assert!(targets.refresh(&d, &d.model, batch));
        let click = AttribClick { at, aperture: 0.0, picked: None, frozen: &[], anno: AnnoView::Model };
        assert_eq!(super::attribute_reference_at(&d, &d.model, click, &mut targets), Some(h));
    }

    /// Scaling a finite anchor by the reference's largest supported factor overflows. The reach is
    /// then anywhere, so a finite scale between the ends (1.5, between 1 and 2) is still covered.
    /// A box of only the finite endpoint is too small.
    #[test]
    fn a_finite_anchor_that_overflows_when_scaled_reaches_anywhere() {
        let ins = Insert { block: "B".into(), insert: Vec3::ZERO, ..Insert::default() };
        let a = attrib(text(Vec3::new(9.0e307, 0.0, 0.0), "A", 1.0));
        // The same widening `draw_scales` applies to supported factors 1 and 2.
        let lo = 1.0 * (1.0 - 1e-8);
        let hi = 2.0 * (1.0 + 1e-8);
        let at = Vec2::new(9.0e307 * 1.5, 0.0);
        let finite = Vec2::new(9.0e307 * lo, 0.0);
        let upper: f64 = 9.0e307 * hi;
        assert!(at.is_finite() && finite.is_finite(), "{at:?} {finite:?}");
        assert!(!upper.is_finite(), "the cached upper endpoint overflows: {upper}");
        let radius = hi * (super::REACH_HEIGHTS_PER_BYTE * 2.0 * 1.0 + super::REACH_HEIGHTS_PER_BYTE);
        assert!((at.x - finite.x).abs() > radius, "the finite endpoint plus its radius cannot contain scale 1.5");
        assert_eq!(attrib_reach(&Drawing::default(), &ins, &a, (lo, hi)), Some(Reach::Anywhere));
    }
}
