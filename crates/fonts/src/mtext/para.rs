//! MTEXT paragraph formatting and columns: the `\p…;` paragraph codes (first-line, left and
//! right indents, tab stops, alignment, line spacing, space before and after), tab characters
//! (bulleted and numbered lists are a label, a tab and a hanging indent), column breaks (`\N`)
//! and text flowing through static or dynamic columns.
//!
//! Contents without any of these lay out exactly as in [`super::layout_mtext_with`]'s plain path.

use cadcraft_geom::{Bounds2, Vec2};

use super::{Atom, Fmt, MTextLayout, MTextParams, MTextPiece, Seg, num, parse, seg_plain, seg_shape, seg_width, split_thai};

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
/// `AutoCAD` files: `\pi4.86;` indents the first line by 4.86 units), unless the code carries the
/// `x` flag (`\px…;`), when `i`, `l`, `r` and `t` are multiples of the text height instead
/// (observed in GstarCAD 2021; #3822). Space before and after are in text heights either way.
/// They stay in effect for the following paragraphs until another `\p` changes them.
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
    /// Whether `first` is in text heights (`\pxi`) rather than drawing units (`\pi`).
    pub first_relative: bool,
    /// Whether `left` is in text heights (`\pxl`) rather than drawing units (`\pl`).
    pub left_relative: bool,
    /// Whether `right` is in text heights (`\pxr`) rather than drawing units (`\pr`).
    pub right_relative: bool,
    /// Whether `tabs` are in text heights (`\pxt`) rather than drawing units (`\pt`).
    pub tabs_relative: bool,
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
/// Largest scaled indent or tab position in drawing units (guards against overflow for huge heights).
const MAX_SCALED: f64 = 1e15;

fn units(s: &str) -> Option<f64> {
    if s.trim() == "*" {
        return Some(0.0);
    }
    num(s).filter(|v| v.abs() <= MAX_UNITS)
}

