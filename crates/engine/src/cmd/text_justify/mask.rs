//! TEXTMASK and TEXTUNMASK: a mask behind a text, so that what is drawn under it does not run
//! through the words.
//!
//! A mask is an object of its own, a wipeout or a solid, on the layer of its text. It carries the
//! mark [`APP`] as extended data and is in a group with its text: so they are picked, moved and
//! copied together, the copied text over the copied mask, and a saved drawing keeps the pair. A text
//! and the marked objects it is alone in a group with are what these commands replace and take away.

use std::collections::{HashMap, HashSet};

use cadcraft_color::Color;
use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, RawTag, Solid, Transparency, Wipeout, set_xdata_app, xdata_of};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::enclose::{TextBox, offset_factor};
use crate::cmd::curves::KW;
use crate::cmd::groups;
use crate::cmd::helpers::lwpoly;
use crate::cmd::machines::{SelOutcome, SelectPhase, SelectRun, number};
use crate::cmd::props::{LeftOut, parse_color, working_set};
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn specs() -> [CommandSpec; 2] {
    [
        CommandSpec::new("textmask", "Mask Behind Text", run_mask)
            .menu(&["Tools", "Additional Tools", "Mask Behind Text"])
            .params(
                "{handles? (default the selection; TEXT and MTEXT of the current space), \
                 type?: \"wipeout\" (default: the background colour) | \"solid\", color? (of a solid: name, number 1-255 or \"r,g,b\"; default 8), \
                 offset? (how far the mask reaches past the text, as a factor of the text height; default 0.35)} \
                 → {handles (the masks, in draw order), ignored, locked, message?}. The masks come to the front of the draw order, their texts and the \
                 masked texts they touch above them, and so do circles, slots and rectangles about the middle of a text, as TCIRCLE draws them. Mask and text are on the text's layer and in one group, and the mask joins the other groups of the text; \
                 a text that has a mask gets a new one in its place",
            )
            .interactive(|s| Ok(Box::new(MaskM::new(s)))),
        CommandSpec::new("textunmask", "Remove Mask Behind Text", run_unmask)
            .menu(&["Tools", "Additional Tools", "Remove Mask Behind Text"])
            .params("{handles? (default the selection; texts with a mask of TEXTMASK, or the masks)} → {removed (masks), locked}. The texts stay")
            .interactive(|_| Ok(Box::new(SelectRun::new("textunmask", "TEXTUNMASK")))),
    ]
}

/// The extended data that marks a mask.
const APP: &str = "CADCRAFT_TEXTMASK";

/// TEXTMASK's settings, kept for the next time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskOptions {
    /// A solid in `color` instead of a wipeout.
    pub solid: bool,
    pub color: Color,
    /// How far the mask reaches past the text, as a factor of the text height.
    pub offset: f64,
}

impl Default for MaskOptions {
    fn default() -> Self {
        // Grey 8: black and white letters are both read on it.
        MaskOptions { solid: false, color: Color::Index(8), offset: 0.35 }
    }
}

/// A colour a mask can have: one of its own, not its layer's or block's.
fn own_color(c: Color) -> Option<Color> {
    matches!(c, Color::Index(_) | Color::True(_)).then_some(c)
}

fn is_mask(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Wipeout(_) | EntityKind::Solid(_)) && xdata_of(&e.common.xdata, APP).is_some()
}

fn is_text(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_))
}

/// The description of the groups TEXTMASK makes, which tells them from those the user made.
const PAIR: &str = "Text and its mask";

/// Put the new mask of each text, by text in `new`, in the groups the text is in, and in those that
/// hold a mask it replaces, by that mask in `replaced`: what is picked through any of them takes
/// the mask along.
fn join_groups(d: &mut Drawing, new: &HashMap<Handle, Handle>, replaced: &HashMap<Handle, Handle>) {
    for g in &mut d.groups {
        let mut seen = HashSet::new();
        let join: Vec<Handle> =
            g.members.iter().filter_map(|h| new.get(h).or_else(|| replaced.get(h)).copied()).filter(|m| seen.insert(*m)).collect();
        if !join.is_empty() {
            g.members.retain(|h| !replaced.contains_key(h));
            g.members.extend(join);
        }
    }
}

/// The masks of a text and the groups that tie them to it.
#[derive(Default)]
struct Masks {
    handles: Vec<Handle>,
    groups: Vec<usize>,
}

