//! PASTESPEC: the clipboard pasted as what the user chooses, where PASTECLIP decides by itself.
//! What it does follows the public BricsCAD help for its command and dialog box.
//!
//! This crate holds the copied drawing objects ([`Session::clipboard`]). Text and pictures copied
//! in another program are read from the system by the interface, or given to the JSON form.

use cadcraft_doc::{EntityKind, MText, mtext_literal};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::draw::{fixed_height, make_text};
use super::edit::{PasteM, PasteMode};
use super::helpers::{raised, v3};
use super::{CommandSpec, bad, bool_or, clipboard, has_doc, point_param, str_param, table};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const ID: &str = "pastespec";

/// The most text, in bytes, that is pasted as text.
pub const MAX_TEXT_BYTES: usize = 256 << 10;
/// The most lines of it.
pub const MAX_TEXT_LINES: usize = 5_000;
/// The preview at the cursor shows this much of the text: it is laid out again on every move.
const PREVIEW_LINES: usize = 40;
const PREVIEW_CHARS: usize = 200;
/// From one single-line text to the next, in text heights, as TEXT places them.
const LINE_STEP: f64 = 5.0 / 3.0;

/// What the clipboard can be pasted as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteAs {
    /// A table of the cells of tab-separated text.
    Table,
    /// One multiline text.
    MText,
    /// A single-line text for each line.
    Text,
    /// An embedded picture.
    Image,
    /// The copied drawing objects.
    Objects,
    /// One reference to a block of them.
    Block,
    /// The objects at the coordinates they were copied from.
    Original,
}

impl PasteAs {
    pub const ALL: [PasteAs; 7] =
        [PasteAs::Table, PasteAs::MText, PasteAs::Text, PasteAs::Image, PasteAs::Objects, PasteAs::Block, PasteAs::Original];

    /// Its name in the JSON form.
    pub fn id(self) -> &'static str {
        match self {
            PasteAs::Table => "table",
            PasteAs::MText => "mtext",
            PasteAs::Text => "text",
            PasteAs::Image => "image",
            PasteAs::Objects => "objects",
            PasteAs::Block => "block",
            PasteAs::Original => "original",
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new(ID, "Paste Special...", run)
            .menu(&["Edit", "Paste Special..."])
            .key("Cmd+Alt+V")
            .params(
                "{as: table|mtext|text|image|objects|block|original, at?: [x,y]} with, for table, mtext and text, {text, height?}, for mtext {width?: 0 = no \
                 wrapping}, for image {data: a PNG picture as base64, width?} (objects, block and original paste what COPYCLIP copied; in text only the codes of \
                 TEXT mean something; `text` makes one text per line) → {as, handle | handles}; {list: true, text?, data?} → {formats: [what it can be pasted as, the usual one first]}",
            )
            .enabled(has_doc)
            .report_only_if(|p| bool_or(p, "list", false))
            .interactive(|_| Ok(Box::new(PasteM::new(PasteMode::Ask)))),
    ]
}

/// The lines of clipboard text, without the characters a drawing's text has no place for. `Err`
/// says why it can't be pasted as text.
pub fn text_lines(text: &str) -> std::result::Result<Vec<String>, String> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("the text is longer than {} KB", MAX_TEXT_BYTES >> 10));
    }
    let mut lines = vec![String::new()];
    let mut after_cr = false;
    for c in text.strip_prefix('\u{feff}').unwrap_or(text).chars() {
        let crlf = std::mem::replace(&mut after_cr, c == '\r') && c == '\n';
        match c {
            _ if crlf => {}
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => lines.push(String::new()),
            c if c.is_control() && c != '\t' => {}
            c => {
                if let Some(l) = lines.last_mut() {
                    l.push(c);
                }
            }
        }
    }
    for l in &mut lines {
        l.truncate(l.trim_end().len());
    }
    let (Some(first), Some(last)) = (lines.iter().position(|l| !l.is_empty()), lines.iter().rposition(|l| !l.is_empty())) else {
        return Err("there is no text".into());
    };
    lines.truncate(last + 1);
    lines.drain(..first);
    if lines.len() > MAX_TEXT_LINES {
        return Err(format!("the text has more than {MAX_TEXT_LINES} lines"));
    }
    Ok(lines)
}

/// Whether an ordinary paste of `text` gives the picture beside it: cells or lines copied in
/// another program come with one. It is not looked for beside one word.
pub fn picture_before_text(text: &str) -> bool {
    text.contains(['\t', '\n']) && !table::is_tsv_table(text)
}

