//! TCIRCLE: circles, slots or rectangles around texts.

use cadcraft_doc::{AnnoDraw, Drawing, Entity, EntityKind, Handle, LwPolyline, MText, Text};
use cadcraft_geom::{Bounds2, PolyVertex, Vec2};
use serde_json::{Value, json};

use super::{frame, runs_down};
use crate::cmd::curves::KW;
use crate::cmd::helpers::{circle, lwpoly, raised};
use crate::cmd::machines::{SelOutcome, SelectPhase, number};
use crate::cmd::txt2mtxt::elevation;
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("tcircle", "Draw Frames Around Text", run)
        .menu(&["Tools", "Additional Tools", "Draw Frames Around Text"])
        .params(
            "{handles? (default the selection; TEXT, MTEXT and attribute definitions of the current space), \
             offset? (the gap between text and frame, as a factor of the text height; default 0.35), \
             shape?: \"circle\" (default) | \"slot\" | \"rectangle\", \
             size?: \"variable\" (default: each frame fits its text) | \"constant\" (all as large as the largest needs), \
             same?: \"width\" | \"height\" | \"both\" (default; what constant slots and rectangles share)} \
             → {handles (the frames, in the order of the texts), ignored (objects without text to frame)}. Circles and closed polylines \
             on the current layer, turned with their texts",
        )
        .interactive(|s| Ok(Box::new(EncloseM::new(s))))
}

/// The frames TCIRCLE draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameShape {
    Circle,
    Slot,
    Rectangle,
}

/// What the frames of one TCIRCLE have in common: nothing (each fits its text), or a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSize {
    Width,
    Height,
    Both,
}

/// TCIRCLE's answers, offered again the next time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameOptions {
    pub shape: FrameShape,
    /// The gap between text and frame, as a factor of the text height.
    pub offset: f64,
    pub constant: bool,
    /// What constant slots and rectangles share.
    pub same: SameSize,
}

impl Default for FrameOptions {
    fn default() -> Self {
        FrameOptions { shape: FrameShape::Circle, offset: 0.35, constant: false, same: SameSize::Both }
    }
}

/// The box around what a text draws, turned with it.
#[derive(Clone, Copy, Debug)]
pub(super) struct TextBox {
    pub(super) center: Vec2,
    /// Half its width, along the text, and half its height.
    pub(super) half: Vec2,
    pub(super) rot: f64,
    pub(super) text_height: f64,
    pub(super) z: f64,
}

impl TextBox {
    /// Around the points `drawn` and, up and down, the band `line` of a line of text when the
    /// points reach into it: `a` and `A` beside each other get frames of one height.
    fn around(drawn: impl Iterator<Item = Vec2>, line: Option<(f64, f64)>, rot: f64, text_height: f64, z: f64) -> Option<TextBox> {
        let rot = if rot.is_finite() { rot } else { 0.0 };
        let mut b = Bounds2::from_points(drawn.filter(|p| p.is_finite()).map(|p| p.rotate(-rot)));
        if b.is_empty() {
            return None;
        }
        if let Some((low, high)) = line
            && low <= b.max.y
            && high >= b.min.y
        {
            b.min.y = b.min.y.min(low);
            b.max.y = b.max.y.max(high);
        }
        let half = Vec2::new(b.max.x - b.min.x, b.max.y - b.min.y) * 0.5;
        Some(TextBox { center: b.center().rotate(rot), half, rot, text_height, z })
    }

    fn of_text(d: &Drawing, t: &Text) -> Option<TextBox> {
        let t = Text { height: d.text_height(t), ..t.clone() };
        let f = frame(d, &t);
        let drawn = cadcraft_render::place_text_entity(d, &t, &t.value).0;
        let base = f.start.rotate(-f.rot).y;
        let line = if f.upside_down { (base - f.height, base) } else { (base, base + f.height) };
        // The letters of a vertical style stand below each other.
        let line = (!runs_down(&f.font)).then_some(line);
        TextBox::around(drawn.outlines().into_iter().flatten(), line, f.rot, f.height, elevation(&t))
    }

    fn of_mtext(d: &Drawing, m: &MText) -> Option<TextBox> {
        let laid = cadcraft_render::layout_mtext_entity(d, m);
        let column = d.text_style(&m.style).is_some_and(|ts| runs_down(&cadcraft_render::style_font(ts)));
        let line = laid.line_starts.first().filter(|_| !column).map(|p| {
            let base = p.rotate(-m.rotation).y;
            (base, base + laid.first_line_height)
        });
        TextBox::around(laid.strokes.into_iter().flatten(), line, m.rotation, d.mtext_height(m), m.insert.z)
    }

