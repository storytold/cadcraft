//! LEADER at the command line, as AutoCAD 2024 runs it (accoreconsole, synthetic drawings): the
//! points, Format and Undo, then annotation text, no annotation, or a block.
//!
//! The leader takes a hook line, a horizontal last segment DIMASZ long, when its last segment is
//! straight and more than 15° off horizontal and text follows it; the text sits DIMGAP past the
//! leader's end, above it (DIMTAD on) or centred on it (DIMTAD 0), on the side the leader runs to.
//! All sizes are scaled by DIMSCALE. The text and the leader are separate objects here: the
//! drawing model has no link from a leader to its annotation.

use super::common::style;
use super::{Accept, EntityKind, Handle, Input, Interactive, MText, Prompt, Result, Session, Step, Vec2, v3};
use crate::QLeaderAttach;
use crate::cmd::curves::KW;

/// Where LEADER is in its prompts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ask {
    #[default]
    Points,
    Format,
    FirstLine,
    NextLine,
    Option,
    /// Copy: the text or multiline text to copy.
    Copy,
    /// Block: the block's name, insertion point, scales and rotation ([`BlockAsk`]).
    Block,
}

#[derive(Default)]
pub(super) struct LeaderM {
    ask: Ask,
    pts: Vec<Vec2>,
    spline: bool,
    no_arrow: bool,
    lines: Vec<String>,
    block: BlockAsk,
}

/// What follows the leader.
pub(super) enum Annotation {
    Text(Vec<String>),
    /// QLEADER's text: its lines, its width, and where it meets the leader.
    Quick {
        lines: Vec<String>,
        width: f64,
        place: QuickPlace,
    },
    /// A copy of a text or multiline text: its contents, height, width and style.
    Copy(MText),
    /// A feature control frame's contents (QLEADER's Tolerance).
    Tolerance(String),
    None,
    Block {
        name: String,
        at: Vec2,
        scale: Vec2,
        rotation: f64,
    },
}

/// Where QLEADER's text meets the leader: the Attachment tab for text on the left and on the
/// right, Always Left Justify and Underline Bottom Line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct QuickPlace {
    pub left: QLeaderAttach,
    pub right: QLeaderAttach,
    pub left_justify: bool,
    pub underline: bool,
}

impl Default for QuickPlace {
    /// What QLEADER did before its settings could change (#2740): the middle of the first line
    /// level with the end on the right, of the last line on the left.
    fn default() -> Self {
        QuickPlace { left: QLeaderAttach::MiddleOfBottomLine, right: QLeaderAttach::MiddleOfTopLine, left_justify: false, underline: false }
    }
}

impl QuickPlace {
    pub fn of(q: &crate::QLeaderSettings) -> Self {
        QuickPlace { left: q.attach_left, right: q.attach_right, left_justify: q.left_justify, underline: q.underline }
    }
}