/// What the clipboard can be pasted as in the active drawing, the usual one first: `text` and
/// `picture` (whether there is one) from the system, then the objects copied in a drawing.
pub fn paste_formats(s: &Session, text: Option<&str>, picture: bool) -> Vec<PasteAs> {
    let mut out = Vec::new();
    let has_clip = clipboard::has_clip(s).is_ok();
    let picture_first = picture && !has_clip && text.is_some_and(picture_before_text);
    if picture_first {
        out.push(PasteAs::Image);
    }
    if let Some(t) = text {
        if table::is_tsv_table(t) {
            out.push(PasteAs::Table);
        }
        if text_lines(t).is_ok() {
            out.extend([PasteAs::MText, PasteAs::Text]);
        }
    }
    if picture && !picture_first {
        out.push(PasteAs::Image);
    }
    if has_clip {
        out.extend([PasteAs::Objects, PasteAs::Block]);
    }
    if clipboard::can_paste_orig(s).is_ok() {
        out.push(PasteAs::Original);
    }
    out
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    if bool_or(p, "list", false) {
        // A picture counts when PASTEIMAGE would take it.
        let picture = str_param(p, "data").is_some() && super::image::picture(p).is_ok();
        let formats = paste_formats(s, str_param(p, "text"), picture);
        return Ok(json!({ "formats": formats.iter().map(|f| f.id()).collect::<Vec<_>>() }));
    }
    let names = || PasteAs::ALL.map(PasteAs::id).join(", ");
    let name = str_param(p, "as").ok_or_else(|| bad(ID, format!("`as` is required: {}", names())))?;
    let kind =
        PasteAs::ALL.into_iter().find(|f| f.id().eq_ignore_ascii_case(name)).ok_or_else(|| bad(ID, format!("`as` must be one of {}", names())))?;
    // Checked here for every kind: PASTECLIP and PASTEBLOCK take a point they can't read for none.
    let at = match p.get("at") {
        None | Some(Value::Null) => Vec2::ZERO,
        Some(_) => point_param(p, "at").filter(|q| q.is_finite()).ok_or_else(|| bad(ID, "`at` must be a point [x, y]"))?,
    };
    let mut done = match kind {
        PasteAs::Table => {
            let text = str_param(p, "text").ok_or_else(|| bad(ID, "`text` is required"))?;
            other(s, "pastetable", &json!({ "tsv": text, "at": p.get("at"), "text_height": p.get("height") }))?
        }
        PasteAs::MText | PasteAs::Text => run_text(s, p, at, kind == PasteAs::Text)?,
        PasteAs::Image => other(s, "pasteimage", p)?,
        PasteAs::Objects => other(s, "pasteclip", p)?,
        PasteAs::Block => other(s, "pasteblock", p)?,
        PasteAs::Original => other(s, "pasteorig", p)?,
    };
    done["as"] = json!(kind.id());
    Ok(done)
}

/// The JSON form of the paste command `id`, as part of this one (one undo step).
fn other(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    let c = super::find_command(id).ok_or_else(|| crate::EngineError::UnknownCommand(id.into()))?;
    (c.enabled)(s).map_err(|why| bad(ID, why))?;
    (c.run)(s, p)
}

fn run_text(s: &mut Session, p: &Value, at: Vec2, single: bool) -> Result<Value> {
    let text = str_param(p, "text").ok_or_else(|| bad(ID, "`text` is required"))?;
    let mut t = PastedText::new(s, text, single)?;
    let number = |key: &str, least: f64| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|h| h.is_finite() && *h >= least && *h <= 1e9)
            .map(Some)
            .ok_or_else(|| bad(ID, format!("`{key}` must be a number of drawing units"))),
    };
    if let Some(h) = number("height", 1e-9)? {
        t.height = h;
    }
    if let Some(w) = number("width", 0.0)? {
        t.width = w;
    }
    let made = t.place(s, at)?;
    let hex: Vec<String> = made.iter().map(|h| h.hex()).collect();
    Ok(if single { json!({ "handles": hex }) } else { json!({ "handle": hex.first() }) })
}

/// Clipboard text on its way into the drawing.
struct PastedText {
    lines: Vec<String>,
    /// A single-line text for each line, else one multiline text.
    single: bool,
    style: String,
    height: f64,
    /// Where multiline text wraps; 0 leaves each line as long as it is.
    width: f64,
    /// The direction the lines run in, in radians.
    rotation: f64,
}

impl PastedText {
    fn new(s: &Session, text: &str, single: bool) -> Result<Self> {
        let mut lines = text_lines(text).map_err(|why| bad(ID, why))?;
        if single {
            // Single-line text has no tab stops.
            lines.iter_mut().filter(|l| l.contains('\t')).for_each(|l| *l = l.replace('\t', "    "));
        }
        let d = s.doc()?;
        let style = d.header.str("TEXTSTYLE", "Standard");
        let set = d.header.f64("TEXTSIZE", 0.2);
        let height = fixed_height(d, &style).unwrap_or(if set.is_finite() && set > 0.0 { set } else { 0.2 });
        Ok(Self { lines, single, style, height, width: 0.0, rotation: 0.0 })
    }