    /// The box of the text `e`, as it is drawn at the scale of `view`; none when it is not a text
    /// or draws nothing.
    pub(super) fn of(d: &Drawing, view: Option<f64>, e: &Entity) -> Option<TextBox> {
        if !matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_)) {
            return None;
        }
        let scaled;
        let kind = match d.anno_draw_in(e, view) {
            AnnoDraw::Plain => &e.kind,
            AnnoDraw::Hidden => return None,
            AnnoDraw::Scaled { factor, by } => {
                scaled = d.anno_placed(e, factor, by);
                &scaled.kind
            }
        };
        // Text set to match the layout's orientation is drawn upright.
        let turned = |rotation: f64| if e.common.matches_layout_orientation() { 0.0 } else { rotation };
        match kind {
            EntityKind::Text(t) => TextBox::of_text(d, &Text { rotation: turned(t.rotation), ..t.clone() }),
            // An attribute definition shows its tag, and is drawn turned all the same.
            EntityKind::AttDef(a) => TextBox::of_text(d, &Text { value: a.tag.clone(), ..a.text.clone() }),
            EntityKind::MText(m) => TextBox::of_mtext(d, &MText { rotation: turned(m.rotation), ..m.clone() }),
            _ => None,
        }
    }
}

/// The frames around `boxes`, one for each.
fn frames(boxes: &[TextBox], o: &FrameOptions) -> Vec<EntityKind> {
    let largest = |sizes: &mut dyn Iterator<Item = f64>| sizes.fold(0.0, f64::max);
    let gap = |b: &TextBox| o.offset * b.text_height;
    if o.shape == FrameShape::Circle {
        let radius = |b: &TextBox| b.half.len() + gap(b);
        let all = o.constant.then(|| largest(&mut boxes.iter().map(radius)));
        return boxes.iter().map(|b| raised(circle(b.center, all.unwrap_or_else(|| radius(b))), b.z)).collect();
    }
    // Half the height first: a slot's ends are as round as it is high, and its text has to fit
    // between them.
    let high = |b: &TextBox| b.half.y + gap(b);
    let one_height = (o.constant && o.same != SameSize::Width).then(|| largest(&mut boxes.iter().map(high)));
    let high = |b: &TextBox| one_height.unwrap_or_else(|| high(b));
    let wide = |b: &TextBox| b.half.x + if o.shape == FrameShape::Slot { high(b) } else { gap(b) };
    let one_width = (o.constant && o.same != SameSize::Height).then(|| largest(&mut boxes.iter().map(wide)));
    boxes.iter().map(|b| outline(b, o.shape, Vec2::new(one_width.unwrap_or_else(|| wide(b)), high(b)))).collect()
}

/// A slot or rectangle of half the size `half` about the middle of `b`.
fn outline(b: &TextBox, shape: FrameShape, half: Vec2) -> EntityKind {
    let at = |x: f64, y: f64, bulge: f64| PolyVertex { bulge, ..PolyVertex::new(b.center + Vec2::new(x, y).rotate(b.rot)) };
    let Vec2 { x, y } = half;
    let vertices = match shape {
        // Half circles at both ends; with nothing between them they are the whole of it.
        FrameShape::Slot if x - y > 1e-9 * y => {
            let end = x - y;
            vec![at(-end, -y, 0.0), at(end, -y, 1.0), at(end, y, 0.0), at(-end, y, 1.0)]
        }
        FrameShape::Slot => vec![at(0.0, -y, 1.0), at(0.0, y, 1.0)],
        _ => vec![at(-x, -y, 0.0), at(x, -y, 0.0), at(x, y, 0.0), at(-x, y, 0.0)],
    };
    match lwpoly(vertices, true) {
        EntityKind::LwPolyline(p) => EntityKind::LwPolyline(LwPolyline { elevation: b.z, ..p }),
        k => k,
    }
}

/// The boxes of the texts among `hs`, each object once, and how many of them have no text to
/// frame: other objects, texts that draw nothing and texts of another space.
fn boxes(s: &Session, hs: &[Handle]) -> Result<(Vec<TextBox>, usize)> {
    let d = s.doc()?;
    let space = s.space();
    let here = d.space(&space);
    let mut seen = std::collections::HashSet::new();
    let (mut out, mut ignored) = (Vec::new(), 0);
    for h in hs.iter().filter(|h| seen.insert(**h)) {
        let e = d.entity(*h).ok_or(cadcraft_doc::DocError::NoEntity(*h))?;
        let found = here.is_some_and(|st| st.contains(*h)).then(|| TextBox::of(d, s.anno_view(), e)).flatten();
        match found {
            Some(b) => out.push(b),
            None => ignored += 1,
        }
    }
    Ok((out, ignored))
}