impl Interactive for LeaderM {
    fn holds_point(&self) -> bool {
        !self.pts.is_empty()
    }
    fn name(&self) -> &'static str {
        "LEADER"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        let last = self.pts.last().copied();
        match self.ask {
            Ask::Points => match self.pts.len() {
                0 => Prompt::new("Specify leader start point", Accept::POINT),
                1 => Prompt::new("Specify next point", Accept::POINT).base_opt(last),
                _ => Prompt::new("Specify next point", Accept::POINT).kw(&["Annotation", "Format", "Undo"]).default("Annotation").base_opt(last),
            },
            Ask::Format => Prompt::new("Enter leader format option", KW).kw(&["Spline", "STraight", "Arrow", "None"]).default("Exit"),
            // "or <options>": the default is the options, not a keyword list.
            Ask::FirstLine => Prompt::new("Enter first line of annotation text or", Accept::TEXT).default("options"),
            Ask::NextLine => Prompt::new("Enter next line of annotation text", Accept::TEXT),
            Ask::Copy => copy_prompt(),
            Ask::Option => Prompt::new("Enter an annotation option", KW).kw(&["Tolerance", "Copy", "Block", "None", "Mtext"]).default("Mtext"),
            Ask::Block => self.block.prompt(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.ask {
            Ask::Points => match i {
                Input::Point(p) => self.pts.push(p),
                // Enter after one point: no leader.
                Input::Enter if self.pts.len() < 2 => return Ok(Step::Done),
                Input::Enter => self.ask = Ask::FirstLine,
                Input::Keyword(k) => match k.as_str() {
                    "Annotation" => self.ask = Ask::FirstLine,
                    "Format" => self.ask = Ask::Format,
                    _ => {
                        self.pts.pop();
                    }
                },
                _ => {}
            },
            Ask::Format => {
                // Enter, or Exit typed, changes nothing; either way back to the points.
                if let Input::Keyword(k) = &i {
                    match k.as_str() {
                        "Spline" => self.spline = true,
                        "STraight" => self.spline = false,
                        "Arrow" => self.no_arrow = false,
                        _ => self.no_arrow = true,
                    }
                }
                self.ask = Ask::Points;
            }
            Ask::FirstLine | Ask::NextLine => match i {
                Input::Text(t) if !t.is_empty() => {
                    self.lines.push(t);
                    self.ask = Ask::NextLine;
                }
                _ if self.ask == Ask::NextLine => {
                    let lines = std::mem::take(&mut self.lines);
                    return self.finish(s, Annotation::Text(lines));
                }
                _ => self.ask = Ask::Option,
            },
            Ask::Option => match &i {
                Input::Keyword(k) if k == "None" => return self.finish(s, Annotation::None),
                Input::Keyword(k) if k == "Block" => {
                    self.block = BlockAsk::default();
                    self.ask = Ask::Block;
                }
                Input::Keyword(k) if k == "Copy" => self.ask = Ask::Copy,
                Input::Text(_) => s.echo("Invalid option keyword."),
                // Mtext (the default) and Tolerance open an editor or a dialog in AutoCAD; at the
                // command line, as in accoreconsole, they come back to the first line.
                _ => self.ask = Ask::FirstLine,
            },
            Ask::Copy => {
                if let Some(m) = copy_pick(s, &i)? {
                    return self.finish(s, Annotation::Copy(m));
                }
            }
            Ask::Block => {
                if let Some(a) = self.block.input(s, i)? {
                    return self.finish(s, a);
                }
            }
        }
        Ok(Step::Continue)
    }
}

/// The prompt for the text or multiline text an annotation copies.
pub(super) fn copy_prompt() -> Prompt {
    Prompt::new("Select an object to copy", Accept::SELECT)
}

/// The text or multiline text picked to copy, as multiline text; `None` to ask again (said when
/// the object picked isn't text).
pub(super) fn copy_pick(s: &mut Session, i: &Input) -> Result<Option<MText>> {
    let picked = match i {
        Input::Pick(hs) => hs.first().copied(),
        Input::Point(p) => {
            let ap = s.settings.pickbox.max(1.0) * s.pixel_size();
            crate::select::pick_in(&*s.pick_doc()?, &s.state()?.edit_space(), s.viewport_frozen(), *p, ap)
        }
        _ => None,
    };
    let text = picked.and_then(|h| s.doc().ok()?.entity(h).cloned()).and_then(|e| match &e.kind {
        EntityKind::Text(t) => Some(MText {
            insert: t.insert,
            height: t.height,
            width: 0.0,
            attach: 4,
            rotation: 0.0,
            style: t.style.clone(),
            contents: t.value.clone(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
        EntityKind::MText(m) => Some(m.clone()),
        _ => None,
    });
    if text.is_none() && picked.is_some() {
        s.refuse("The object is not text.");
    }
    Ok(text)
}

/// Where the block prompts are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum BlockStep {
    #[default]
    Name,
    Point,
    X,
    Y,
    Rotation,
}

/// The block an annotation inserts, asked as LEADER's Block option asks for it: its name (`?`
/// lists the drawing's blocks), insertion point, X and Y scales and rotation.
#[derive(Clone, Debug, Default)]
pub(super) struct BlockAsk {
    step: BlockStep,
    name: String,
    at: Vec2,
    scale: Vec2,
}

impl BlockAsk {
    pub fn prompt(&self) -> Prompt {
        match self.step {
            BlockStep::Name => Prompt::new("Enter block name", Accept::TEXT).quoted_name().kw(&["?"]),
            BlockStep::Point => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Basepoint", "Scale", "X", "Y", "Z", "Rotate"]),
            BlockStep::X => Prompt::new("Enter X scale factor, specify opposite corner", Accept::NUMBER).kw(&["Corner", "XYZ"]).default("1"),
            BlockStep::Y => Prompt::new("Enter Y scale factor", Accept::NUMBER).default("use X scale factor"),
            BlockStep::Rotation => Prompt::new("Specify rotation angle", Accept::NUMBER).default("0"),
        }
    }

    /// Take `i`: the block annotation once its rotation is given, `None` while more is asked.
    pub fn input(&mut self, s: &mut Session, i: Input) -> Result<Option<Annotation>> {
        match self.step {
            BlockStep::Name => {
                let name = match i {
                    Input::Text(t) => t.trim().to_string(),
                    Input::Keyword(k) => k,
                    _ => return Ok(None),
                };
                if name == "?" {
                    let names: Vec<String> = s.doc()?.blocks.values().filter(|b| !b.anonymous).map(|b| b.name.clone()).collect();
                    s.echo(format!("Defined blocks: {}", if names.is_empty() { "(none)".into() } else { names.join(", ") }));
                } else if s.doc()?.block(&name).is_none() {
                    s.echo(format!("Block \"{name}\" not found."));
                } else {
                    self.name = name;
                    self.step = BlockStep::Point;
                }
            }
            BlockStep::Point => match i {
                Input::Point(p) => {
                    self.at = p;
                    self.step = BlockStep::X;
                }
                Input::Keyword(_) => s.echo("This option is not available here yet."),
                _ => {}
            },
            BlockStep::X => match scale(&i) {
                Some(x) => {
                    self.scale = Vec2::new(x, x);
                    self.step = BlockStep::Y;
                }
                None => s.echo("Requires a nonzero number."),
            },
            BlockStep::Y => {
                match scale(&i) {
                    Some(y) if !matches!(i, Input::Enter) => self.scale.y = y,
                    Some(_) => {}
                    None => {
                        s.echo("Requires a nonzero number.");
                        return Ok(None);
                    }
                }
                self.step = BlockStep::Rotation;
            }
            BlockStep::Rotation => {
                let rotation = match &i {
                    Input::Enter => 0.0,
                    Input::Text(t) => match s.angle_settings().direction(t) {
                        Some(a) => a,
                        None => {
                            s.echo("Requires a valid angle.");
                            return Ok(None);
                        }
                    },
                    _ => return Ok(None),
                };
                return Ok(Some(Annotation::Block { name: self.name.clone(), at: self.at, scale: self.scale, rotation }));
            }
        }
        Ok(None)
    }
}

/// A scale factor typed, or 1 for Enter; `None` for zero or anything that isn't a number.
fn scale(i: &Input) -> Option<f64> {
    match i {
        Input::Enter => Some(1.0),
        Input::Text(t) => t.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v != 0.0),
        _ => None,
    }
}

impl LeaderM {
    fn finish(&mut self, s: &mut Session, ann: Annotation) -> Result<Step> {
        // The points stay until the leader is drawn: a failed insert can be answered again.
        add_leader(s, &self.pts, self.spline, !self.no_arrow, ann)?;
        self.pts.clear();
        Ok(Step::Done)
    }
}

/// The dimension settings LEADER draws with, from the current dimension style and DIMSCALE.
struct Sizes {
    arrow: f64,
    gap: f64,
    text: f64,
    above: bool,
    text_style: String,
    /// An annotative style: the annotation scale takes DIMSCALE's place, as for an annotative
    /// dimension, so the sizes are unscaled and the text is annotative.
    annotative: bool,
}

fn sizes(s: &Session) -> Sizes {
    // The current style with the drawing's DIM* overrides (what SETVAR DIMTXT… sets).
    let st = s.doc().ok().and_then(|d| d.dim_style(&style(s)).map(|st| st.with_overrides(&d.dim_overrides()))).unwrap_or_default();
    let dimscale = s.doc().map_or(1.0, |d| d.header.f64("DIMSCALE", 1.0));
    let k = if st.annotative { 1.0 } else { st.effective_scale(dimscale) };
    let text_style = if st.text_style.is_empty() { "Standard".to_string() } else { st.text_style.clone() };
    Sizes {
        arrow: st.arrow_size * k,
        gap: st.text_gap.abs() * k,
        text: st.text_height * k,
        above: st.text_above != 0,
        text_style,
        annotative: st.annotative,
    }
}

/// LEADER's JSON form: a straight leader with an arrow through `pts`, and `text` (lines split at
/// `\n`) placed as the command line places it. The handles of the leader and its text.
pub(super) fn json_leader(s: &mut Session, pts: &[Vec2], text: Option<&str>) -> Result<Vec<Handle>> {
    let ann = match text {
        Some(t) if !t.is_empty() => Annotation::Text(t.split('\n').map(str::to_string).collect()),
        _ => Annotation::None,
    };
    add_leader(s, pts, false, true, ann)
}

/// Draw the leader through `pts` and its annotation, as AutoCAD 2024 places them; their handles.
pub(super) fn add_leader(s: &mut Session, pts: &[Vec2], spline: bool, arrow: bool, ann: Annotation) -> Result<Vec<Handle>> {
    add_leader_with(s, pts, spline, if arrow { None } else { Some(NO_ARROW) }, ann)
}

/// The DIMLDRBLK value that draws no arrowhead.
pub(super) const NO_ARROW: &str = "_NONE";

/// [`add_leader`] with the leader's arrowhead: `None` for its dimension style's, [`NO_ARROW`]
/// for none, or a DIMLDRBLK value the leader keeps as its own override.
pub(super) fn add_leader_with(s: &mut Session, pts: &[Vec2], spline: bool, head: Option<&str>, ann: Annotation) -> Result<Vec<Handle>> {
    let (Some(&end), Some(&before)) = (pts.last(), pts.len().checked_sub(2).and_then(|i| pts.get(i))) else { return Ok(Vec::new()) };
    let z = sizes(s);
    // The side the leader runs to: right unless its last segment runs left.
    let dir = if end.x < before.x { -1.0 } else { 1.0 };
    let mut vertices = pts.to_vec();
    if let Annotation::Text(_) | Annotation::Quick { .. } | Annotation::Copy(_) | Annotation::Tolerance(_) = ann {
        let d = end - before;
        // A copied text is centred on its line, and with DIMTAD on that line is above the leader:
        // the leader ends half the text height lower.
        if let (Annotation::Copy(_), true, Some(last)) = (&ann, z.above, vertices.last_mut()) {
            last.y -= z.text / 2.0;
        }
        let end = vertices.last().copied().unwrap_or(end);
        // More than 15° off horizontal: a hook line DIMASZ long into the end.
        if !spline && d.y.abs() > d.x.abs() * 15f64.to_radians().tan() {
            let at = vertices.len() - 1;
            vertices.insert(at, Vec2::new(end.x - dir * z.arrow, end.y));
        }
    }
    // The drawing's DIM* overrides, as a new dimension takes them: the arrowhead is then drawn
    // with the DIMASZ the hook line above was sized from, and they are saved with the leader.
    let mut overrides = s.doc().map(|d| d.dim_overrides()).unwrap_or_default();
    if let Some(h) = head.filter(|h| !h.eq_ignore_ascii_case(NO_ARROW)) {
        // A block named in settings that outlive the drawing (another drawing, or purged since):
        // the dimension style's arrowhead, rather than a reference to a block that isn't there.
        let drawn = crate::properties::ARROWHEADS.iter().any(|(n, _)| n.eq_ignore_ascii_case(h));
        if drawn || s.doc().is_ok_and(|d| d.block(h).is_some()) {
            overrides.insert("leaderArrowBlock".into(), h.into());
        } else {
            s.echo(format!("Block \"{h}\" not found; the leader takes the dimension style's arrowhead."));
        }
    }
    let leader = s.add_entity(EntityKind::Leader(cadcraft_doc::Leader {
        vertices: vertices.iter().map(|p| v3(*p)).collect(),
        arrow: !head.is_some_and(|h| h.eq_ignore_ascii_case(NO_ARROW)),
        spline,
        style: style(s),
        overrides,
    }))?;
    let annotation = match ann {
        Annotation::Text(lines) => {
            let (attach, lift) = match (z.above, dir > 0.0) {
                (true, true) => (7, z.gap),
                (true, false) => (9, z.gap),
                (false, true) => (4, 0.0),
                (false, false) => (6, 0.0),
            };
            Some(s.add_entity(EntityKind::MText(MText {
                insert: v3(end + Vec2::new(dir * z.gap, lift)),
                height: z.text,
                width: 0.0,
                attach,
                rotation: 0.0,
                style: z.text_style,
                contents: lines.join("\\P"),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            }))?)
        }
        Annotation::Quick { lines, width, place } => {
            let m = quick_text(s, &z, end, dir, lines, width, place);
            Some(s.add_entity(EntityKind::MText(m))?)
        }
        Annotation::Copy(m) => {
            let lift = if z.above { z.gap } else { 0.0 };
            let attach = if dir > 0.0 { 4 } else { 6 };
            Some(s.add_entity(EntityKind::MText(MText { insert: v3(end + Vec2::new(dir * z.gap, lift)), attach, rotation: 0.0, ..m }))?)
        }
        Annotation::Tolerance(text) => {
            // The frame's near side, at its middle, on the leader's end.
            let mut t = cadcraft_doc::Tolerance { insert: v3(Vec2::ZERO), dir: Vec2::new(1.0, 0.0).to3(0.0), style: style(s), text };
            let b = cadcraft_render::tolerance_in(s.doc()?, &t).bounds;
            let near = if dir > 0.0 { b.min.x } else { b.max.x };
            if near.is_finite() && b.min.y.is_finite() && b.max.y.is_finite() {
                t.insert = v3(Vec2::new(end.x - near, end.y - (b.min.y + b.max.y) / 2.0));
            } else {
                t.insert = v3(end);
            }
            Some(s.add_entity(EntityKind::Tolerance(t))?)
        }
        Annotation::Block { name, at, scale, rotation } => {
            match crate::cmd::blocks::insert_with(s, &name, at.to3(0.0), scale, rotation, None, &serde_json::Map::new()) {
                Ok(h) => Some(h),
                Err(e) => {
                    s.doc_mut()?.remove_entity(leader);
                    return Err(e);
                }
            }
        }
        Annotation::None => None,
    };
    if let (true, Some(t)) = (z.annotative, annotation)
        && matches!(s.doc()?.entity(t).map(|e| &e.kind), Some(EntityKind::MText(_)))
    {
        let d = s.doc_mut()?;
        let cur = d.current_anno_scale();
        d.modify_entity(t, |e| cadcraft_doc::set_annotative(e, true, &cur))?;
    }
    Ok(std::iter::once(leader).chain(annotation).collect())
}

/// QLEADER's multiline text at the leader's `end`, DIMGAP past it on the side `dir` the leader
/// runs to, meeting it where the Attachment tab says for that side.
fn quick_text(s: &Session, z: &Sizes, end: Vec2, dir: f64, lines: Vec<String>, width: f64, place: QuickPlace) -> MText {
    let h = z.text;
    // The attachment's row (top, middle, bottom) and how far above the end that row's point is.
    let (row, lift) = match if dir > 0.0 { place.right } else { place.left } {
        QLeaderAttach::TopOfTopLine => (0, 0.0),
        QLeaderAttach::MiddleOfTopLine => (0, h / 2.0),
        QLeaderAttach::MiddleOfText => (1, 0.0),
        QLeaderAttach::MiddleOfBottomLine => (2, -h / 2.0),
        QLeaderAttach::BottomOfBottomLine => (2, 0.0),
    };
    let mut lines = lines;
    if let (true, Some(last)) = (place.underline, lines.last_mut()) {
        *last = format!("\\L{last}\\l");
    }
    let mut m = MText {
        insert: v3(end + Vec2::new(dir * z.gap, lift)),
        height: h,
        width,
        // Left-justified on the right, right-justified on the left.
        attach: row * 3 + if dir > 0.0 { 1 } else { 3 },
        rotation: 0.0,
        style: z.text_style.clone(),
        contents: lines.join("\\P"),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    // Always Left Justify on the left: the same text, left-justified, its left side where the
    // right-justified text's is (the width given, or the text's own).
    if dir < 0.0 && place.left_justify {
        let left = if width > 0.0 {
            Some(m.insert.x - width)
        } else {
            s.doc().ok().map(|d| cadcraft_render::layout_mtext_entity(d, &m).bounds.min.x).filter(|x| x.is_finite() && *x <= m.insert.x)
        };
        m.attach = row * 3 + 1;
        m.insert.x = left.unwrap_or(m.insert.x);
    }
    m
}
