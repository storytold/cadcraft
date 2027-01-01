//! TXT2MTXT (Express Tools): single-line TEXT, and MTEXT when combining, turned into MTEXT.
//!
//! Combined, the texts become one MTEXT in place of the first of them (its handle, layer and
//! other properties kept), one line each, from the top down or in selection order, at the top
//! left of their extents and at the elevation of the first. Otherwise each TEXT becomes its own
//! MTEXT, attached at the point it is justified by.

use cadcraft_doc::{Drawing, EntityKind, HAlign, Handle, MText, Text, VAlign, frame_bounds, mtext_literal};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::curves::KW;
use super::machines::{SelOutcome, SelectPhase};
use super::{CommandSpec, bad, bool_or, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("txt2mtxt", "Convert Text to Mtext", run_txt2mtxt)
            .menu(&["Tools", "Additional Tools", "Convert Text to Mtext"])
            .params(
                "{handles? (default the selection; TEXT, and MTEXT when combining), combine? (default true: one MTEXT; false: one per TEXT), \
                 sort?: \"topdown\" (default) | \"selection\", wrap? (default false: one line per text)} → {handles}",
            )
            .interactive(|s| Ok(Box::new(Txt2MtxtM::new(s)))),
    ]
}

/// TXT2MTXT's settings: one MTEXT or one per TEXT, the order of the lines and word wrap.
#[derive(Clone, Debug, PartialEq)]
pub struct Txt2MtxtOptions {
    pub combine: bool,
    pub top_down: bool,
    pub wrap: bool,
}

impl Default for Txt2MtxtOptions {
    fn default() -> Self {
        Txt2MtxtOptions { combine: true, top_down: true, wrap: false }
    }
}

/// Converts the TEXT (and, combining, MTEXT) objects among `hs`; objects on locked layers are
/// left alone. Returns the MTEXT objects made and how many texts were on a locked layer.
fn convert(s: &mut Session, hs: &[Handle], o: &Txt2MtxtOptions) -> Result<(Vec<Handle>, usize)> {
    let d = s.doc()?;
    let mut locked = 0;
    let mut items: Vec<Item> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for h in hs {
        let Some(e) = d.entity(*h) else { continue };
        let wanted = match &e.kind {
            EntityKind::Text(_) => true,
            EntityKind::MText(_) => o.combine,
            _ => false,
        };
        if !wanted || !seen.insert(*h) {
            continue;
        }
        if d.layer(&e.common.layer).is_some_and(|l| l.locked) {
            locked += 1;
            continue;
        }
        items.push((*h, e.kind.clone(), frame_bounds(d, e)));
    }
    if !o.combine {
        let mut made = Vec::new();
        for (h, k, _) in items {
            if let EntityKind::Text(t) = k {
                let m = single(s.doc()?, &t);
                s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::MText(m))?;
                made.push(h);
            }
        }
        return Ok((made, locked));
    }
    // The texts share one MTEXT, so one stored without a height gets the height it is drawn at.
    for (_, k, _) in &mut items {
        match k {
            EntityKind::Text(t) => t.height = d.text_height(t),
            EntityKind::MText(m) => m.height = d.mtext_height(m),
            _ => {}
        }
    }
    if o.top_down {
        items = top_down(d, s.anno_view(), items);
    }
    // A lone MTEXT is already what TXT2MTXT would make of it.
    if let [(_, EntityKind::MText(_), _)] = &items[..] {
        return Ok((Vec::new(), locked));
    }
    let Some((first, k0, _)) = items.first() else { return Ok((Vec::new(), locked)) };
    let (height, style, rotation, z) = match k0 {
        EntityKind::Text(t) => (t.height, t.style.clone(), drawn_rotation(d, t), elevation(t)),
        EntityKind::MText(m) => (m.height, m.style.clone(), m.rotation, m.insert.z),
        _ => return Ok((Vec::new(), locked)),
    };
    let ext = items.iter().fold(Bounds2::EMPTY, |b, (.., x)| b.union(x));
    let corner = if ext.is_empty() { insertion(k0) } else { Vec2::new(ext.min.x, ext.max.y) };
    let sep = if o.wrap { " " } else { "\\P" };
    let mut contents_out = String::new();
    let mut reset = false;
    for (n, (_, k, _)) in items.iter().enumerate() {
        let h = match k {
            EntityKind::Text(t) => t.height,
            EntityKind::MText(m) => m.height,
            _ => height,
        };
        if differs(h, height) && h >= 1e6 && !(1e-3..=1e3).contains(&(h / height)) {
            return Err(bad("txt2mtxt", "The combined text cannot preserve this text height."));
        }
        if n != 0 {
            contents_out.push_str(sep);
            // Groups scope character formatting, but paragraph properties survive a break.
            if reset {
                contents_out.push_str(r"\pi0,l0,r0,b0,a0,q*,s*,tz;");
            }
        }
        contents_out.push_str(&contents(k, height, n + 1 < items.len()));
        reset = !o.wrap && matches!(k, EntityKind::MText(m) if has_paragraph_code(&m.contents));
    }
    let contents = contents_out;
    let width = if o.wrap { items.iter().map(|(_, k, _)| line_width(k)).fold(0.0, f64::max) } else { 0.0 };
    let m = MText {
        insert: corner.to3(z),
        height,
        width,
        attach: 1,
        rotation,
        style,
        contents,
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let first = *first;
    let rest: Vec<Handle> = items.iter().skip(1).map(|(h, ..)| *h).collect();
    let d = s.doc_mut()?;
    d.modify_entity(first, |e| e.kind = EntityKind::MText(m))?;
    for h in rest {
        d.remove_entity(h);
    }
    Ok((vec![first], locked))
}