fn ignored_note(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 object has no text to frame.".into()),
        n => Some(format!("{n} objects have no text to frame.")),
    }
}

/// Draw the frames around the texts among `hs`.
fn apply(s: &mut Session, hs: &[Handle], o: &FrameOptions) -> Result<(Vec<Handle>, usize)> {
    let (boxes, ignored) = boxes(s, hs)?;
    if boxes.is_empty() {
        return Err(EngineError::Other("No text to frame.".into()));
    }
    let frames = frames(&boxes, o);
    if !frames.iter().all(drawable) {
        return Err(EngineError::Other("The frames would be too large.".into()));
    }
    let made = frames.into_iter().map(|k| s.add_entity(k)).collect::<Result<Vec<_>>>()?;
    Ok((made, ignored))
}

fn drawable(k: &EntityKind) -> bool {
    match k {
        EntityKind::Circle(c) => c.radius.is_finite(),
        EntityKind::LwPolyline(p) => p.vertices.iter().all(|v| v.p.is_finite()),
        _ => false,
    }
}

/// An offset factor: no gap at all up to any finite one.
pub(super) fn offset_factor(v: f64) -> Option<f64> {
    (v.is_finite() && v >= 0.0).then_some(v)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let mut o = FrameOptions::default();
    if let Some(v) = p.get("offset").filter(|v| !v.is_null()) {
        o.offset = v.as_f64().and_then(offset_factor).ok_or_else(|| bad("tcircle", "`offset` must be a number, 0 or more"))?;
    }
    o.shape = match str_param(p, "shape") {
        None | Some("circle") => FrameShape::Circle,
        Some("slot") => FrameShape::Slot,
        Some("rectangle") => FrameShape::Rectangle,
        Some(v) => return Err(bad("tcircle", format!("`shape` must be \"circle\", \"slot\" or \"rectangle\", got \"{v}\""))),
    };
    o.constant = match str_param(p, "size") {
        None | Some("variable") => false,
        Some("constant") => true,
        Some(v) => return Err(bad("tcircle", format!("`size` must be \"variable\" or \"constant\", got \"{v}\""))),
    };
    o.same = match str_param(p, "same") {
        None | Some("both") => SameSize::Both,
        Some("width") => SameSize::Width,
        Some("height") => SameSize::Height,
        Some(v) => return Err(bad("tcircle", format!("`same` must be \"width\", \"height\" or \"both\", got \"{v}\""))),
    };
    let hs = targets(s, p)?;
    let (made, ignored) = apply(s, &hs, &o)?;
    let mut r = json!({ "handles": made.iter().map(|h| h.hex()).collect::<Vec<_>>(), "ignored": ignored });
    if let Some(note) = ignored_note(ignored) {
        r["message"] = json!(note);
    }
    Ok(r)
}

/// The most frames shown before they are drawn.
const MAX_PREVIEW: usize = 2000;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Select,
    Offset,
    Shape,
    Size,
    Same,
}

struct EncloseM {
    opts: FrameOptions,
    ask: Ask,
    sel: SelectPhase,
    picked: Vec<Handle>,
    /// The boxes of the picked texts, to show the frames.
    boxes: Vec<TextBox>,
}

impl EncloseM {
    fn new(s: &Session) -> Self {
        EncloseM { opts: s.last_used.text_frames, ask: Ask::Select, sel: SelectPhase::default(), picked: Vec::new(), boxes: Vec::new() }
    }

    /// Go on with the texts among `hs`, or ask again when there is none.
    fn take(&mut self, s: &mut Session, hs: Vec<Handle>) -> Result<()> {
        let (boxes, _) = boxes(s, &hs)?;
        if boxes.is_empty() {
            s.echo("No text to frame.");
            self.sel = SelectPhase::default();
            s.set_selection(Vec::new());
            return Ok(());
        }
        self.boxes = boxes;
        self.picked = hs;
        self.ask = Ask::Offset;
        Ok(())
    }