/// The texts that have masks: each alone with them in a group.
fn masked(d: &Drawing) -> HashMap<Handle, Masks> {
    let mut out: HashMap<Handle, Masks> = HashMap::new();
    for (i, g) in d.groups.iter().enumerate() {
        let (mut text, mut masks) = (None, Vec::new());
        // Stops at the first other member, so that large groups cost nothing.
        let pair = g.members.iter().filter_map(|h| d.entity(*h)).all(|e| {
            if is_mask(e) {
                masks.push(e.handle);
                return true;
            }
            is_text(e) && text.replace(e.handle).is_none()
        });
        if let Some(t) = text.filter(|_| pair && !masks.is_empty()) {
            let m = out.entry(t).or_default();
            m.handles.extend(masks);
            m.groups.push(i);
        }
    }
    out
}

/// The corners of the mask of a text in `b`, round it.
fn corners(b: &TextBox, offset: f64) -> [Vec2; 4] {
    let half = b.half + Vec2::new(1.0, 1.0) * (offset * b.text_height);
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| b.center + Vec2::new(x * half.x, y * half.y).rotate(b.rot))
}

fn mask(b: &TextBox, o: &MaskOptions) -> EntityKind {
    let c = corners(b, o.offset);
    if o.solid {
        // A solid's corners go across, not round.
        return EntityKind::Solid(Solid { corners: [c[0], c[1], c[3], c[2]].map(|p| p.to3(b.z)) });
    }
    EntityKind::Wipeout(Wipeout { boundary: c.to_vec() })
}

/// Those of the boxes `all` that touch one of `boxes`.
fn touching(mut boxes: Vec<Bounds2>, all: impl Iterator<Item = (Handle, Bounds2)>) -> HashSet<Handle> {
    boxes.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    let widest = boxes.iter().map(|b| b.max.x - b.min.x).fold(0.0, f64::max);
    all.filter(|(_, b)| {
        // Only those that start close enough to the left of it to reach it.
        let from = boxes.partition_point(|m| m.min.x < b.min.x - widest);
        boxes.iter().skip(from).take_while(|m| m.min.x <= b.max.x).any(|m| m.intersects(b))
    })
    .map(|(h, _)| h)
    .collect()
}

/// The middle of `e` when it can be a frame of TCIRCLE: a circle, a slot or a rectangle.
fn frame_middle(e: &Entity) -> Option<Vec2> {
    match &e.kind {
        EntityKind::Circle(c) => Some(c.center.xy()),
        EntityKind::LwPolyline(p) if p.closed && matches!(p.vertices.len(), 2 | 4) => {
            Some(p.vertices.iter().fold(Vec2::ZERO, |sum, v| sum + v.p) / p.vertices.len() as f64)
        }
        _ => None,
    }
}

/// The most boxes [`shown_at`] works out at other scales for one command.
const MAX_OTHER_SCALES: usize = 20_000;

/// Where the text `e` is drawn in `view` and at each of its annotation scales: it shows there once
/// the scale is changed. None when that would take more than the `left` boxes.
fn shown_at(d: &Drawing, view: Option<f64>, e: &Entity, left: &mut usize) -> Option<Vec<Bounds2>> {
    let scales: Vec<f64> = e.common.anno_scales.iter().filter(|s| s.is_valid()).map(|s| s.factor()).collect();
    *left = left.checked_sub(scales.len())?;
    let views = std::iter::once(view).chain(scales.into_iter().map(Some));
    Some(views.filter_map(|v| TextBox::of(d, v, e)).map(|b| Bounds2::from_points(corners(&b, 0.0))).collect())
}

/// What TEXTMASK did.
struct Done {
    masks: Vec<Handle>,
    ignored: usize,
    left_out: LeftOut,
    /// Made while a block is open in the Block Editor or edited in place: a block definition has no
    /// groups, so saving it parts the masks from their texts.
    in_block: bool,
}

/// Said then.
const PARTED: &str = "Saved back to its block, a mask is no longer tied to its text: to change or remove it, select the mask itself.";

/// Said of solid masks: the drawing area draws the fills of the objects before their lines (#3064).
const LINES_SHOW: &str = "On the screen, lines can still show over a solid mask; exported images hide them. A wipeout hides them in both.";

impl Done {
    /// What the user should know about the masks made with `o`.
    fn notes(&self, o: &MaskOptions) -> impl Iterator<Item = &'static str> {
        [(self.in_block, PARTED), (o.solid, LINES_SHOW)].into_iter().filter(|(said, _)| *said).map(|(_, note)| note)
    }
}

/// A text to mask.
struct Item {
    text: Handle,
    layer: String,
    visible: bool,
    mask: EntityKind,
}