/// A selected text: its handle, what it is and its extents.
type Item = (Handle, EntityKind, Bounds2);

/// The texts by where their first lines are drawn: highest first; texts beside each other read left
/// to right. Texts turned alike are ordered along and across their own direction.
fn top_down(d: &Drawing, view: Option<f64>, items: Vec<Item>) -> Vec<Item> {
    let mut texts: Vec<Placed> = items.into_iter().map(|item| placed(d, view, item)).collect();
    // The same text to compare with and the same order of level texts, however they were selected.
    if let Some(turn) = texts.iter().map(|t| t.rotation).min_by(f64::total_cmp)
        && texts.iter().all(|t| Vec2::from_angle(t.rotation).dist(Vec2::from_angle(turn)) < 1e-6)
    {
        texts.iter_mut().for_each(|t| t.start = t.start.rotate(-turn));
    } else {
        // Project both edges of the first line onto the drawing's vertical axis.
        for t in &mut texts {
            let (sin, cos) = t.rotation.sin_cos();
            let (along, up) = (t.width * sin, t.height * cos);
            t.start.y += along.min(0.0) + up.min(0.0);
            t.height = along.abs() + up.abs();
        }
    }
    texts.sort_by(|a, b| b.middle().total_cmp(&a.middle()).then(a.start.x.total_cmp(&b.start.x)).then(a.item.0.cmp(&b.item.0)));
    let mut lines: Vec<Vec<Placed>> = Vec::new();
    let mut row = Row::default();
    for t in texts {
        let (middle, bottom) = (t.middle(), t.start.y);
        if let Some(line) = lines.last_mut()
            && row.accepts(bottom, t.height, t.start.x)
        {
            line.push(t);
        } else {
            row.0.clear();
            lines.push(vec![t]);
        }
        row.add(middle, bottom);
    }
    lines.iter_mut().for_each(|line| line.sort_by(|a, b| a.start.x.total_cmp(&b.start.x)));
    lines.into_iter().flatten().map(|t| t.item).collect()
}

/// A text with where the baseline of its first line starts (`top_down` turns or lowers it), and the height and rotation it is
/// drawn with.
struct Placed {
    start: Vec2,
    height: f64,
    width: f64,
    rotation: f64,
    item: Item,
}

impl Placed {
    fn middle(&self) -> f64 {
        self.start.y + self.height / 2.0
    }
}

/// Midpoints in descending order, each with the highest bottom seen so far.
/// Two bands overlap by half the shorter one's height if either midpoint lies
/// inside the other band. Only earlier midpoints above the new top can fail.
#[derive(Default)]
struct Row(Vec<(f64, f64)>);

impl Row {
    fn accepts(&self, bottom: f64, height: f64, x: f64) -> bool {
        let tolerance = 16.0 * f64::EPSILON * x.abs().max(bottom.abs()).max(height);
        let count = self.0.partition_point(|(mid, _)| *mid > bottom + height + tolerance);
        count == 0 || self.0[count - 1].1 <= bottom + height / 2.0 + tolerance
    }

    fn add(&mut self, middle: f64, bottom: f64) {
        let highest = self.0.last().map_or(bottom, |(_, high)| high.max(bottom));
        self.0.push((middle, highest));
    }
}

fn placed(d: &Drawing, view: Option<f64>, item: Item) -> Placed {
    let source = d.entity(item.0);
    let upright = source.is_some_and(|e| e.common.matches_layout_orientation());
    let scaled = source.and_then(|e| match d.anno_draw_in(e, view) {
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => Some(d.anno_placed(e, factor, by)),
        _ => None,
    });
    let drawn = |rotation: f64| if upright { 0.0 } else { rotation };
    let (start, height, rotation, width) = match scaled.as_ref().map_or(&item.1, |e| &e.kind) {
        // A justified TEXT starts where its alignment point puts it, whatever start point is stored.
        EntityKind::Text(t) => {
            let (mut start, height, rotation, width) = super::text_justify::text_drawn(d, &Text { rotation: drawn(t.rotation), ..t.clone() });
            if t.upside_down {
                start += Vec2::new(0.0, -height).rotate(rotation);
            }
            (start, height, rotation, width)
        }
        EntityKind::MText(m) => {
            let m = MText { rotation: drawn(m.rotation), ..m.clone() };
            let (start, height, width) = super::text_justify::mtext_start(d, &m);
            (start, height, m.rotation, width)
        }
        _ => (Vec2::ZERO, 0.0, 0.0, 0.0),
    };
    Placed { start, height, rotation, width, item }
}