impl ParaProps {
    /// Apply one `\p` argument (`xi-3,l3,t3`, `qc`, `t2,c4,r6`, `tz` …) on top of these
    /// properties. Unknown items are ignored. Each unit-bearing field (`i`, `l`, `r`, `t`) keeps
    /// its own unit flag, so a later code without `x` (e.g. `\pqc;`) does not reinterpret
    /// inherited values.
    pub fn apply(&mut self, arg: &str) {
        let a = arg.trim();
        // The `x` flag applies only to the indents and tab stops set by this code.
        let relative = a.starts_with('x');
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
                    if self.push_tab(t) && t.0 > 0.0 {
                        self.tabs_relative = relative;
                    }
                    continue;
                }
                if matches!(key, 'c' | 'r' | 'd') || key.is_ascii_digit() {
                    continue;
                }
                in_tabs = false;
            }
            match key {
                'i' => {
                    if let Some(v) = units(rest) {
                        self.first = v;
                        self.first_relative = relative && v != 0.0;
                    }
                }
                'l' => {
                    if let Some(v) = units(rest) {
                        self.left = v.max(0.0);
                        self.left_relative = relative && self.left != 0.0;
                    }
                }
                'r' => {
                    if let Some(v) = units(rest) {
                        self.right = v.max(0.0);
                        self.right_relative = relative && self.right != 0.0;
                    }
                }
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
                    self.tabs_relative = false;
                    in_tabs = true;
                    let rest = rest.trim();
                    if !rest.is_empty() && rest != "z" && rest != "*" {
                        let t = match rest.split_at(rest.chars().next().map_or(0, char::len_utf8)) {
                            ("c", v) => units(v).map(|v| (v, TabKind::Center)),
                            ("r", v) => units(v).map(|v| (v, TabKind::Right)),
                            ("d", v) => units(v).map(|v| (v, TabKind::Decimal)),
                            _ => units(rest).map(|v| (v, TabKind::Left)),
                        };
                        if let Some(t) = t
                            && self.push_tab(t)
                            && t.0 > 0.0
                        {
                            self.tabs_relative = relative;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether this paragraph's existing non-zero indents or tab stops are all in text heights
    /// (`\px`), so a newly added indent or tab stop should stay in text heights too.
    pub fn prefers_relative(&self) -> bool {
        let has_rel = (self.first_relative && self.first != 0.0)
            || (self.left_relative && self.left != 0.0)
            || (self.right_relative && self.right != 0.0)
            || (self.tabs_relative && self.tabs.iter().any(|(p, _)| *p > 0.0));
        let has_abs = (!self.first_relative && self.first != 0.0)
            || (!self.left_relative && self.left != 0.0)
            || (!self.right_relative && self.right != 0.0)
            || (!self.tabs_relative && self.tabs.iter().any(|(p, _)| *p > 0.0));
        has_rel && !has_abs
    }

    /// These properties in drawing units for an entity `height` high: any field set with the `x`
    /// flag is multiplied by `height` and clamped to a finite bound. Space before and after are
    /// text heights already and are left as they are.
    pub fn scaled(&self, height: f64) -> ParaProps {
        let h = if height.is_finite() && height > 0.0 { height } else { 1.0 };
        let scale = |v: f64, relative: bool| -> f64 {
            if !v.is_finite() {
                return 0.0;
            }
            let scaled = if relative { v * h } else { v };
            scaled.clamp(-MAX_SCALED, MAX_SCALED)
        };
        ParaProps {
            first: scale(self.first, self.first_relative),
            left: scale(self.left, self.left_relative).max(0.0),
            right: scale(self.right, self.right_relative).max(0.0),
            tabs: self.tabs.iter().map(|(p, k)| (scale(*p, self.tabs_relative).max(0.0), *k)).collect(),
            first_relative: false,
            left_relative: false,
            right_relative: false,
            tabs_relative: false,
            ..self.clone()
        }
    }

    fn push_tab(&mut self, t: (f64, TabKind)) -> bool {
        if self.tabs.len() < MAX_TABS && t.0 >= 0.0 {
            let at = self.tabs.partition_point(|(p, _)| *p < t.0);
            self.tabs.insert(at, t);
            true
        } else {
            false
        }
    }

    /// The `\p…;` code for these properties: the indents, then the right indent, spacing and
    /// alignment where they aren't the default, then the tab stops.
    pub fn code(&self) -> String {
        self.code_after(&Self::default())
    }

    /// The `\p…;` code for these properties following `prev`: emits explicit resets (`s*`, `b0`,
    /// `a0`, `r0`, `tz`) when a paragraph drops an earlier override back to the default. When a
    /// paragraph mixes drawing-unit and text-height values, emits `\p…;\px…;` so each keeps its
    /// own unit on round-trip.
    pub fn code_after(&self, prev: &Self) -> String {
        let n = |v: f64| {
            let s = format!("{v:.4}");
            let s = s.trim_end_matches('0').trim_end_matches('.');
            if s == "-0" { "0".to_string() } else { s.to_string() }
        };
        let first_rel = self.first_relative && self.first != 0.0;
        let left_rel = self.left_relative && self.left != 0.0;
        let right_rel = self.right_relative && self.right > 0.0;
        let tabs_rel = self.tabs_relative && self.tabs.iter().any(|(p, _)| *p > 0.0);

        let has_rel = first_rel || left_rel || right_rel || tabs_rel;
        let has_abs = (!self.first_relative && self.first != 0.0)
            || (!self.left_relative && self.left != 0.0)
            || (!self.right_relative && self.right > 0.0)
            || (!self.tabs_relative && self.tabs.iter().any(|(p, _)| *p > 0.0));

        let format_tabs = |tabs: &[(f64, TabKind)], prev_has_tabs: bool| -> Vec<String> {
            if tabs.is_empty() {
                return if prev_has_tabs { vec!["tz".to_string()] } else { Vec::new() };
            }
            tabs.iter()
                .enumerate()
                .map(|(i, (p, k))| {
                    let kind = match k {
                        TabKind::Left => "",
                        TabKind::Center => "c",
                        TabKind::Right => "r",
                        TabKind::Decimal => "d",
                    };
                    format!("{}{kind}{}", if i == 0 { "t" } else { "" }, n(*p))
                })
                .collect()
        };

        let mut common = Vec::new();
        for (key, v, prev_v) in [('b', self.before, prev.before), ('a', self.after, prev.after)] {
            if v > 0.0 || prev_v > 0.0 {
                common.push(format!("{key}{}", n(v.max(0.0))));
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
        common.extend(q.map(String::from));
        let s = match self.line_spacing {
            Some(ParaLineSpacing::Multiple(v)) => Some(format!("sm{}", n(v))),
            Some(ParaLineSpacing::Exact(v)) => Some(format!("se{}", n(v))),
            Some(ParaLineSpacing::AtLeast(v)) => Some(format!("sd{}", n(v))),
            None if prev.line_spacing.is_some() => Some("s*".to_string()),
            None => None,
        };
        common.extend(s);

        if !(has_rel && has_abs) {
            let mut items = vec![format!("i{}", n(self.first)), format!("l{}", n(self.left))];
            if self.right > 0.0 || prev.right > 0.0 {
                items.push(format!("r{}", n(self.right.max(0.0))));
            }
            items.extend(common);
            items.extend(format_tabs(&self.tabs, !prev.tabs.is_empty()));
            return format!("\\p{}{};", if has_rel { "x" } else { "" }, items.join(","));
        }

        let mut abs_items = Vec::new();
        let mut rel_items = Vec::new();
        if first_rel {
            rel_items.push(format!("i{}", n(self.first)));
        } else {
            abs_items.push(format!("i{}", n(self.first)));
        }
        if left_rel {
            rel_items.push(format!("l{}", n(self.left)));
        } else {
            abs_items.push(format!("l{}", n(self.left)));
        }
        if self.right > 0.0 || prev.right > 0.0 {
            let r = format!("r{}", n(self.right.max(0.0)));
            if right_rel {
                rel_items.push(r);
            } else {
                abs_items.push(r);
            }
        }
        abs_items.extend(common);
        let tab_items = format_tabs(&self.tabs, !prev.tabs.is_empty());
        if tabs_rel {
            rel_items.extend(tab_items);
        } else {
            abs_items.extend(tab_items);
        }
        format!("\\p{};\\px{};", abs_items.join(","), rel_items.join(","))
    }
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
/// each paragraph its label and a tab (`\pi-3,l3,t3;1.<tab>First\P2.<tab>Second`).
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
        // True once `cur` is a fresh state cloned for the current paragraph and not yet pushed into
        // `out.para`, so consecutive `\p` codes in the same paragraph (such as mixed-unit `\p…;\px…;`)
        // update it in place without consuming extra `MAX_STATES` slots.
        let mut dirty = false;
        let brk = |out: &mut Paragraphs, cur: usize, column: bool, dirty: &mut bool| {
            out.para.push(cur);
            out.column_break.push(column);
            *dirty = false;
        };
        for token in Tokens::new(&contents, StackMode::Structured) {
            match token {
                // An unknown code is text, as typed (as the layout reads it), so a line feed after a
                // lone backslash still breaks the paragraph.
                Token::Control('P') | Token::Char('\n') | Token::Unknown('\n') => brk(&mut out, cur, false, &mut dirty),
                Token::Control('N') => brk(&mut out, cur, true, &mut dirty),
                Token::Argument('p', a) => {
                    if dirty {
                        if let Some(st) = out.states.get_mut(cur) {
                            st.apply(a);
                        }
                    } else if out.states.len() < MAX_STATES
                        && let Some(st) = out.states.get(cur)
                    {
                        let mut st = st.clone();
                        st.apply(a);
                        out.states.push(st);
                        cur = out.states.len() - 1;
                        dirty = true;
                    }
                }
                _ => {}
            }
        }
        // A `\p` anywhere in a paragraph applies to all of it: the break pushed the state at
        // the paragraph's end, so the last paragraph gets the final state.
        brk(&mut out, cur, false, &mut dirty);
        out
    }

    /// Scale every stored paragraph state to drawing units for an entity `height` high.
    fn scale_all(&mut self, height: f64) {
        for st in &mut self.states {
            *st = st.scaled(height);
        }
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

static DEFAULT_PROPS: ParaProps = ParaProps {
    first: 0.0,
    left: 0.0,
    right: 0.0,
    align: ParaAlign::Default,
    line_spacing: None,
    tabs: Vec::new(),
    before: 0.0,
    after: 0.0,
    first_relative: false,
    left_relative: false,
    right_relative: false,
    tabs_relative: false,
};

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
    last_format: usize,
}

impl<'a> LineBuilder<'a> {
    fn new(paragraphs: &'a Paragraphs, formats: &'a [Fmt], base: &'a Fmt, width: f64, height: f64) -> Self {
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
            last_format: 0,
        }
    }

    fn format(&self, index: usize) -> &Fmt {
        self.formats.get(index).unwrap_or(self.base)
    }

    fn props(&self, paragraph: usize) -> &ParaProps {
        self.paragraphs.props(paragraph)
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
                self.last_format = *format;
            }
            Atom::Para(format) => {
                self.pending_space = None;
                let next_start = self.first_start(self.paragraph + 1);
                self.last_format = *format;
                self.finish(true, next_start);
                self.paragraph += 1;
            }
            Atom::Word(segments) => self.push_word(segments),
        }
    }

    fn first_start(&self, paragraph: usize) -> f64 {
        let props = self.props(paragraph);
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
        let (available, left) = {
            let props = self.props(self.paragraph);
            (self.available_width(props), props.left.max(0.0))
        };
        let (stop, kind) = next_tab(self.line.width, self.props(self.paragraph), self.height);
        let next_width: f64 = match parts.get(index + 1) {
            Some(Part::Text(segments)) => segments.iter().map(|(segment, format)| seg_width(segment, self.format(*format))).sum(),
            _ => 0.0,
        };
        let x = match kind {
            TabKind::Left => stop,
            TabKind::Center => (stop - next_width / 2.0).max(self.line.width),
            TabKind::Right | TabKind::Decimal => (stop - next_width).max(self.line.width),
        };
        if x > available + 1e-9 && !self.line.items.is_empty() {
            self.finish(false, left);
        } else {
            self.line.width = x;
            self.line.text.push(' ');
        }
    }

    /// Place a word (`index` > 0: the part of a word after a tab, with no space before it). A
    /// word too wide for a line of its own breaks between its Thai words (see `split_thai`).
    fn push_text(&mut self, index: usize, segments: &[(Seg, usize)]) {
        // An empty line can't wrap, so the word gets the room from where the line starts (a
        // first-line indent or a tab stop); otherwise it can wrap to a line at the left indent.
        let room = {
            let props = self.props(self.paragraph);
            let start = if self.line.items.is_empty() { self.line.width } else { props.left.max(0.0) };
            self.available_width(props) - start
        };
        if self.width > 0.0 && self.word_width(segments) > room + 1e-9 {
            for (k, piece) in split_thai(segments.to_vec()).iter().enumerate() {
                self.place(if k == 0 { index } else { index.max(1) }, piece);
            }
        } else {
            self.place(index, segments);
        }
    }

    /// Width of a word's segments, each in its format.
    fn word_width(&self, segments: &[(Seg, usize)]) -> f64 {
        segments.iter().map(|(segment, format)| seg_width(segment, self.format(*format))).sum()
    }

    /// Put a word, or a piece of one, on the current line after any pending space, or start a
    /// new line when it doesn't fit (`index` as in [`Self::push_text`]).
    fn place(&mut self, index: usize, segments: &[(Seg, usize)]) {
        let word_width = self.word_width(segments);
        let space_width = if index == 0 {
            self.pending_space.map_or(0.0, |format| crate::space_width(&self.format(format).font, self.format(format).height, self.format(format).wf))
        } else {
            0.0
        };
        let (available, left) = {
            let props = self.props(self.paragraph);
            (self.available_width(props), props.left.max(0.0))
        };
        if self.width > 0.0 && !self.line.items.is_empty() && self.line.width + space_width + word_width > available + 1e-9 {
            self.finish(false, left);
        } else if index == 0 && (!self.line.items.is_empty() || self.pending_space.is_some()) {
            self.line.width += space_width;
            if self.pending_space.is_some() {
                self.line.text.push(' ');
                self.line.gaps += 1;
            }
        }
        self.pending_space = None;
        for (segment, format) in segments {
            let segment_width = seg_width(segment, self.format(*format));
            self.line.max_h = self.line.max_h.max(self.format(*format).height);
            self.line.text.push_str(&seg_plain(segment));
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
pub(super) fn layout(contents: &str, params: &MTextParams, base: &Fmt) -> MTextLayout {
    let height = base.height;
    let width = if params.width.is_finite() && params.width > 0.0 { params.width } else { 0.0 };
    let rotation = if params.rotation.is_finite() { params.rotation } else { 0.0 };
    let mut paragraphs = Paragraphs::scan(contents);
    paragraphs.scale_all(height);
    let (atoms, fmts) = parse(contents, base.clone());
    let fmt = |index: usize| fmts.get(index).unwrap_or(base);
    let lines = LineBuilder::new(&paragraphs, &fmts, base, width, height).build(&atoms);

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
    let mut out = MTextLayout { lines: lines.iter().map(|line| line.text.clone()).collect(), ..Default::default() };
    let mut allowance = super::Allowance::new();
    for (line, (column, base_y)) in lines.iter().zip(placed) {
        let pp = paragraphs.props(line.para);
        let slot = if reversed { n_cols.saturating_sub(1).saturating_sub(column) } else { column };
        let col_x = box_x0 + slot as f64 * (col_w + gutter);
        let right_edge = col_w - pp.right;
        let free = right_edge - line.width;
        let align = match pp.align {
            ParaAlign::Default => [ParaAlign::Left, ParaAlign::Center, ParaAlign::Right].get(usize::from(acol)).copied().unwrap_or_default(),
            alignment => alignment,
        };
        let spread =
            width > 0.0 && line.gaps > 0 && free > 0.0 && (align == ParaAlign::Distributed || (align == ParaAlign::Justify && !line.para_end));
        let (shift, per_gap) = match align {
            ParaAlign::Center => (free / 2.0, 0.0),
            ParaAlign::Right => (free, 0.0),
            _ if spread => (0.0, free / line.gaps as f64),
            _ => (0.0, 0.0),
        };
        for item in &line.items {
            let fm = fmt(item.fmt);
            if !allowance.left() {
                out.truncated = true;
                continue;
            }
            let mut sh = seg_shape(&item.seg, fm, item.x);
            if !allowance.charge(&sh) {
                out.truncated = true;
                continue;
            }
            let off = Vec2::new(col_x + shift + per_gap * item.gap as f64, top + base_y);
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
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(plain.bounds.min.dist(para.bounds.min) < 1e-9 && plain.bounds.max.dist(para.bounds.max) < 1e-9, "{s}");
        }
    }

    #[test]
    fn list_labels() {
        assert_eq!(ListStyle::Number.label(9), "10.");
        assert_eq!(ListStyle::LowerLetter.label(0), "a.");
        assert_eq!(ListStyle::LowerLetter.label(26), "aa.");
        assert_eq!(ListStyle::UpperLetter.label(27), "AB.");
        assert_eq!(list_contents(&["one", "two"], ListStyle::Number, 2.0), "\\pi-2,l2,t2;1.\tone\\P2.\ttwo");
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
    fn x_codes_are_text_heights_and_plain_codes_drawing_units() {
        // Plain `\p` values are drawing units; the `x` flag makes i/l/r/t text heights.
        let plain = Paragraphs::scan("\\pi2,l3,t4;x");
        assert!(!plain.props(0).first_relative && !plain.props(0).left_relative && !plain.props(0).tabs_relative);
        assert_eq!(plain.props(0).scaled(10.0).left, 3.0);
        let rel = Paragraphs::scan("\\pxi-3,l3,t4;x");
        assert!(rel.props(0).first_relative && rel.props(0).left_relative && rel.props(0).tabs_relative);
        let units = rel.props(0).scaled(10.0);
        assert_eq!((units.first, units.left, units.right), (-30.0, 30.0, 0.0));
        assert_eq!(units.tabs, vec![(40.0, TabKind::Left)]);
        assert!(!units.first_relative && !units.left_relative && !units.tabs_relative);
        // The code comes back with the same flag, so the units survive a round trip.
        assert!(plain.props(0).code().starts_with("\\pi"));
        assert!(rel.props(0).code().starts_with("\\pxi"));
    }

    #[test]
    fn inherited_relative_units_survive_plain_followup_code() {
        // A later `\p` code without `x` (such as `\pqc;`) must not reinterpret inherited `\px` values.
        let seq = Paragraphs::scan("\\pxi-3,l3,t4;one\\P\\pqc;two");
        let p1 = seq.props(1);
        assert_eq!(p1.align, ParaAlign::Center);
        assert!(p1.first_relative && p1.left_relative && p1.tabs_relative);
        let scaled = p1.scaled(10.0);
        assert_eq!((scaled.first, scaled.left), (-30.0, 30.0));
        assert_eq!(scaled.tabs, vec![(40.0, TabKind::Left)]);
        assert_eq!(p1.code(), "\\pxi-3,l3,qc,t4;");

        // Overriding one field without `x` changes only that field's unit; inherited fields stay relative.
        let mixed = Paragraphs::scan("\\pxi-3,l3,t4;one\\P\\pi2;two");
        let p1 = mixed.props(1);
        assert!(!p1.first_relative && p1.left_relative && p1.tabs_relative);
        let scaled = p1.scaled(10.0);
        assert_eq!((scaled.first, scaled.left), (2.0, 30.0));
        assert_eq!(scaled.tabs, vec![(40.0, TabKind::Left)]);
        let round = Paragraphs::scan(&p1.code());
        assert_eq!(round.props(0), p1, "mixed code: {}", p1.code());

        // Consecutive `\p` codes in one paragraph (such as serialized mixed-unit `\p…;\px…;`)
        // update the current paragraph's state in place, so >5,000 alternating mixed-unit
        // paragraphs still fit inside `MAX_STATES`.
        let mut big = String::from("\\pxl1;p0");
        for k in 1..=5_000 {
            let i = if k % 2 == 1 { 1 } else { 2 };
            big.push_str(&format!("\\P\\pi{i};\\pxl1;p{k}"));
        }
        let scanned = Paragraphs::scan(&big);
        assert_eq!(scanned.props(5_000).first, 2.0);
        assert!(!scanned.props(5_000).first_relative);
        assert_eq!(scanned.props(5_000).left, 1.0);
        assert!(scanned.props(5_000).left_relative);
    }

    #[test]
    fn scaled_clamps_overflow_for_huge_height() {
        let rel = Paragraphs::scan("\\pxi-3,l3,r2,t4;x");
        let units = rel.props(0).scaled(f64::MAX);
        assert!(units.first.is_finite() && units.first < 0.0, "{units:?}");
        assert!(units.left.is_finite() && units.left > 0.0, "{units:?}");
        assert!(units.right.is_finite() && units.right > 0.0, "{units:?}");
        assert!(units.tabs.iter().all(|(p, _)| p.is_finite() && *p > 0.0), "{units:?}");
        assert!((units.left + units.first).is_finite());
        // Non-positive or non-finite height falls back to 1.0 rather than flipping signs or producing NaN.
        for bad in [-5.0, 0.0, f64::NAN, f64::INFINITY] {
            let u = rel.props(0).scaled(bad);
            assert_eq!((u.first, u.left, u.right), (-3.0, 3.0, 2.0), "{bad}");
            assert_eq!(u.tabs, vec![(4.0, TabKind::Left)], "{bad}");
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