    fn finish(&self, s: &mut Session) -> Result<Step> {
        let (made, ignored) = apply(s, &self.picked, &self.opts)?;
        s.last_used.text_frames = self.opts;
        s.echo(if made.len() == 1 { "1 frame drawn.".to_string() } else { format!("{} frames drawn.", made.len()) });
        if let Some(note) = ignored_note(ignored) {
            s.echo(note);
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// Whether the frames can be drawn with the gap `offset`, whatever is answered after it.
    fn fits(&self, offset: f64) -> bool {
        // One size for all reaches the farthest. A slot goes farther still with only the width
        // shared: its ends are then as low as its own text.
        [
            (FrameShape::Circle, SameSize::Both),
            (FrameShape::Slot, SameSize::Both),
            (FrameShape::Slot, SameSize::Width),
            (FrameShape::Rectangle, SameSize::Both),
        ]
        .into_iter()
        .all(|(shape, same)| frames(&self.boxes, &FrameOptions { offset, shape, constant: true, same }).iter().all(drawable))
    }

    /// The answer `i` to the question asked now.
    fn answer(&mut self, s: &mut Session, i: &Input) -> Result<Step> {
        // The options go by their first letters, which differ at each prompt.
        let letter = match i {
            Input::Keyword(k) => k.chars().next().map(|c| c.to_ascii_uppercase()),
            _ => None,
        };
        let enter = *i == Input::Enter;
        self.ask = match (self.ask, letter) {
            (Ask::Offset, _) => {
                let offset = match i {
                    Input::Enter => Some(self.opts.offset),
                    Input::Text(t) => number(t).and_then(offset_factor),
                    _ => return Ok(Step::Continue),
                };
                let Some(offset) = offset else {
                    s.refuse("Requires a number, 0 or more.");
                    return Ok(Step::Continue);
                };
                if !self.fits(offset) {
                    s.refuse("The frames would be too large.");
                    return Ok(Step::Continue);
                }
                self.opts.offset = offset;
                Ask::Shape
            }
            (Ask::Shape, l) if enter || l.is_some() => {
                self.opts.shape = match l {
                    Some('C') => FrameShape::Circle,
                    Some('S') => FrameShape::Slot,
                    Some('R') => FrameShape::Rectangle,
                    _ => self.opts.shape,
                };
                // One frame has no others to be as large as.
                if self.boxes.len() < 2 {
                    return self.finish(s);
                }
                Ask::Size
            }
            (Ask::Size, l) if enter || l.is_some() => {
                self.opts.constant = l.map_or(self.opts.constant, |l| l == 'C');
                if !self.opts.constant || self.opts.shape == FrameShape::Circle {
                    return self.finish(s);
                }
                Ask::Same
            }
            (Ask::Same, l) if enter || l.is_some() => {
                self.opts.same = match l {
                    Some('W') => SameSize::Width,
                    Some('H') => SameSize::Height,
                    Some('B') => SameSize::Both,
                    _ => self.opts.same,
                };
                return self.finish(s);
            }
            _ => {
                s.refuse("Requires one of the options.");
                self.ask
            }
        };
        Ok(Step::Continue)
    }
}

impl Interactive for EncloseM {
    fn name(&self) -> &'static str {
        "TCIRCLE"
    }
    fn holds_object(&self) -> bool {
        !self.picked.is_empty()
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.take(s, self.sel.picked.clone())?;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        let o = &self.opts;
        match self.ask {
            Ask::Select => self.sel.prompt(),
            Ask::Offset => Prompt::new("Enter gap as a factor of the text height", Accept::NUMBER).default(o.offset.to_string()),
            Ask::Shape => Prompt::new("Enter frame shape", KW).kw(&["Circles", "Slots", "Rectangles"]).default(match o.shape {
                FrameShape::Circle => "Circles",
                FrameShape::Slot => "Slots",
                FrameShape::Rectangle => "Rectangles",
            }),
            Ask::Size => Prompt::new("Enter frame size", KW).kw(&["Constant", "Variable"]).default(if o.constant { "Constant" } else { "Variable" }),
            Ask::Same => Prompt::new("Enter value to keep constant", KW).kw(&["Width", "Height", "Both"]).default(match o.same {
                SameSize::Width => "Width",
                SameSize::Height => "Height",
                SameSize::Both => "Both",
            }),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        if self.ask != Ask::Select {
            return self.answer(s, &i);
        }
        match self.sel.feed(s, &i)? {
            SelOutcome::More => {}
            SelOutcome::Empty => return Ok(Step::Done),
            SelOutcome::Done(hs) => self.take(s, hs)?,
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _s: &Session, _c: Vec2) -> Vec<EntityKind> {
        if self.boxes.len() > MAX_PREVIEW {
            return Vec::new();
        }
        frames(&self.boxes, &self.opts).into_iter().filter(drawable).collect()
    }
}
