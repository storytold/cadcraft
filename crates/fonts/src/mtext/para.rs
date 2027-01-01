//! MTEXT paragraph formatting and columns: the `\p…;` paragraph codes (first-line, left and
//! right indents, tab stops, alignment, line spacing, space before and after), tab characters
//! (bulleted and numbered lists are a label, a tab and a hanging indent), column breaks (`\N`)
//! and text flowing through static or dynamic columns.
//!
//! Contents without any of these lay out exactly as in [`super::layout_mtext_with`]'s plain path.

use cadcraft_geom::{Bounds2, Vec2};

use super::{
    Atom, Fmt, MAX_ATOMS, MTextLayout, MTextParams, MTextPiece, Seg, break_wide, decodes_empty, num, parse, push_seg_plain, run_width, seg_shape,
    seg_trail, seg_width, space_width_in, split_thai,
};

/// Columns an MTEXT's text flows through, each as wide as the MTEXT's width.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MTextColumnSpec {
    /// Dynamic columns: as many as the text needs. Static: exactly `count`.
    pub dynamic: bool,
    /// Number of static columns.
    pub count: usize,
    /// Space between two columns.
    pub gutter: f64,
    /// Height of every column (0 = unbounded: one column).
    pub height: f64,
    /// Heights of the columns one by one (dynamic columns with manual heights); the last one
    /// repeats. Empty: `height` for all.
    pub heights: Vec<f64>,
    /// Columns run right to left.
    pub reversed: bool,
}

/// Where a tab stop puts the text after the tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabKind {
    /// Text starts at the stop.
    #[default]
    Left,
    /// Text is centred on the stop.
    Center,
    /// Text ends at the stop.
    Right,
    /// The decimal point is at the stop (laid out like [`TabKind::Right`]).
    Decimal,
}

/// A paragraph's horizontal alignment (`\pq…`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParaAlign {
    /// The attachment point's column: left, centre or right.
    #[default]
    Default,
    Left,
    Center,
    Right,
    /// Lines spread to the full width, the last line of the paragraph left.
    Justify,
    /// Every line spread to the full width.
    Distributed,
}

/// A paragraph's line spacing override (`\pxs…;`), overriding the entity's line spacing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParaLineSpacing {
    /// `sm`: multiple spacing (grows for taller inline characters).
    Multiple(f64),
    /// `se`: exact spacing (uses the entity text height regardless of inline height changes).
    Exact(f64),
    /// `sd`: at-least spacing (grows for taller inline characters).
    AtLeast(f64),
}

/// Paragraph properties set by `\p…;`. Indents and tab stops are in drawing units (as in
/// `AutoCAD` files: `\pi4.86;` indents the first line by 4.86 units), space before and after in
/// text heights. They stay in effect for the following paragraphs until another `\p` changes them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParaProps {
    /// `i`: first-line indent, relative to the left indent (negative: a hanging indent).
    pub first: f64,
    /// `l`: left indent of every line.
    pub left: f64,
    /// `r`: right indent.
    pub right: f64,
    /// `q`: alignment.
    pub align: ParaAlign,
    /// `s`: paragraph line spacing (`None` uses the entity's line spacing).
    pub line_spacing: Option<ParaLineSpacing>,
    /// `t`: tab stops from the left edge, ascending.
    pub tabs: Vec<(f64, TabKind)>,
    /// `b`: space before the paragraph.
    pub before: f64,
    /// `a`: space after the paragraph.
    pub after: f64,
}

/// Upper bound on tab stops per paragraph (hostile contents).
const MAX_TABS: usize = 64;
/// Upper bound on distinct paragraph property sets per MTEXT.
const MAX_STATES: usize = 10_000;
/// Upper bound on columns.
const MAX_COLUMNS: usize = 1_000;
/// Default tab interval, in text heights, past the last tab stop.
pub const DEFAULT_TAB: f64 = 4.0;
/// Largest indent, tab position or spacing accepted.
const MAX_UNITS: f64 = 10_000.0;

fn units(s: &str) -> Option<f64> {
    if s.trim() == "*" {
        return Some(0.0);
    }
    num(s).filter(|v| v.abs() <= MAX_UNITS)
}

impl ParaProps {
    /// Without a paragraph override, the attachment column sets the line alignment.
    fn alignment(&self, attachment_column: u8) -> ParaAlign {
        match self.align {
            ParaAlign::Default => match attachment_column {
                1 => ParaAlign::Center,
                2 => ParaAlign::Right,
                _ => ParaAlign::Left,
            },
            alignment => alignment,
        }
    }