/// Put masks behind the texts among `hs`, in place of those they have.
fn apply(s: &mut Session, hs: Vec<Handle>, o: &MaskOptions) -> Result<Done> {
    let space = s.space();
    let d = s.doc()?;
    let had = masked(d);
    // A mask is picked with its text: it is no object left out.
    let hs = hs.into_iter().filter(|h| !d.entity(*h).is_some_and(|e| is_mask(e))).collect();
    let (free, mut left_out) = LeftOut::split(s, hs)?;
    let old: Vec<Handle> = free.iter().filter_map(|h| had.get(h)).flat_map(|m| m.handles.iter().copied()).collect();
    let (gone, kept) = LeftOut::split(s, old)?;
    left_out.join(&kept);
    let gone: HashSet<Handle> = gone.into_iter().collect();
    // A mask that can't be taken away would stay beside the new one.
    let stuck = |h: &Handle| had.get(h).is_some_and(|m| m.handles.iter().any(|m| !gone.contains(m)));
    let wanted: HashSet<Handle> = free.iter().copied().filter(|h| !stuck(h)).collect();
    let (mut items, mut covered, mut middles) = (Vec::new(), Vec::new(), Vec::new());
    for e in d.space(&space).into_iter().flat_map(|st| st.iter()).filter(|e| wanted.contains(&e.handle) && is_text(e)) {
        let Some(b) = TextBox::of(d, s.anno_view(), e) else { continue };
        let reach = corners(&b, o.offset);
        if !reach.iter().all(|p| p.is_finite()) {
            return Err(EngineError::Other("The masks would be too large.".into()));
        }
        covered.push(Bounds2::from_points(reach));
        let near = Vec2::new(1.0, 1.0) * (1e-3 * b.text_height);
        middles.push(Bounds2::from_points([b.center - near, b.center + near]));
        items.push(Item { text: e.handle, layer: e.common.layer.clone(), visible: e.common.visible, mask: mask(&b, o) });
    }
    let ignored = wanted.len() - items.len();
    if items.is_empty() {
        return Err(EngineError::Other(left_out.note(0).unwrap_or_else(|| "No text to mask.".into())));
    }
    // The texts masked before that a new mask would hide. The others keep their place, and with it
    // what was drawn over them since. So do those outside the working set of a reference edited in
    // place, which can't be edited.
    let working = working_set(d);
    let can_move = |h: &Handle| working.as_ref().is_none_or(|w| w.contains(h));
    let now: HashSet<Handle> = items.iter().map(|i| i.text).collect();
    let (mut boxes, mut unknown, mut left) = (Vec::new(), Vec::new(), MAX_OTHER_SCALES);
    for e in had.keys().filter(|h| !now.contains(h) && can_move(h)).filter_map(|h| d.entity(*h)) {
        match shown_at(d, s.anno_view(), e, &mut left) {
            Some(at) => boxes.extend(at.into_iter().map(|b| (e.handle, b))),
            None => unknown.push(e.handle),
        }
    }
    let mut hidden = touching(covered, boxes.into_iter());
    // Rather moved than lost behind a mask.
    hidden.extend(unknown);
    // A mask reaches past the frame round its text, which would be cut.
    let round = d.space(&space).into_iter().flat_map(|st| st.iter()).filter(|e| can_move(&e.handle));
    let frames = touching(middles, round.filter_map(|e| Some((e.handle, Bounds2::from_points([frame_middle(e)?])))));
    groups::room_for(d, items.iter().filter(|i| !had.contains_key(&i.text)).count(), "textmask")?;

    let d = s.doc_mut()?;
    let mut masks = Vec::with_capacity(items.len());
    let order: Vec<Handle> = items.iter().map(|i| i.text).collect();
    let (mut of, mut replaced) = (HashMap::new(), HashMap::new());
    for item in items {
        let old = had.get(&item.text).map_or(&[][..], |m| &m.handles);
        for h in old {
            d.remove_entity(*h);
        }
        let mut common =
            Common { layer: item.layer, visible: item.visible, color: o.color, transparency: Transparency::Percent(0), ..Common::default() };
        if !o.solid {
            common.color = Color::ByLayer;
        }
        set_xdata_app(&mut common.xdata, APP, Some(&[RawTag { code: 1070, value: "1".into() }]));
        let h = d.add(&space, common, item.mask)?;
        masks.push(h);
        of.insert(item.text, h);
        replaced.extend(old.iter().map(|o| (*o, h)));
    }
    // The texts above all the new masks: the mask of one does not cover the one beside it.
    if let Some(st) = d.space_mut(&space) {
        let raised = |set: &dyn Fn(&Handle) -> bool| st.iter().map(|e| e.handle).filter(|h| set(h)).collect::<Vec<Handle>>();
        let (frames, texts) = (raised(&|h| frames.contains(h)), raised(&|h| now.contains(h) || hidden.contains(h)));
        for h in frames.into_iter().chain(texts) {
            st.bring_to_front(h);
        }
    }
    join_groups(d, &of, &replaced);
    let texts = masks.iter().zip(order).filter(|(_, t)| !had.contains_key(t));
    let new = texts.map(|(mask, text)| vec![text, *mask]).collect();
    groups::add_unnamed(s, new, PAIR)?;
    let in_block = working.is_some() || s.state()?.edited_key().is_some();
    Ok(Done { masks, ignored, left_out, in_block })
}