    /// The objects for `lines` at `at`: the first baseline of single-line text, the top left
    /// corner of multiline text.
    fn objects(&self, s: &Session, lines: &[String], at: Vec2) -> Vec<EntityKind> {
        if !self.single {
            return vec![EntityKind::MText(MText {
                insert: v3(at),
                height: self.height,
                width: self.width,
                attach: 1,
                style: self.style.clone(),
                contents: mtext_literal(&lines.join("\n")),
                rotation: self.rotation,
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            })];
        }
        let left = super::draw::justify("L").unwrap_or_default();
        let down = Vec2::from_angle(self.rotation - std::f64::consts::FRAC_PI_2) * (self.height * LINE_STEP);
        let line = |(i, l): (usize, &String)| make_text(s, &self.style, at + down * i as f64, l, self.height, self.rotation, left);
        // An empty line keeps its place, without an object that shows nothing.
        lines.iter().enumerate().filter(|(_, l)| !l.is_empty()).map(line).collect()
    }

    fn place(&self, s: &mut Session, at: Vec2) -> Result<Vec<cadcraft_doc::Handle>> {
        let z = s.point_z();
        let mut objects = self.objects(s, &self.lines, at);
        for k in &mut objects {
            if let EntityKind::MText(t) = k {
                t.insert.z = z;
            }
        }
        let made: Vec<_> = objects.into_iter().map(|k| s.add_entity(raised(k, z))).collect::<Result<_>>()?;
        s.set_selection(made.clone());
        Ok(made)
    }
}

/// What [`PasteTextM`] asks besides the insertion point.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Height,
    Width,
}

/// The prompts for clipboard text: the insertion point, with the text at the cursor.
struct PasteTextM {
    text: PastedText,
    ask: Option<Ask>,
    /// A height was given: new text has it from now on, as with TEXT and MTEXT.
    keep_height: bool,
}

impl Interactive for PasteTextM {
    fn name(&self) -> &'static str {
        "PASTESPEC"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.ask {
            Some(Ask::Height) => Prompt::new("Specify height", Accept::NUMBER).default(format!("{:.4}", self.text.height)),
            Some(Ask::Width) => Prompt::new("Specify width (0 for no wrapping)", Accept::NUMBER).default(format!("{:.4}", self.text.width)),
            None if !self.text.single => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Height", "Width"]),
            // As TEXT, which asks for no height in a style that fixes it.
            None if s.doc().is_ok_and(|d| fixed_height(d, &self.text.style).is_some()) => Prompt::new("Specify insertion point", Accept::POINT),
            None => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Height"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(ask) = self.ask else {
            match i {
                Input::Keyword(k) if k == "Height" => self.ask = Some(Ask::Height),
                Input::Keyword(k) if k == "Width" => self.ask = Some(Ask::Width),
                Input::Point(p) => {
                    self.text.place(s, p)?;
                    if self.keep_height {
                        s.doc_mut()?.header.set_f64("TEXTSIZE", self.text.height);
                    }
                    return Ok(Step::Done);
                }
                Input::Cancel | Input::Enter => return Ok(Step::Cancel),
                _ => {}
            }
            return Ok(Step::Continue);
        };
        if let Input::Text(t) = &i {
            let n = super::machines::number(t).filter(|n| n.is_finite() && *n <= 1e9);
            let refused = |m: &str| crate::EngineError::Other(m.into());
            match ask {
                Ask::Height => {
                    self.text.height = n.filter(|h| *h > 0.0).ok_or_else(|| refused("Requires a positive height."))?;
                    self.keep_height = true;
                }
                Ask::Width => self.text.width = n.filter(|w| *w >= 0.0).ok_or_else(|| refused("Requires a positive width, or 0."))?,
            }
        }
        self.ask = None;
        Ok(Step::Continue)
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let start: Vec<String> = self.text.lines.iter().take(PREVIEW_LINES).map(|l| l.chars().take(PREVIEW_CHARS).collect()).collect();
        self.text.objects(s, &start, c)
    }
}

impl Session {
    /// Start PASTESPEC for a choice made in its window: it asks for the insertion point. `text` and
    /// `png` (PNG file contents) are what the system clipboard holds, for the choices that use them.
    pub fn start_paste_special(&mut self, kind: PasteAs, text: &str, png: &[u8]) -> Result<()> {
        let machine: Box<dyn Interactive> = match kind {
            PasteAs::Table => Box::new(self.table_to_paste(text, None)?),
            PasteAs::MText | PasteAs::Text => {
                let mut text = PastedText::new(self, text, kind == PasteAs::Text)?;
                // It reads along the X axis of the current UCS, as text typed at the TEXT prompts does.
                let along = self.input_ucs().rotation();
                text.rotation = if along.is_finite() { along } else { 0.0 };
                Box::new(PasteTextM { text, ask: None, keep_height: false })
            }
            PasteAs::Image => Box::new(self.picture_to_paste(png)?),
            PasteAs::Objects => Box::new(PasteM::new(PasteMode::Clip)),
            PasteAs::Block => Box::new(PasteM::new(PasteMode::Block)),
            PasteAs::Original => {
                clipboard::can_paste_orig(self).map_err(|why| bad(ID, why))?;
                Box::new(PasteM::new(PasteMode::Orig))
            }
        };
        self.launch_interactive(ID, has_doc, machine)
    }
}