/// The insertion point of a TEXT or MTEXT.
fn insertion(k: &EntityKind) -> Vec2 {
    match k {
        EntityKind::Text(t) => t.insert.xy(),
        EntityKind::MText(m) => m.insert.xy(),
        _ => Vec2::ZERO,
    }
}

/// The elevation of the point a TEXT is placed by ([`Text::justify_point`]).
pub(super) fn elevation(t: &Text) -> f64 {
    match (t.halign, t.valign) {
        (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _) => t.insert.z,
        _ => t.align_pt.unwrap_or(t.insert).z,
    }
}

/// A text's lines as MTEXT contents of base height `base`: the TEXT's characters read literally
/// (its width factor and oblique angle as inline codes), an MTEXT's contents as they are; either
/// keeps its own height with a `\H` code when that differs from `base`.
fn contents(k: &EntityKind, base: f64, followed: bool) -> String {
    match k {
        EntityKind::Text(t) => text_contents(t, base),
        EntityKind::MText(m) if differs(m.height, base) => format!("{{{}{}}}", height_code(m.height, base), m.contents),
        EntityKind::MText(m) if followed && has_formatting(&m.contents) => format!("{{{}}}", m.contents),
        EntityKind::MText(m) => m.contents.clone(),
        _ => String::new(),
    }
}

fn has_paragraph_code(contents: &str) -> bool {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    Tokens::new(contents, StackMode::Structured).any(|token| matches!(token, Token::Argument('p', _)))
}

/// Keep format switches from carrying into the next object. Plain paragraph
/// breaks and escaped characters need no extra group.
fn has_formatting(contents: &str) -> bool {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    Tokens::new(contents, StackMode::Structured).any(|token| matches!(token, Token::Argument(..) | Token::Control('L' | 'l' | 'O' | 'o' | 'K' | 'k')))
}

/// Whether a line of height `h` needs its own height code in an MTEXT of height `base`.
fn differs(h: f64, base: f64) -> bool {
    h.is_finite() && h > 0.0 && (h - base).abs() > base.abs() * 1e-9
}

/// Absolute codes stop below one million. The caller checks the relative range.
fn height_code(height: f64, base: f64) -> String {
    if height < 1e6 { format!("\\H{height};") } else { format!("\\H{}x;", height / base) }
}

fn text_contents(t: &Text, base: f64) -> String {
    let mut codes = String::new();
    if differs(t.height, base) {
        codes.push_str(&height_code(t.height, base));
    }
    if t.width_factor.is_finite() && t.width_factor > 0.0 && (t.width_factor - 1.0).abs() > 1e-9 {
        codes.push_str(&format!("\\W{};", t.width_factor));
    }
    if t.oblique.is_finite() && t.oblique.abs() > 1e-9 {
        codes.push_str(&format!("\\Q{};", t.oblique.to_degrees()));
    }
    let lit = mtext_literal(&t.value);
    if codes.is_empty() { lit } else { format!("{{{codes}{lit}}}") }
}

/// How wide a text's longest line is in the drafting font: word wrap's MTEXT width.
fn line_width(k: &EntityKind) -> f64 {
    let w = match k {
        EntityKind::Text(t) => cadcraft_fonts::line_width(&t.value, t.height, t.width_factor),
        EntityKind::MText(m) if m.width > 0.0 => m.width,
        EntityKind::MText(m) => {
            cadcraft_fonts::plain_mtext(&m.contents).lines().map(|l| cadcraft_fonts::line_width(l, m.height, 1.0)).fold(0.0, f64::max)
        }
        _ => 0.0,
    };
    if w.is_finite() { w } else { 0.0 }
}

fn drawn_rotation(d: &Drawing, t: &Text) -> f64 {
    if matches!(t.halign, HAlign::Aligned | HAlign::Fit) { cadcraft_render::fitted_text_entity(d, t, &t.value).rotation } else { t.rotation }
}