fn run_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let mut o = MaskOptions::default();
    if let Some(v) = given("offset") {
        o.offset = v.as_f64().and_then(offset_factor).ok_or_else(|| bad("textmask", "`offset` must be a number, 0 or more"))?;
    }
    o.solid = match str_param(p, "type") {
        None | Some("wipeout") => false,
        Some("solid") => true,
        Some(v) => return Err(bad("textmask", format!("`type` must be \"wipeout\" or \"solid\", got \"{v}\""))),
    };
    if let Some(v) = given("color") {
        if !o.solid {
            return Err(bad("textmask", "`color` is for a \"solid\" mask; a wipeout has the background colour"));
        }
        o.color = parse_color(v)
            .and_then(own_color)
            .ok_or_else(|| bad("textmask", "`color` must be a colour name, a number from 1 to 255 or \"r,g,b\""))?;
    }
    let hs = targets(s, p)?;
    let done = apply(s, hs, &o)?;
    let mut r = json!({ "handles": done.masks.iter().map(|h| h.hex()).collect::<Vec<_>>(), "ignored": done.ignored });
    let notes: Vec<&str> = done.notes(&o).collect();
    if !notes.is_empty() {
        r["message"] = json!(notes.join(" "));
    }
    done.left_out.add_to(&mut r, done.masks.len());
    Ok(r)
}

fn run_unmask(s: &mut Session, p: &Value) -> Result<Value> {
    let hs: HashSet<Handle> = targets(s, p)?.into_iter().collect();
    let d = s.doc()?;
    let had = masked(d);
    // A mask whose group was taken apart is still one when it is picked itself.
    let mut masks: Vec<Handle> = hs.iter().copied().filter(|h| d.entity(*h).is_some_and(|e| is_mask(e))).collect();
    masks.extend(had.iter().filter(|(t, _)| hs.contains(t)).flat_map(|(_, m)| m.handles.iter().copied()));
    let (gone, left_out) = LeftOut::split(s, masks)?;
    if gone.is_empty() {
        let mut r = json!({ "removed": 0 });
        left_out.add_to(&mut r, 0);
        if r.get("message").is_none() {
            r["message"] = json!("No masked text selected.");
        }
        return Ok(r);
    }
    let erased: HashSet<Handle> = gone.iter().copied().collect();
    // The groups TEXTMASK made hold nothing but the text now. One the user made stays.
    let over: Vec<usize> = had
        .values()
        .filter(|m| m.handles.iter().all(|h| erased.contains(h)))
        .flat_map(|m| m.groups.iter().copied())
        .filter(|i| d.groups.get(*i).is_some_and(|g| g.name.starts_with('*') && g.description == PAIR))
        .collect();
    groups::ungroup(s, &over)?;
    let d = s.doc_mut()?;
    for h in &gone {
        d.remove_entity(*h);
    }
    let mut r = json!({ "removed": gone.len() });
    left_out.add_to(&mut r, gone.len());
    Ok(r)
}

/// The most masks shown before they are made.
const MAX_PREVIEW: usize = 2000;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Select,
    Type,
    Color,
    Offset,
}

struct MaskM {
    opts: MaskOptions,
    ask: Ask,
    sel: SelectPhase,
    /// The boxes of the texts picked so far, to show the masks.
    boxes: Vec<TextBox>,
}

impl MaskM {
    fn new(s: &Session) -> Self {
        MaskM { opts: s.last_used.text_mask, ask: Ask::Select, sel: SelectPhase::default(), boxes: Vec::new() }
    }