    /// Apply one `\p` argument (`xi-3,l3,t3`, `qc`, `t2,c4,r6`, `tz` …) on top of these
    /// properties. Unknown items are ignored.
    pub fn apply(&mut self, arg: &str) {
        let a = arg.trim();
        let a = a.strip_prefix('x').unwrap_or(a);
        let mut in_tabs = false;
        for item in a.split(',').map(str::trim) {
            let mut cs = item.chars();
            let Some(key) = cs.next() else { continue };
            let rest = cs.as_str();
            if in_tabs {
                let tab = match key {
                    'c' => units(rest).map(|v| (v, TabKind::Center)),
                    'r' => units(rest).map(|v| (v, TabKind::Right)),
                    'd' => units(rest).map(|v| (v, TabKind::Decimal)),
                    _ if key.is_ascii_digit() || key == '.' || key == '-' => units(item).map(|v| (v, TabKind::Left)),
                    _ => None,
                };
                if let Some(t) = tab {
                    self.push_tab(t);
                    continue;
                }
                if matches!(key, 'c' | 'r' | 'd') || key.is_ascii_digit() {
                    continue;
                }
                in_tabs = false;
            }
            match key {
                'i' => self.first = units(rest).unwrap_or(self.first),
                'l' => self.left = units(rest).unwrap_or(self.left).max(0.0),
                'r' => self.right = units(rest).unwrap_or(self.right).max(0.0),
                'b' => self.before = units(rest).unwrap_or(self.before).max(0.0),
                'a' => self.after = units(rest).unwrap_or(self.after).max(0.0),
                'q' => {
                    self.align = match rest.chars().next() {
                        Some('l') => ParaAlign::Left,
                        Some('c') => ParaAlign::Center,
                        Some('r') => ParaAlign::Right,
                        Some('j') => ParaAlign::Justify,
                        Some('d') => ParaAlign::Distributed,
                        Some('*') | None => ParaAlign::Default,
                        Some(_) => self.align,
                    }
                }
                's' => {
                    let rest = rest.trim();
                    if rest.is_empty() || rest == "*" {
                        self.line_spacing = None;
                    } else if let Some((mode, val)) = rest.split_at_checked(1) {
                        let val = val.trim();
                        let val = val.strip_suffix(['x', 'X']).unwrap_or(val).trim();
                        let factor = || num(val).filter(|v| *v > 0.0 && *v <= MAX_UNITS).map(super::sane_line_spacing);
                        match mode {
                            "m" | "e" | "d" if val == "*" => self.line_spacing = None,
                            "m" => self.line_spacing = factor().map(ParaLineSpacing::Multiple).or(self.line_spacing),
                            "e" => self.line_spacing = factor().map(ParaLineSpacing::Exact).or(self.line_spacing),
                            "d" => self.line_spacing = factor().map(ParaLineSpacing::AtLeast).or(self.line_spacing),
                            "b" => self.before = units(val).unwrap_or(self.before).max(0.0),
                            "a" => self.after = units(val).unwrap_or(self.after).max(0.0),
                            _ => {}
                        }
                    }
                }
                't' => {
                    self.tabs.clear();
                    in_tabs = true;
                    let rest = rest.trim();
                    if !rest.is_empty() && rest != "z" && rest != "*" {
                        let t = match rest.split_at(rest.chars().next().map_or(0, char::len_utf8)) {
                            ("c", v) => units(v).map(|v| (v, TabKind::Center)),
                            ("r", v) => units(v).map(|v| (v, TabKind::Right)),
                            ("d", v) => units(v).map(|v| (v, TabKind::Decimal)),
                            _ => units(rest).map(|v| (v, TabKind::Left)),
                        };
                        if let Some(t) = t {
                            self.push_tab(t);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn push_tab(&mut self, t: (f64, TabKind)) {
        if self.tabs.len() < MAX_TABS && t.0 >= 0.0 {
            let at = self.tabs.partition_point(|(p, _)| *p < t.0);
            self.tabs.insert(at, t);
        }
    }

    /// The `\p…;` code for these properties: the indents, then the right indent, spacing and
    /// alignment where they aren't the default, then the tab stops.
    pub fn code(&self) -> String {
        self.code_after(&Self::default())
    }

    /// The `\p…;` code for these properties following `prev`: emits explicit resets (`s*`, `b0`,
    /// `a0`) when a paragraph drops an earlier override back to the default.
    pub fn code_after(&self, prev: &Self) -> String {
        let n = |v: f64| {
            let s = format!("{v:.4}");
            let s = s.trim_end_matches('0').trim_end_matches('.');
            if s == "-0" { "0".to_string() } else { s.to_string() }
        };
        let mut items = vec![format!("i{}", n(self.first)), format!("l{}", n(self.left))];
        if self.right > 0.0 {
            items.push(format!("r{}", n(self.right)));
        }
        for (key, v, prev_v) in [('b', self.before, prev.before), ('a', self.after, prev.after)] {
            if v > 0.0 || prev_v > 0.0 {
                items.push(format!("{key}{}", n(v.max(0.0))));
            }
        }
        let q = match self.align {
            ParaAlign::Default => None,
            ParaAlign::Left => Some("ql"),
            ParaAlign::Center => Some("qc"),
            ParaAlign::Right => Some("qr"),
            ParaAlign::Justify => Some("qj"),
            ParaAlign::Distributed => Some("qd"),
        };
        items.extend(q.map(String::from));
        let s = match self.line_spacing {
            Some(ParaLineSpacing::Multiple(v)) => Some(format!("sm{}", n(v))),
            Some(ParaLineSpacing::Exact(v)) => Some(format!("se{}", n(v))),
            Some(ParaLineSpacing::AtLeast(v)) => Some(format!("sd{}", n(v))),
            None if prev.line_spacing.is_some() => Some("s*".to_string()),
            None => None,
        };
        items.extend(s);
        for (i, (p, k)) in self.tabs.iter().enumerate() {
            let kind = match k {
                TabKind::Left => "",
                TabKind::Center => "c",
                TabKind::Right => "r",
                TabKind::Decimal => "d",
            };
            items.push(format!("{}{kind}{}", if i == 0 { "t" } else { "" }, n(*p)));
        }
        format!("\\px{};", items.join(","))
    }
}

/// The side characters of the `\p…;` codes in `contents`, read as [`ParaProps::apply`] reads
/// them: where each is, the key of its item (`q`, `i`, `l` or `r`, not a right tab) and the rest
/// of the item. For `q` the place is that of the alignment letter, otherwise that of the key.
fn side_codes(contents: &str) -> Vec<(usize, char, &str)> {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    let mut out = Vec::new();
    for token in Tokens::new(contents, StackMode::Structured) {
        let Token::Argument('p', arg) = token else { continue };
        let trimmed = arg.trim();
        let items = trimmed.strip_prefix('x').unwrap_or(trimmed);
        let mut in_tabs = false;
        for item in items.split(',').map(str::trim) {
            let mut cs = item.chars();
            let Some(key) = cs.next() else { continue };
            let rest = cs.as_str();
            if in_tabs {
                if matches!(key, 'c' | 'r' | 'd') || key.is_ascii_digit() || (matches!(key, '.' | '-') && units(item).is_some()) {
                    continue;
                }
                in_tabs = false;
            }
            // `item` borrows from `contents`, so this is its place there.
            let at = (item.as_ptr() as usize).saturating_sub(contents.as_ptr() as usize);
            match key {
                'q' => out.push((at + 1, key, rest)),
                'i' | 'l' | 'r' => out.push((at, key, rest)),
                't' => in_tabs = true,
                _ => {}
            }
        }
    }
    out
}

/// `contents` with justified and distributed paragraphs aligned left instead. Where that lays out
/// the same, those paragraphs are drawn left-aligned.
pub fn unjustified(contents: &str) -> String {
    let mut out = contents.to_string();
    for (at, key, rest) in side_codes(contents) {
        if key == 'q' && rest.starts_with(['j', 'd']) {
            out.replace_range(at..=at, "l");
        }
    }
    out
}

/// `contents` for text whose lines are reversed: its paragraphs' left and right alignment swap,
/// and so do their left and right indents unless a first-line indent is set, which has no
/// right-hand counterpart. With `justified_left` (justified and distributed paragraphs are drawn
/// left-aligned, see [`unjustified`]) those become right-aligned too.
pub fn swap_paragraph_sides(contents: &str, justified_left: bool) -> String {
    let codes = side_codes(contents);
    let first_line = codes.iter().any(|&(_, key, rest)| key == 'i' && units(rest).is_some_and(|v| v != 0.0));
    let mut out = contents.to_string();
    // Every replacement is one ASCII character for another, so the places stay.
    for (at, key, rest) in codes {
        let to = match key {
            'q' if rest.starts_with('l') => "r",
            'q' if rest.starts_with('r') => "l",
            'q' if justified_left && rest.starts_with(['j', 'd']) => "r",
            'l' if !first_line => "r",
            'r' if !first_line => "l",
            _ => continue,
        };
        out.replace_range(at..=at, to);
    }
    out
}

/// The labels of a list's paragraphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStyle {
    /// `•`
    Bullet,
    /// `1.` `2.` …
    Number,
    /// `a.` `b.` … `z.` `aa.` …
    LowerLetter,
    /// `A.` `B.` …
    UpperLetter,
}

impl ListStyle {
    /// The label of item `i` (from 0).
    pub fn label(self, i: usize) -> String {
        let letters = |upper: bool| {
            // Bijective base 26: a … z, aa, ab …
            let mut n = i.saturating_add(1);
            let mut s = Vec::new();
            while n > 0 && s.len() < 16 {
                n -= 1;
                let c = b'a' + u8::try_from(n % 26).unwrap_or(0);
                s.push(char::from(if upper { c.to_ascii_uppercase() } else { c }));
                n /= 26;
            }
            s.iter().rev().collect::<String>() + "."
        };
        match self {
            ListStyle::Bullet => "•".into(),
            ListStyle::Number => format!("{}.", i.saturating_add(1)),
            ListStyle::LowerLetter => letters(false),
            ListStyle::UpperLetter => letters(true),
        }
    }
}

/// Paragraphs as a list: a hanging indent of `indent` drawing units with a tab stop there, and
/// each paragraph its label and a tab (`\pxi-3,l3,t3;1.<tab>First\P2.<tab>Second`).
pub fn list_contents(paragraphs: &[&str], style: ListStyle, indent: f64) -> String {
    let indent = if indent.is_finite() && indent > 0.0 { indent.min(MAX_UNITS) } else { 3.0 };
    let props = ParaProps { first: -indent, left: indent, tabs: vec![(indent, TabKind::Left)], ..ParaProps::default() };
    let items: Vec<String> = paragraphs.iter().enumerate().map(|(i, p)| format!("{}\t{p}", style.label(i))).collect();
    format!("{}{}", props.code(), items.join("\\P"))
}

/// The paragraph properties of each paragraph of MTEXT contents and which paragraph breaks are
/// column breaks (`\N`), found with the same code grammar as [`super::parse`] so paragraph `k`
/// here is the text after the `k`-th [`Atom::Para`].
#[derive(Debug, Default)]
pub struct Paragraphs {
    states: Vec<ParaProps>,
    /// Index into `states` per paragraph.
    para: Vec<usize>,
    /// Per paragraph break: a column break.
    column_break: Vec<bool>,
}

impl Paragraphs {
    pub fn scan(contents: &str) -> Paragraphs {
        let contents = super::unescape_codes(contents);
        use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
        let mut out = Paragraphs { states: vec![ParaProps::default()], ..Default::default() };
        let mut cur = 0usize;
        let brk = |out: &mut Paragraphs, cur: usize, column: bool| {
            out.para.push(cur);
            out.column_break.push(column);
        };
        for token in Tokens::new(&contents, StackMode::Structured) {
            match token {
                // An unknown code is text, as typed (as the layout reads it), so a line feed after a
                // lone backslash still breaks the paragraph.
                Token::Control('P') | Token::Char('\n') | Token::Unknown('\n') => brk(&mut out, cur, false),
                Token::Control('N') => brk(&mut out, cur, true),
                Token::Argument('p', a) => {
                    if out.states.len() < MAX_STATES
                        && let Some(st) = out.states.get(cur)
                    {
                        let mut st = st.clone();
                        st.apply(a);
                        out.states.push(st);
                        cur = out.states.len() - 1;
                    }
                }
                _ => {}
            }
        }
        // A `\p` anywhere in a paragraph applies to all of it: the break pushed the state at
        // the paragraph's end, so the last paragraph gets the final state.
        brk(&mut out, cur, false);
        out
    }

    /// Properties of paragraph `k`.
    pub fn props(&self, k: usize) -> &ParaProps {
        let st = self.para.get(k).or(self.para.last()).copied().unwrap_or(0);
        self.states.get(st).or(self.states.first()).unwrap_or(&DEFAULT_PROPS)
    }

    /// The break after paragraph `k` starts a new column.
    pub fn column_break(&self, k: usize) -> bool {
        self.column_break.get(k).copied().unwrap_or(false)
    }

    /// Any paragraph formatting at all.
    pub fn formatted(&self) -> bool {
        self.states.len() > 1 || self.column_break.iter().any(|b| *b)
    }
}

static DEFAULT_PROPS: ParaProps =
    ParaProps { first: 0.0, left: 0.0, right: 0.0, align: ParaAlign::Default, line_spacing: None, tabs: Vec::new(), before: 0.0, after: 0.0 };

/// Contents or columns that need the paragraph layout.
pub(super) fn needed(contents: &str, p: &MTextParams) -> bool {
    p.columns.is_some() || contents.contains('\t') || contents.contains("\\p")
}

/// One piece of a laid-out line: a segment, its format, x offset and the number of word gaps
/// before it on the line (for justified paragraphs).
struct Item {
    seg: Seg,
    fmt: usize,
    x: f64,
    gap: usize,
}

#[derive(Default)]
struct PLine {
    items: Vec<Item>,
    /// Right end of the content.
    width: f64,
    /// Tracking owed after the last segment (`seg_trail`), added once something follows it.
    trail: f64,
    max_h: f64,
    text: String,
    gaps: usize,
    para: usize,
    /// The last line of its paragraph.
    para_end: bool,
}

/// A word split at its tab characters.
enum Part {
    Text(Vec<(Seg, usize)>),
    Tab,
}

fn split_tabs(segs: &[(Seg, usize)]) -> Vec<Part> {
    let mut out = Vec::new();
    let mut cur: Vec<(Seg, usize)> = Vec::new();
    for (sg, f) in segs {
        match sg {
            Seg::Text(t) if t.contains('\t') => {
                for (i, piece) in t.split('\t').enumerate() {
                    if i > 0 {
                        if !cur.is_empty() {
                            out.push(Part::Text(std::mem::take(&mut cur)));
                        }
                        out.push(Part::Tab);
                    }
                    if !piece.is_empty() {
                        cur.push((Seg::Text(piece.to_string()), *f));
                    }
                }
            }
            _ => cur.push((sg.clone(), *f)),
        }
    }
    if !cur.is_empty() {
        out.push(Part::Text(cur));
    }
    out
}

struct LineBuilder<'a> {
    paragraphs: &'a Paragraphs,
    formats: &'a [Fmt],
    base: &'a Fmt,
    width: f64,
    height: f64,
    lines: Vec<PLine>,
    line: PLine,
    paragraph: usize,
    pending_space: Option<usize>,
    /// The spaces typed since the last word, for the line's text (as in `plain_lines`).
    spaces: usize,
    last_format: usize,
    /// [`MTextParams::break_long_words`], with the extra pieces it may still make ([`break_wide`]).
    break_long: bool,
    splits: usize,
}

impl<'a> LineBuilder<'a> {
    fn new(paragraphs: &'a Paragraphs, formats: &'a [Fmt], base: &'a Fmt, width: f64, height: f64, break_long: bool) -> Self {
        let first = paragraphs.props(0);
        Self {
            paragraphs,
            formats,
            base,
            width,
            height,
            lines: Vec::new(),
            line: PLine { width: (first.left + first.first).max(0.0), ..Default::default() },
            paragraph: 0,
            pending_space: None,
            spaces: 0,
            last_format: 0,
            break_long,
            splits: MAX_ATOMS,
        }
    }

    fn format(&self, index: usize) -> &Fmt {
        self.formats.get(index).unwrap_or(self.base)
    }

    fn build(mut self, atoms: &[Atom]) -> Vec<PLine> {
        for atom in atoms {
            self.push_atom(atom);
        }
        self.finish(true, 0.0);
        self.lines
    }

    fn push_atom(&mut self, atom: &Atom) {
        match atom {
            Atom::Space(format) => {
                if !self.line.items.is_empty() || self.pending_space.is_some() {
                    self.pending_space = Some(*format);
                }
                self.spaces += 1;
                self.last_format = *format;
            }
            Atom::Para(format) => {
                self.pending_space = None;
                self.spaces = 0;
                let next_start = self.first_start(self.paragraph + 1);
                self.last_format = *format;
                self.finish(true, next_start);
                self.paragraph += 1;
            }
            Atom::Word(segments) => self.push_word(segments),
        }
    }

    fn first_start(&self, paragraph: usize) -> f64 {
        let props = self.paragraphs.props(paragraph);
        (props.left + props.first).max(0.0)
    }

    fn finish(&mut self, paragraph_end: bool, next_start: f64) {
        if self.line.items.is_empty() {
            self.line.max_h = self.format(self.last_format).height;
        }
        self.line.para = self.paragraph;
        self.line.para_end = paragraph_end;
        let next = PLine { width: next_start, ..Default::default() };
        self.lines.push(std::mem::replace(&mut self.line, next));
    }

    fn push_word(&mut self, segments: &[(Seg, usize)]) {
        let parts = split_tabs(segments);
        for (index, part) in parts.iter().enumerate() {
            match part {
                Part::Tab => self.push_tab(&parts, index),
                Part::Text(text) => self.push_text(index, text),
            }
        }
    }

    fn push_tab(&mut self, parts: &[Part], index: usize) {
        self.pending_space = None;
        let spaces = std::mem::take(&mut self.spaces);
        let (available, left) = {
            let props = self.paragraphs.props(self.paragraph);
            (self.available_width(props), props.left.max(0.0))
        };
        // The tab follows the last character, tracked like any step after it.
        let from = self.line.width + self.line.trail;
        let (stop, kind) = next_tab(from, self.paragraphs.props(self.paragraph), self.height);
        let next_width: f64 = match parts.get(index + 1) {
            Some(Part::Text(segments)) => self.word_width(segments),
            _ => 0.0,
        };
        let x = match kind {
            TabKind::Left => stop,
            TabKind::Center => (stop - next_width / 2.0).max(from),
            TabKind::Right | TabKind::Decimal => (stop - next_width).max(from),
        };
        if x > available + 1e-9 && !self.line.items.is_empty() {
            self.finish(false, left);
        } else {
            self.line.width = x;
            self.line.trail = 0.0;
            // A tab before the first word is where the line starts, not a part of its text.
            if !self.line.items.is_empty() {
                self.line.text.extend(std::iter::repeat_n(' ', spaces + 1));
            }
        }
    }

    /// Place a word (`index` > 0: the part of a word after a tab, with no space before it). A
    /// word too wide for a line of its own breaks between its Thai words (see `split_thai`), then,
    /// with `break_long`, between its characters to fit a line from the left indent too.
    fn push_text(&mut self, index: usize, segments: &[(Seg, usize)]) {
        // An empty line can't wrap, so the word gets the room from where the line starts (a
        // first-line indent or a tab stop); otherwise it can wrap to a line at the left indent.
        let room = {
            let props = self.paragraphs.props(self.paragraph);
            let start = if self.line.items.is_empty() { self.line.width } else { props.left.max(0.0) };
            self.available_width(props) - start
        };
        if self.width > 0.0 && self.word_width(segments) > room + 1e-9 {
            let mut pieces = split_thai(segments.to_vec());
            let mut cuts = Vec::new();
            let props = self.paragraphs.props(self.paragraph);
            let left = props.left.max(0.0);
            let rest = self.available_width(props) - left;
            // A word that still fits after its space on this line (wider than a continuation line
            // under a hanging indent) is placed whole, as `place` would.
            let before = self.line.items.last().map(|item| &item.seg);
            let space = if index == 0 { self.pending_space.map_or(0.0, |format| space_width_in(self.format(format), before, segments)) } else { 0.0 };
            let fits_here = !self.line.items.is_empty()
                && self.line.width + self.line.trail + space + self.word_width(segments) <= self.available_width(props) + 1e-9;
            // No room on a line at the left indent (indents past the column): the word stays whole,
            // as without the switch.
            if self.break_long && rest > 0.0 && rest.is_finite() && !fits_here {
                (pieces, cuts) = break_wide(pieces, room, rest, self.formats, self.base, &mut self.splits);
            }
            for (k, piece) in pieces.iter().enumerate() {
                // A piece cut from the one before starts a line, the first piece when nothing fit
                // the line it would start (see `break_wide`).
                if cuts.binary_search(&k).is_ok() && (k == 0 || !self.line.items.is_empty()) {
                    self.finish(false, left);
                    self.spaces = 0;
                }
                self.place(if k == 0 { index } else { index.max(1) }, piece);
            }
        } else {
            self.place(index, segments);
        }
    }

    /// Width of a word's segments, each in its format.
    fn word_width(&self, segments: &[(Seg, usize)]) -> f64 {
        run_width(segments, |format| self.format(format))
    }

    /// Something follows the last segment on the line: its tracking now counts.
    fn settle(&mut self) {
        self.line.width += self.line.trail;
        self.line.trail = 0.0;
    }

    /// Put a word, or a piece of one, on the current line after any pending space, or start a
    /// new line when it doesn't fit (`index` as in [`Self::push_text`]).
    fn place(&mut self, index: usize, segments: &[(Seg, usize)]) {
        let word_width = self.word_width(segments);
        let before = self.line.items.last().map(|item| &item.seg);
        let space_width =
            if index == 0 { self.pending_space.map(|format| space_width_in(self.format(format), before, segments)).unwrap_or(0.0) } else { 0.0 };
        let (available, left) = {
            let props = self.paragraphs.props(self.paragraph);
            (self.available_width(props), props.left.max(0.0))
        };
        if self.width > 0.0 && !self.line.items.is_empty() && self.line.width + self.line.trail + space_width + word_width > available + 1e-9 {
            self.finish(false, left);
            self.spaces = 0;
        } else if index == 0 && (!self.line.items.is_empty() || self.pending_space.is_some()) {
            self.settle();
            self.line.width += space_width;
            if self.pending_space.is_some() {
                self.line.gaps += 1;
            }
        }
        self.line.text.extend(std::iter::repeat_n(' ', std::mem::take(&mut self.spaces)));
        self.pending_space = None;
        for (segment, format) in segments {
            // A segment that draws nothing leaves the tracking before it pending.
            let empty = decodes_empty(segment);
            if !empty {
                self.settle();
            }
            let segment_width = seg_width(segment, self.format(*format));
            if !empty {
                self.line.trail = seg_trail(segment, self.format(*format));
            }
            self.line.max_h = self.line.max_h.max(self.format(*format).height);
            push_seg_plain(&mut self.line.text, segment);
            self.line.items.push(Item { seg: segment.clone(), fmt: *format, x: self.line.width, gap: self.line.gaps });
            self.line.width += segment_width;
            self.last_format = *format;
        }
    }

    fn available_width(&self, props: &ParaProps) -> f64 {
        if self.width > 0.0 { (self.width - props.right).max(0.0) } else { f64::INFINITY }
    }
}

/// The next tab stop right of `x`: the paragraph's stops, the left indent of a hanging indent,
/// then every [`DEFAULT_TAB`] text heights.
fn next_tab(x: f64, pp: &ParaProps, h: f64) -> (f64, TabKind) {
    let eps = 1e-9;
    let mut best: Option<(f64, TabKind)> = pp.tabs.iter().map(|(p, k)| (*p, *k)).find(|(p, _)| *p > x + eps);
    let hang = pp.left;
    if hang > x + eps && best.is_none_or(|(p, _)| hang < p) {
        best = Some((hang, TabKind::Left));
    }
    if let Some(b) = best {
        return b;
    }
    let step = DEFAULT_TAB * h;
    ((((x + eps) / step).floor() + 1.0) * step, TabKind::Left)
}

/// Lay out MTEXT with paragraph formatting and columns. `base` is the entity's own format,
/// `height` its text height, `width` the column width (0: no wrapping, no columns).
#[expect(
    clippy::too_many_lines,
    reason = "Paragraph and column placement is one ordered state machine; splitting it would obscure the transitions between lines and columns."
)]
#[expect(
    clippy::cast_precision_loss,
    reason = "Column indices are at most MAX_COLUMNS and gap counts at most MAX_ATOMS, so every usize converted here is exact in f64."
)]
pub(super) fn layout(contents: &str, params: &MTextParams, base: &Fmt, shape: bool) -> MTextLayout {
    let height = base.height;
    let width = if params.width.is_finite() && params.width > 0.0 { params.width } else { 0.0 };
    let rotation = if params.rotation.is_finite() { params.rotation } else { 0.0 };
    let paragraphs = Paragraphs::scan(contents);
    let (atoms, fmts) = parse(contents, base.clone());
    let fmt = |index: usize| fmts.get(index).unwrap_or(base);
    let lines = LineBuilder::new(&paragraphs, &fmts, base, width, height, params.break_long_words).build(&atoms);

    // Vertical placement: baselines below the top of each line's column.
    let line_spacing = super::sane_line_spacing(params.line_spacing);
    let cols = params.columns.as_ref().filter(|_| width > 0.0);
    let max_cols = match cols {
        Some(spec) if spec.dynamic => MAX_COLUMNS,
        Some(spec) => spec.count.clamp(1, MAX_COLUMNS),
        None => 1,
    };
    let col_height = |column: usize| -> f64 {
        let Some(spec) = cols else { return 0.0 };
        let value = if spec.heights.is_empty() { spec.height } else { spec.heights.get(column).or(spec.heights.last()).copied().unwrap_or(0.0) };
        if value.is_finite() && value > 0.0 { value } else { 0.0 }
    };
    let mut placed: Vec<(usize, f64)> = Vec::with_capacity(lines.len());
    let (mut column, mut current_y, mut first_in_col, mut force) = (0usize, 0.0f64, true, false);
    let mut col_bottom = vec![0.0f64];
    let mut prev_para: Option<usize> = None;
    for line in &lines {
        let pp = paragraphs.props(line.para);
        let line_height = if line.max_h > 0.0 { line.max_h } else { height };
        let new_para = prev_para != Some(line.para);
        let before = if new_para && prev_para.is_some() { pp.before * height } else { 0.0 };
        let (exact, factor, floor) = match pp.line_spacing {
            Some(ParaLineSpacing::Multiple(v)) => (false, super::sane_line_spacing(v), 0.0),
            Some(ParaLineSpacing::AtLeast(v)) => (false, super::sane_line_spacing(v), height),
            Some(ParaLineSpacing::Exact(v)) => (true, super::sane_line_spacing(v), 0.0),
            None => (params.line_spacing_exact, line_spacing, 0.0),
        };
        let step_h = if exact { height } else { line_height.max(floor) };
        let pitch = |first: bool| if first { line_height } else { step_h * 5.0 / 3.0 * factor + before };
        let column_height = col_height(column);
        if !first_in_col && column + 1 < max_cols && (force || (column_height > 0.0 && current_y + pitch(false) > column_height + 1e-9)) {
            column += 1;
            col_bottom.push(0.0);
            current_y = 0.0;
            first_in_col = true;
        }
        force = false;
        current_y += pitch(first_in_col);
        first_in_col = false;
        placed.push((column, -current_y));
        if let Some(bottom) = col_bottom.get_mut(column) {
            *bottom = current_y;
        }
        if line.para_end {
            current_y += paragraphs.props(line.para).after * height;
            force = paragraphs.column_break(line.para);
        }
        prev_para = Some(line.para);
    }
    let n_cols = match cols {
        Some(spec) if !spec.dynamic => max_cols,
        _ => column + 1,
    };
    let content_h = col_bottom.iter().copied().fold(0.0, f64::max);
    let block_h = match cols {
        Some(_) => (0..n_cols).map(col_height).fold(content_h, f64::max),
        None => content_h,
    };
    let col_w = if width > 0.0 { width } else { lines.iter().map(|line| line.width + paragraphs.props(line.para).right).fold(0.0, f64::max) };
    let gutter = cols.map(|spec| spec.gutter).filter(|g| g.is_finite() && *g >= 0.0).unwrap_or(0.0);
    let total_w = col_w * n_cols as f64 + gutter * n_cols.saturating_sub(1) as f64;
    let attach = params.attach.clamp(1, 9) - 1;
    let (acol, arow) = (attach % 3, attach / 3);
    let top = match arow {
        0 => 0.0,
        1 => block_h / 2.0,
        _ => block_h,
    };
    let box_x0 = match acol {
        0 => 0.0,
        1 => -total_w / 2.0,
        _ => -total_w,
    };
    let reversed = cols.is_some_and(|spec| spec.reversed);
    let insert = params.insert;
    let xf = |point: Vec2| insert + point.rotate(rotation);
    let mut out = MTextLayout { lines: lines.iter().map(|line| line.text.clone()).collect(), cut_off: atoms.len() > MAX_ATOMS, ..Default::default() };
    let mut allowance = super::Allowance::new();
    for (line, (column, base_y)) in lines.iter().zip(placed) {
        let pp = paragraphs.props(line.para);
        let slot = if reversed { n_cols.saturating_sub(1).saturating_sub(column) } else { column };
        let col_x = box_x0 + slot as f64 * (col_w + gutter);
        let right_edge = col_w - pp.right;
        let free = right_edge - line.width;
        let align = pp.alignment(acol);
        let spread =
            width > 0.0 && line.gaps > 0 && free > 0.0 && (align == ParaAlign::Distributed || (align == ParaAlign::Justify && !line.para_end));
        let (shift, per_gap) = match align {
            ParaAlign::Center => (free / 2.0, 0.0),
            ParaAlign::Right => (free, 0.0),
            _ if spread => (0.0, free / line.gaps as f64),
            _ => (0.0, 0.0),
        };
        let offset = |gap: usize| Vec2::new(col_x + shift + per_gap * gap as f64, top + base_y);
        let (gap, x) = line.items.first().map_or((0, line.width), |item| (item.gap, item.x));
        if out.line_starts.is_empty() {
            out.first_line_width = (line.width - x + per_gap * line.gaps.saturating_sub(gap) as f64).max(0.0);
        }
        out.line_starts.push(xf(offset(gap) + Vec2::new(x, 0.0)));
        // Nothing is shaped for a layout of rows only.
        for item in line.items.iter().filter(|_| shape) {
            let fm = fmt(item.fmt);
            if !allowance.left() {
                out.truncated = true;
                continue;
            }
            let mut sh = seg_shape(&item.seg, fm, item.x, &allowance);
            if !allowance.charge(&sh) {
                out.truncated = true;
                continue;
            }
            let off = offset(item.gap);
            sh.map(|point| xf(point + off));
            match out.pieces.last_mut() {
                Some(pc) if pc.color == fm.color => pc.shaped.extend(sh),
                _ => out.pieces.push(MTextPiece { color: fm.color, shaped: sh }),
            }
        }
    }
    for pc in &out.pieces {
        out.strokes.extend(pc.shaped.outlines());
    }
    out.bounds = Bounds2::from_points(
        [Vec2::new(box_x0, top), Vec2::new(box_x0 + total_w, top), Vec2::new(box_x0 + total_w, top - block_h), Vec2::new(box_x0, top - block_h)]
            .map(xf),
    );
    out.column_bounds = (0..n_cols)
        .map(|column| {
            let h = col_bottom.get(column).copied().unwrap_or(0.0).max(col_height(column));
            let slot = if reversed { n_cols.saturating_sub(1).saturating_sub(column) } else { column };
            let x0 = box_x0 + slot as f64 * (col_w + gutter);
            Bounds2::from_points([Vec2::new(x0, top), Vec2::new(x0 + col_w, top), Vec2::new(x0 + col_w, top - h), Vec2::new(x0, top - h)].map(xf))
        })
        .collect();
    out.first_line_height = lines.first().map_or(height, |line| if line.max_h > 0.0 { line.max_h } else { height });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_right_aligned_first_line_starts_at_the_right_edge() {
        let p = MTextParams { width: 30.0, attach: 7, ..MTextParams::new(Vec2::new(10.0, 9.0), 1.0) };
        let start = super::super::layout_mtext_with(r"\pxl35;\pqr;\Psecond", &p).line_starts[0];
        assert!((start.x - (p.insert.x + p.width)).abs() < 1e-9, "{start:?}");
    }

    #[test]
    fn plain_contents_lay_out_as_the_plain_path() {
        for (s, w, a) in [
            ("the quick brown fox jumps over the lazy dog", 8.0, 1u8),
            ("one\\Ptwo\\P\\Pfour", 0.0, 5),
            ("\\H3x;\\Psmall", 0.0, 1),
            ("alpha {\\H2x;beta} gamma delta", 6.0, 9),
            ("A{\\C1;B}C \\S1/2; x", 0.0, 2),
            ("  lead  spaces  and\\P  more", 5.0, 3),
        ] {
            let p = MTextParams { width: w, attach: a, rotation: 0.3, insert: Vec2::new(1.0, 2.0), ..MTextParams::new(Vec2::ZERO, 1.0) };
            let plain = super::super::layout_mtext_with(s, &p);
            // An empty `\p;` code changes nothing but takes the paragraph path.
            let para = super::super::layout_mtext_with(&format!("{s}\\p;"), &p);
            assert_eq!(plain.lines, para.lines, "{s}");
            assert_eq!(plain.strokes.len(), para.strokes.len(), "{s}");
            for (x, y) in plain.strokes.iter().flatten().zip(para.strokes.iter().flatten()) {
                assert!(x.dist(*y) < 1e-9, "{s}: {x:?} vs {y:?}");
            }
            assert!((plain.first_line_height - para.first_line_height).abs() < 1e-9, "{s}");
            assert!(plain.bounds.min.dist(para.bounds.min) < 1e-9 && plain.bounds.max.dist(para.bounds.max) < 1e-9, "{s}");
        }
    }

    #[test]
    fn list_labels() {
        assert_eq!(ListStyle::Number.label(9), "10.");
        assert_eq!(ListStyle::LowerLetter.label(0), "a.");
        assert_eq!(ListStyle::LowerLetter.label(26), "aa.");
        assert_eq!(ListStyle::UpperLetter.label(27), "AB.");
        assert_eq!(list_contents(&["one", "two"], ListStyle::Number, 2.0), "\\pxi-2,l2,t2;1.\tone\\P2.\ttwo");
    }

    #[test]
    fn props_parse_and_persist() {
        let p = Paragraphs::scan("\\pxi-3,l3,t3;1.\tone\\P2.\ttwo\\P\\pi0,l0,tz;plain");
        assert!((p.props(0).first + 3.0).abs() < f64::EPSILON);
        assert!((p.props(0).left - 3.0).abs() < f64::EPSILON);
        assert_eq!(p.props(0).tabs, vec![(3.0, TabKind::Left)]);
        assert_eq!(p.props(1), p.props(0));
        assert!(p.props(2).left.abs() < f64::EPSILON);
        assert!(p.props(2).tabs.is_empty());
        let mut pp = ParaProps::default();
        pp.apply("t2,c4,r6,d8,qc,b0.5");
        assert_eq!(pp.tabs, vec![(2.0, TabKind::Left), (4.0, TabKind::Center), (6.0, TabKind::Right), (8.0, TabKind::Decimal)]);
        assert_eq!(pp.align, ParaAlign::Center);
        assert!((pp.before - 0.5).abs() < f64::EPSILON);
        assert_eq!(pp.line_spacing, None);
        pp.apply("sm1.5,sb0.25,sa0.75");
        assert_eq!(pp.line_spacing, Some(ParaLineSpacing::Multiple(1.5)));
        assert!((pp.before - 0.25).abs() < f64::EPSILON);
        assert!((pp.after - 0.75).abs() < f64::EPSILON);
        let mut back = ParaProps::default();
        back.apply(pp.code().trim_start_matches("\\p").trim_end_matches(';'));
        assert_eq!(back, pp);

        for (code, expected) in [
            ("se1.25", Some(ParaLineSpacing::Exact(1.25))),
            ("sd0.8", Some(ParaLineSpacing::AtLeast(0.8))),
            ("sm2x", Some(ParaLineSpacing::Multiple(2.0))),
            ("s*", None),
        ] {
            pp.apply(code);
            assert_eq!(pp.line_spacing, expected, "{code}");
            let mut round = ParaProps::default();
            round.apply(pp.code().trim_start_matches("\\p").trim_end_matches(';'));
            assert_eq!(round, pp, "{code}");
        }
    }

    #[test]
    fn paragraph_line_spacing_overrides_entity_factor() {
        let p_08 = MTextParams { line_spacing: 0.8, line_spacing_exact: false, ..MTextParams::new(Vec2::ZERO, 0.2) };
        let p_10 = MTextParams { line_spacing: 1.0, line_spacing_exact: false, ..MTextParams::new(Vec2::ZERO, 0.2) };
        let overridden = super::super::layout_mtext_with("\\pxsm1;{AAA ONE\\PBBB TWO\\PCCC THREE}", &p_08);
        let reference = super::super::layout_mtext_with("{AAA ONE\\PBBB TWO\\PCCC THREE}", &p_10);
        assert!(
            overridden.bounds.min.dist(reference.bounds.min) < 1e-9 && overridden.bounds.max.dist(reference.bounds.max) < 1e-9,
            "bounds {:?} vs {:?}",
            overridden.bounds,
            reference.bounds
        );
        assert_eq!(overridden.strokes.len(), reference.strokes.len());
        for (a, b) in overridden.strokes.iter().flatten().zip(reference.strokes.iter().flatten()) {
            assert!(a.dist(*b) < 1e-9, "{a:?} vs {b:?}");
        }

        // Exact mode keeps fixed pitch even over a taller inline character; Multiple and AtLeast expand.
        let p_exact = MTextParams { line_spacing: 1.0, line_spacing_exact: true, ..MTextParams::new(Vec2::ZERO, 0.2) };
        let exact_para = super::super::layout_mtext_with("\\pxse1;A\\P{\\H2x;B}\\PC", &p_08);
        let exact_ref = super::super::layout_mtext_with("A\\P{\\H2x;B}\\PC", &p_exact);
        assert!(exact_para.bounds.min.dist(exact_ref.bounds.min) < 1e-9);
        let at_least_para = super::super::layout_mtext_with("\\pxsd1;A\\P{\\H2x;B}\\PC", &p_08);
        assert!(at_least_para.bounds.height() > exact_para.bounds.height() + 0.1);

        // AtLeast floors step height at entity height when inline runs are shorter; Multiple scales down.
        let at_least_short = super::super::layout_mtext_with("\\pxsd1;A\\P{\\H0.5x;B}\\PC", &p_08);
        let multiple_short = super::super::layout_mtext_with("\\pxsm1;A\\P{\\H0.5x;B}\\PC", &p_08);
        let at_least_plain = super::super::layout_mtext_with("\\pxsd1;A\\PB\\PC", &p_08);
        assert!((at_least_short.bounds.height() - at_least_plain.bounds.height()).abs() < 1e-9);
        assert!(multiple_short.bounds.height() < at_least_short.bounds.height() - 0.05);

        // `\pxs*;` reverts to the entity's line spacing factor for subsequent paragraphs.
        let reset = super::super::layout_mtext_with("\\pxsm1;A\\PB\\P\\pxs*;C", &p_08);
        let all_one = super::super::layout_mtext_with("\\pxsm1;A\\PB\\PC", &p_08);
        assert!(reset.bounds.height() < all_one.bounds.height() - 0.05);

        // `code_after` emits explicit resets (`s*`, `b0`, `a0`) when dropping overrides from `prev`.
        let mut prev = ParaProps::default();
        prev.apply("sm1.5,sb0.25,sa0.75");
        let default = ParaProps::default();
        let reset_code = default.code_after(&prev);
        let mut applied = prev.clone();
        applied.apply(reset_code.trim_start_matches("\\p").trim_end_matches(';'));
        assert_eq!(applied, default, "reset code: {reset_code}");
    }
}