/// One TEXT as an MTEXT of its own, attached where the TEXT is justified (a baseline as the
/// bottom).
fn single(d: &Drawing, t: &Text) -> MText {
    let col = match t.halign {
        HAlign::Left | HAlign::Aligned | HAlign::Fit => 0,
        HAlign::Center | HAlign::Middle => 1,
        HAlign::Right => 2,
    };
    let row = match (t.halign, t.valign) {
        (HAlign::Middle, _) | (_, VAlign::Middle) => 1,
        (_, VAlign::Top) => 0,
        _ => 2,
    };
    MText {
        insert: t.justify_point().to3(elevation(t)),
        height: t.height,
        width: 0.0,
        attach: row * 3 + col + 1,
        rotation: drawn_rotation(d, t),
        style: t.style.clone(),
        contents: text_contents(t, t.height),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

fn locked_note(n: usize) -> Option<String> {
    (n > 0).then(|| format!("{n} object(s) on a locked layer."))
}

fn run_txt2mtxt(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let top_down = match str_param(p, "sort") {
        None | Some("topdown") => true,
        Some("selection") => false,
        Some(v) => return Err(bad("txt2mtxt", format!("`sort` must be \"topdown\" or \"selection\", got \"{v}\""))),
    };
    let o = Txt2MtxtOptions { combine: bool_or(p, "combine", true), top_down, wrap: bool_or(p, "wrap", false) };
    let (made, locked) = convert(s, &hs, &o)?;
    if made.is_empty() {
        let why = locked_note(locked).unwrap_or_else(|| "No text objects selected.".into());
        return Err(EngineError::Other(why));
    }
    s.set_selection(Vec::new());
    let mut r = json!({ "handles": made.iter().map(|h| h.hex()).collect::<Vec<_>>() });
    if let Some(m) = locked_note(locked) {
        r["message"] = json!(m);
    }
    Ok(r)
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Select,
    Combine,
    Sort,
    Wrap,
}

struct Txt2MtxtM {
    opts: Txt2MtxtOptions,
    ask: Ask,
    sel: SelectPhase,
}

impl Txt2MtxtM {
    fn new(s: &Session) -> Self {
        Txt2MtxtM { opts: s.last_used.txt2mtxt.clone(), ask: Ask::Select, sel: SelectPhase::default() }
    }
    fn finish(&self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        let (made, locked) = convert(s, hs, &self.opts)?;
        if let Some(m) = locked_note(locked) {
            s.echo(m);
        }
        if made.is_empty() {
            s.echo("No text objects selected.");
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

impl Interactive for Txt2MtxtM {
    fn name(&self) -> &'static str {
        "TXT2MTXT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let o = &self.opts;
        s.echo(format!("Current settings: Combine= {}, Sort top-down= {}, Word-wrap= {}", yes_no(o.combine), yes_no(o.top_down), yes_no(o.wrap)));
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            let hs = self.sel.picked.clone();
            return self.finish(s, &hs);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            Ask::Select if self.sel.removing => self.sel.prompt(),
            Ask::Select => Prompt::new("Select objects", Accept::SELECT).kw(&["SEttings"]),
            Ask::Combine => Prompt::new("Combine text into a single MTEXT?", KW).kw(&["Yes", "No"]).default(yes_no(self.opts.combine)),
            Ask::Sort => Prompt::new("Sort text top-down?", KW).kw(&["Yes", "No"]).default(yes_no(self.opts.top_down)),
            Ask::Wrap => Prompt::new("Word-wrap text?", KW).kw(&["Yes", "No"]).default(yes_no(self.opts.wrap)),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let k = match &i {
            Input::Keyword(k) => Some(k.as_str()),
            _ => None,
        };
        match self.ask {
            Ask::Select => {
                if k == Some("SEttings") {
                    self.ask = Ask::Combine;
                    return Ok(Step::Continue);
                }
                return match self.sel.feed(s, &i)? {
                    SelOutcome::More => Ok(Step::Continue),
                    SelOutcome::Empty => Ok(Step::Done),
                    SelOutcome::Done(hs) => self.finish(s, &hs),
                };
            }
            Ask::Combine => {
                match k {
                    Some("Yes") => self.opts.combine = true,
                    Some("No") => self.opts.combine = false,
                    _ if i == Input::Enter => {}
                    _ => return Ok(Step::Continue),
                }
                // Sorting and word wrap only apply to text combined into one MTEXT.
                self.ask = if self.opts.combine { Ask::Sort } else { Ask::Select };
            }
            Ask::Sort => {
                match k {
                    Some("Yes") => self.opts.top_down = true,
                    Some("No") => self.opts.top_down = false,
                    _ if i == Input::Enter => {}
                    _ => return Ok(Step::Continue),
                }
                self.ask = Ask::Wrap;
            }
            Ask::Wrap => {
                match k {
                    Some("Yes") => self.opts.wrap = true,
                    Some("No") => self.opts.wrap = false,
                    _ if i == Input::Enter => {}
                    _ => return Ok(Step::Continue),
                }
                self.ask = Ask::Select;
            }
        }
        s.last_used.txt2mtxt = self.opts.clone();
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests;