    fn type_name(&self) -> &'static str {
        if self.opts.solid { "Solid" } else { "Wipeout" }
    }

    fn say_settings(&self, s: &mut Session) {
        let color = if self.opts.solid { format!(", Color = {}", self.opts.color.name()) } else { String::new() };
        s.echo(format!("Current settings: Mask type = {}{color}, Offset = {}", self.type_name(), self.opts.offset));
    }

    fn measure(&mut self, s: &Session) -> Result<()> {
        let d = s.doc()?;
        self.boxes = if self.sel.picked.len() > MAX_PREVIEW {
            Vec::new()
        } else {
            self.sel.picked.iter().filter_map(|h| d.entity(*h)).filter(|e| is_text(e)).filter_map(|e| TextBox::of(d, s.anno_view(), e)).collect()
        };
        Ok(())
    }

    fn finish(&self, s: &mut Session, hs: Vec<Handle>) -> Result<Step> {
        let done = match apply(s, hs, &self.opts) {
            Ok(done) => done,
            Err(EngineError::Other(why)) => {
                s.echo(why);
                return Ok(Step::Done);
            }
            Err(e) => return Err(e),
        };
        s.last_used.text_mask = self.opts;
        let n = done.masks.len();
        s.echo(if n == 1 { "1 text masked.".to_string() } else { format!("{n} texts masked.") });
        if done.ignored > 0 {
            s.echo(if done.ignored == 1 {
                "1 object has no text to mask.".to_string()
            } else {
                format!("{} objects have no text to mask.", done.ignored)
            });
        }
        if let Some(note) = done.left_out.note(n) {
            s.echo(note);
        }
        for note in done.notes(&self.opts) {
            s.echo(note);
        }
        if !self.opts.solid && s.doc()?.header.i64("WIPEOUTFRAME", 1) != 0 {
            s.echo("The masks show their outlines; set WIPEOUTFRAME to 0 to hide them.");
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// The answer `i` to a question about the settings; the prompt for the texts comes back.
    fn set(&mut self, s: &mut Session, i: &Input) {
        if *i == Input::Enter {
            self.ask = if self.ask == Ask::Type && self.opts.solid { Ask::Color } else { Ask::Select };
            return;
        }
        match (self.ask, i) {
            (Ask::Type, Input::Keyword(k)) => {
                self.opts.solid = k == "Solid";
                self.ask = if self.opts.solid { Ask::Color } else { Ask::Select };
            }
            (Ask::Color, Input::Text(t)) => match Color::parse(t).and_then(own_color) {
                Some(c) => {
                    self.opts.color = c;
                    self.ask = Ask::Select;
                }
                None => s.refuse("Requires a color name, a number from 1 to 255 or Red,Green,Blue."),
            },
            (Ask::Offset, Input::Text(t)) => match number(t).and_then(offset_factor) {
                Some(f) => {
                    self.opts.offset = f;
                    self.ask = Ask::Select;
                }
                None => s.refuse("Requires a number, 0 or more."),
            },
            _ => s.refuse("Requires one of the options."),
        }
    }
}

impl Interactive for MaskM {
    fn name(&self) -> &'static str {
        "TEXTMASK"
    }
    fn holds_object(&self) -> bool {
        !self.sel.picked.is_empty()
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.say_settings(s);
        self.sel = SelectPhase::begin(s);
        if self.sel.done { self.finish(s, self.sel.picked.clone()) } else { Ok(Step::Continue) }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            Ask::Select => self.sel.prompt().kw(&["Type", "Offset"]),
            Ask::Type => Prompt::new("Enter mask type", KW).kw(&["Wipeout", "Solid"]).default(self.type_name()),
            Ask::Color => Prompt::new("Enter color name or number (1-255) or Red,Green,Blue", Accept::TEXT).default(self.opts.color.name()),
            Ask::Offset => Prompt::new("Enter offset as a factor of the text height", Accept::NUMBER).default(self.opts.offset.to_string()),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        if self.ask != Ask::Select {
            self.set(s, &i);
            return Ok(Step::Continue);
        }
        match &i {
            Input::Keyword(k) if k == "Type" => self.ask = Ask::Type,
            Input::Keyword(k) if k == "Offset" => self.ask = Ask::Offset,
            _ => match self.sel.feed(s, &i)? {
                SelOutcome::More => self.measure(s)?,
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => return self.finish(s, hs),
            },
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _s: &Session, _c: Vec2) -> Vec<EntityKind> {
        let outline = |b: &TextBox| corners(b, self.opts.offset).map(cadcraft_geom::PolyVertex::new);
        self.boxes.iter().map(outline).filter(|c| c.iter().all(|v| v.p.is_finite())).map(|c| lwpoly(c.to_vec(), true)).collect()
    }
}
