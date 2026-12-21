//! MTEXT: inline-format parsing, word wrap and attachment.

use cadcraft_geom::{Bounds2, Vec2};

use crate::{Shaped, TextFont, shape_line, text_extent, text_width};

pub(crate) mod para;

/// Strip MTEXT formatting codes to plain text with `\n` paragraph breaks.
/// Stacked fractions `\S1/2;` become `1/2`; `\~` is a space; braces are dropped.
pub fn plain_mtext(s: &str) -> String {
    let s = unescape_codes(s);
    let s = s.as_ref();
    let mut out = String::with_capacity(s.len());
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    for token in Tokens::new(s, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') => out.push('\n'),
            Token::Control('~') => out.push(' '),
            Token::Control(c @ ('\\' | '{' | '}')) => out.push(c),
            Token::Stack(raw) => {
                let stack: String = raw.chars().map(|c| if matches!(c, '^' | '#') { '/' } else { c }).collect();
                if out.chars().last().is_some_and(|c| c.is_ascii_digit()) && stack.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                out.push_str(stack.trim_end_matches('/'));
            }
            // An unknown code or a malformed `\U+` / `\M+` is shown as typed, as AutoCAD shows it:
            // keep the backslash and read the code as text. A trailing lone backslash is dropped.
            Token::Unknown(c) => {
                out.push('\\');
                if c != '\r' {
                    out.push(c);
                }
            }
            Token::Char('\r') => {}
            Token::Char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// A colour set inline with `\C` (ACI) or `\c` (24-bit RGB as 0xRRGGBB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MTextColor {
    /// 1..=255, or 256 for ByLayer (`\C256;`): the layer's colour, whatever the object's own.
    Aci(u16),
    Rgb(u32),
}

/// MTEXT layout parameters.
#[derive(Clone, Debug)]
pub struct MTextParams {
    pub insert: Vec2,
    pub height: f64,
    /// Column (reference rectangle) width; 0 = no wrapping.
    pub width: f64,
    /// 1..=9: TL TC TR ML MC MR BL BC BR.
    pub attach: u8,
    pub rotation: f64,
    pub line_spacing: f64,
    /// Exactly: every line pitch is `line_spacing` times the entity height, whatever the line's
    /// tallest character; At least (`false`): taller characters push lines apart.
    pub line_spacing_exact: bool,
    /// Base font (the text style's), switched inline by `\f` / `\F`.
    pub font: TextFont,
    pub width_factor: f64,
    pub oblique: f64,
    /// Columns the text flows through (each `width` wide); `None`: one column.
    pub columns: Option<para::MTextColumnSpec>,
}

impl MTextParams {
    pub fn new(insert: Vec2, height: f64) -> Self {
        MTextParams {
            insert,
            height,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            line_spacing: 1.0,
            line_spacing_exact: false,
            font: TextFont::Stroke,
            width_factor: 1.0,
            oblique: 0.0,
            columns: None,
        }
    }
}

/// Geometry of one colour run (`color` = None: the entity's colour).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MTextPiece {
    pub color: Option<MTextColor>,
    pub shaped: Shaped,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MTextLayout {
    /// Every stroke and glyph outline as polylines, in world coordinates.
    pub strokes: Vec<Vec<Vec2>>,
    /// Geometry by colour run (strokes plus fillable glyph outlines).
    pub pieces: Vec<MTextPiece>,
    pub bounds: Bounds2,
    /// The box of each column, in the order the text flows through them, measured like `bounds`
    /// but without the gutters and to each column's own height. One column: `bounds`.
    pub column_bounds: Vec<Bounds2>,
    /// Plain text of each laid-out line.
    pub lines: Vec<String>,
    /// Whether the geometry stops short: the layout reached its allowance of retained points
    /// ([`Allowance`]) and the segments after that are not drawn.
    pub truncated: bool,
}

/// The points all the segments of one layout may keep together, each counted for both copies the
/// layout holds: the allowance one shaped line has (`MAX_SHAPED_POINTS`), so a short repeated detailed glyph over many segments cannot multiply it.
pub(crate) struct Allowance(usize);

/// The points one layout may build to measure its words ([`seg_extent`]): the allowance one
/// shaped line has. Measuring a word in an outline or stroke font shapes it; once a layout has
/// measured this many points, its remaining words are measured by their advances and the text
/// height, as before AutoCAD's drawn-extent rule, so a long text in a detailed font costs no more
/// than its geometry may.
pub(crate) struct Measure(std::cell::Cell<usize>);

impl Measure {
    pub(crate) fn new() -> Self {
        Measure(std::cell::Cell::new(crate::ttf::MAX_SHAPED_POINTS))
    }
}

impl Allowance {
    pub(crate) fn new() -> Self {
        Allowance(crate::ttf::MAX_SHAPED_POINTS)
    }

    /// Whether any allowance is left, before a segment is shaped.
    pub(crate) fn left(&self) -> bool {
        self.0 > 0
    }

    /// What keeping `sh` costs: its points, kept twice (in the piece and again in the layout's
    /// flat `strokes`).
    fn cost(sh: &Shaped) -> usize {
        2 * (sh.strokes.iter().map(Vec::len).sum::<usize>() + sh.glyphs.iter().flatten().map(Vec::len).sum::<usize>())
    }

    /// Whether `cost` (as [`Self::cost`] counts it) still fits in what is left.
    fn covers(&self, cost: usize) -> bool {
        cost <= self.0
    }

    /// Charge the points of `sh`; false (and nothing left) when it does not fit.
    pub(crate) fn charge(&mut self, sh: &Shaped) -> bool {
        match self.0.checked_sub(Self::cost(sh)) {
            Some(rest) => {
                self.0 = rest;
                true
            }
            None => {
                self.0 = 0;
                false
            }
        }
    }
}

/// Inline character format.
#[derive(Clone, Debug)]
struct Fmt {
    font: TextFont,
    height: f64,
    color: Option<MTextColor>,
    under: bool,
    over: bool,
    wf: f64,
    /// `\T` tracking: each character's advance times this (0.75 to 4, the format's range); 1 is normal.
    tracking: f64,
    oblique: f64,
    /// `\A`: vertical alignment of tolerance stacks (`^`) on the line: 0 bottom, 1 centre, 2 top.
    valign: u8,
}

/// One shaped unit of a word.
#[derive(Clone, Debug)]
enum Seg {
    Text(String),
    /// Stacked text: top, bottom, separator (`/` bar, `#` diagonal, `^` tolerance).
    Stack(String, String, char),
}

#[derive(Clone, Debug)]
enum Atom {
    Word(Vec<(Seg, usize)>),
    Space(usize),
    Para(usize),
}

/// Upper bound on parsed atoms (words, spaces and paragraph breaks) per MTEXT. Hostile contents
/// are cut here: once more than this many atoms are parsed, `parse` stops reading and the rest
/// of the contents is silently dropped from the layout. There is no warning to the caller.
const MAX_ATOMS: usize = 200_000;
/// Scale of stacked text relative to the surrounding text.
const STACK_SCALE: f64 = 0.7;
/// The tracking (`\T`) the MTEXT format allows, as a factor of the normal spacing.
const MIN_TRACKING: f64 = 0.75;
const MAX_TRACKING: f64 = 4.0;

// Shared DXF escape handling and parameterized-command classification.
pub(crate) use craft_dxf::mtext::unescape_codes;

/// A size code's argument (`\H`, `\W`, `\T`): `2x` multiplies the current value (`true`),
/// `2` sets it; `None` when it isn't a number.
fn factor(a: &str) -> (bool, Option<f64>) {
    match a.trim().strip_suffix(['x', 'X']) {
        Some(r) => (true, num(r)),
        None => (false, num(a)),
    }
}

/// The line-spacing factor to lay out with: AutoCAD's 0.25..=4 range, 1 for a missing or
/// non-finite value.
pub(crate) fn sane_line_spacing(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v.clamp(0.25, 4.0) } else { 1.0 }
}

fn num(a: &str) -> Option<f64> {
    a.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `\fArial|b1|i0|c0|p34;` → the font, trying a bold/italic face first.
fn font_switch(a: &str) -> Option<TextFont> {
    let mut parts = a.split('|');
    let name = parts.next().unwrap_or("").trim();
    if name.is_empty() {
        return None;
    }
    let (mut bold, mut italic) = (false, false);
    for p in parts {
        match p {
            "b1" => bold = true,
            "i1" => italic = true,
            _ => {}
        }
    }
    let style = match (bold, italic) {
        (true, true) => Some("bold italic"),
        (true, false) => Some("bold"),
        (false, true) => Some("italic"),
        _ => None,
    };
    if let Some(st) = style {
        for cand in [format!("{name} {st}"), format!("{name}-{}", st.replace(' ', "")), format!("{name}{}", if bold { "bd" } else { "i" })] {
            if let Some(f) = crate::ttf::find(&cand) {
                return Some(TextFont::Outline(f));
            }
        }
    }
    Some(TextFont::resolve(name))
}

/// Parse MTEXT contents into words, spaces and paragraph breaks with their formats.
fn parse(contents: &str, base: Fmt) -> (Vec<Atom>, Vec<Fmt>) {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens, split_stack};
    let h_min = base.height * 1e-3;
    let h_max = if (base.height * 1e3).is_finite() { base.height * 1e3 } else { f64::MAX };
    let mut fmts = vec![base];
    let mut cur = 0usize;
    let mut stack: Vec<usize> = Vec::new();
    let mut atoms: Vec<Atom> = Vec::new();
    let mut word: Vec<(Seg, usize)> = Vec::new();
    let push_char = |word: &mut Vec<(Seg, usize)>, c: char, f: usize| {
        if let Some((Seg::Text(t), wf)) = word.last_mut()
            && *wf == f
        {
            t.push(c);
            return;
        }
        word.push((Seg::Text(c.to_string()), f));
    };
    let end_word = |atoms: &mut Vec<Atom>, word: &mut Vec<(Seg, usize)>| {
        if !word.is_empty() {
            atoms.push(Atom::Word(std::mem::take(word)));
        }
    };
    // A character read as text: a line feed breaks the paragraph and a space ends the word.
    let text_char = |atoms: &mut Vec<Atom>, word: &mut Vec<(Seg, usize)>, c: char, f: usize| match c {
        '\r' => {}
        '\n' => {
            end_word(atoms, word);
            atoms.push(Atom::Para(f));
        }
        ' ' => {
            end_word(atoms, word);
            atoms.push(Atom::Space(f));
        }
        c => push_char(word, c, f),
    };
    // Derive a new format from the current one.
    let derive = |fmts: &mut Vec<Fmt>, cur: &mut usize, f: &dyn Fn(&mut Fmt)| {
        let mut n = fmts.get(*cur).cloned().unwrap_or(Fmt {
            font: TextFont::Stroke,
            height: 1.0,
            color: None,
            under: false,
            over: false,
            wf: 1.0,
            tracking: 1.0,
            oblique: 0.0,
            valign: 1,
        });
        f(&mut n);
        if fmts.len() < 100_000 {
            fmts.push(n);
            *cur = fmts.len() - 1;
        }
    };
    for token in Tokens::new(contents, StackMode::Structured) {
        if atoms.len() > MAX_ATOMS {
            break;
        }
        match token {
            Token::Control('P' | 'N') => {
                end_word(&mut atoms, &mut word);
                atoms.push(Atom::Para(cur));
            }
            Token::Control('~') => push_char(&mut word, '\u{a0}', cur),
            Token::Control(c @ ('\\' | '{' | '}')) => push_char(&mut word, c, cur),
            Token::Control('L') => derive(&mut fmts, &mut cur, &|f| f.under = true),
            Token::Control('l') => derive(&mut fmts, &mut cur, &|f| f.under = false),
            Token::Control('O') => derive(&mut fmts, &mut cur, &|f| f.over = true),
            Token::Control('o') => derive(&mut fmts, &mut cur, &|f| f.over = false),
            Token::Stack(raw) => {
                let (top, bottom, sep) = split_stack(raw);
                word.push((Seg::Stack(top, bottom, sep.unwrap_or('/')), cur));
            }
            Token::Argument('f' | 'F', a) => {
                if let Some(font) = font_switch(a) {
                    derive(&mut fmts, &mut cur, &|f| f.font = font.clone());
                }
            }
            Token::Argument('H', a) => {
                let (rel, v) = factor(a);
                if let Some(v) = v.filter(|v| *v > 0.0 && *v < 1e6) {
                    // Relative heights compound; keep the result within 1e-3..1e3 times the
                    // MTEXT's own height, never infinite.
                    derive(&mut fmts, &mut cur, &|f| f.height = if rel { (f.height * v).min(h_max).max(h_min) } else { v });
                }
            }
            Token::Argument('W', a) => {
                // `\W2x;` multiplies the current factor (like `\H2x;`); `\W2;` sets it.
                let (rel, v) = factor(a);
                if let Some(v) = v.filter(|v| *v > 0.01 && *v < 100.0) {
                    // Relative factors compound; keep the result within the absolute range.
                    derive(&mut fmts, &mut cur, &|f| f.wf = if rel { (f.wf * v).clamp(0.01, 100.0) } else { v });
                }
            }
            Token::Argument('T', a) => {
                // Tracking, as a factor of the normal spacing: `\T1.55;` sets it, `\T2x;`
                // multiplies the current one (like `\W` and `\H`). The format allows 0.75 to 4; a
                // value outside, or a product outside, is held to that range.
                let (rel, v) = factor(a);
                if let Some(v) = v.filter(|v| *v > 0.0) {
                    derive(&mut fmts, &mut cur, &|f| {
                        f.tracking = (if rel { f.tracking * v } else { v }).clamp(MIN_TRACKING, MAX_TRACKING);
                    });
                }
            }
            Token::Argument('Q', a) => {
                if let Some(v) = num(a).filter(|v| v.abs() < 85.0) {
                    derive(&mut fmts, &mut cur, &|f| f.oblique = v.to_radians());
                }
            }
            Token::Argument('C', a) => {
                if let Ok(v) = a.trim().parse::<u16>() {
                    // 256 is ByLayer and kept; 0 (ByBlock) and values past 256 use the object's colour.
                    let col = if v == 0 || v > 256 { None } else { Some(MTextColor::Aci(v)) };
                    derive(&mut fmts, &mut cur, &|f| f.color = col);
                }
            }
            Token::Argument('c', a) => {
                if let Ok(v) = a.trim().parse::<u32>() {
                    derive(&mut fmts, &mut cur, &|f| f.color = Some(MTextColor::Rgb(v & 0xFF_FFFF)));
                }
            }
            Token::Argument('A', a) => {
                if let Ok(v @ 0..=2) = a.trim().parse::<u8>() {
                    derive(&mut fmts, &mut cur, &|f| f.valign = v);
                }
            }
            Token::OpenGroup => {
                if stack.len() < 256 {
                    stack.push(cur);
                }
            }
            Token::CloseGroup => {
                if let Some(f) = stack.pop() {
                    cur = f;
                }
            }
            // An unknown code or a malformed `\U+` / `\M+` is shown as typed, as AutoCAD shows it:
            // keep the backslash and read the code as text (#2952).
            Token::Unknown(c) => {
                push_char(&mut word, '\\', cur);
                text_char(&mut atoms, &mut word, c, cur);
            }
            Token::Char(c) => text_char(&mut atoms, &mut word, c, cur),
            _ => {}
        }
    }
    end_word(&mut atoms, &mut word);
    (atoms, fmts)
}

/// `word` split where a line may wrap inside it: between two Thai words, as Thai writes no
/// spaces between words ([`crate::linebreak::thai_breaks`]). The pieces keep the word's segments
/// and formats in order and are laid out side by side, so the text looks the same and only gains
/// places to wrap. A word without Thai comes back whole.
///
/// Lines still wrap at spaces first, as before: only a word too wide for a line of its own (which
/// would run out of the column) is split, so text that fits keeps its line breaks, as its author
/// saw them.
fn split_thai(word: Vec<(Seg, usize)>) -> Vec<Vec<(Seg, usize)>> {
    if !word.iter().any(|(seg, _)| matches!(seg, Seg::Text(t) if t.chars().any(crate::complex::is_thai))) {
        return vec![word];
    }
    // The word's characters, a stacked fraction standing as one object replacement character
    // (never next to a Thai break).
    let text: String = word
        .iter()
        .map(|(seg, _)| match seg {
            Seg::Text(t) => t.as_str(),
            Seg::Stack(..) => "\u{FFFC}",
        })
        .collect();
    let breaks = crate::linebreak::thai_breaks(&text);
    if breaks.is_empty() {
        return vec![word];
    }
    let mut pieces = Vec::with_capacity(breaks.len().saturating_add(1));
    let mut breaks = breaks.iter().copied().peekable();
    let mut piece: Vec<(Seg, usize)> = Vec::new();
    // Character offset of the segment being split.
    let mut at = 0usize;
    for (seg, format) in word {
        let Seg::Text(t) = seg else {
            piece.push((seg, format));
            at += 1;
            continue;
        };
        let n = t.chars().count();
        let (mut rest, mut rest_at) = (t.as_str(), at);
        while let Some(b) = breaks.next_if(|&b| b < at + n) {
            let k = b.saturating_sub(rest_at);
            let byte = rest.char_indices().nth(k).map_or(rest.len(), |(i, _)| i);
            let (head, tail) = rest.split_at_checked(byte).unwrap_or((rest, ""));
            if !head.is_empty() {
                piece.push((Seg::Text(head.to_string()), format));
            }
            if !piece.is_empty() {
                pieces.push(std::mem::take(&mut piece));
            }
            (rest, rest_at) = (tail, b.max(rest_at));
        }
        if !rest.is_empty() {
            piece.push((Seg::Text(rest.to_string()), format));
        }
        at += n;
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// Whether `t` is spread by `f`'s tracking. Right-to-left text is shaped as a whole, so it keeps
/// its normal spacing.
fn tracked(f: &Fmt, t: &str) -> bool {
    (f.tracking - 1.0).abs() > 1e-9 && !crate::bidi::has_rtl(t)
}

/// `t` cut where tracking spreads it: each piece is a grapheme cluster (UAX #29), what a reader
/// sees as one character, so a mark stays on its letter, Thai sara am on its consonant and a
/// joined emoji whole. An invisible format character (a bidi mark, a zero-width space) may be a
/// cluster of its own there; it stays with the one before it, so it adds no step.
fn track_clusters(t: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut start = 0;
    for at in icu_segmenter::GraphemeClusterSegmenter::new().segment_str(t) {
        if at == 0 || t.get(at..).and_then(|rest| rest.chars().next()).is_none_or(crate::bidi::is_format_control) {
            continue;
        }
        out.push(&t[start..at]);
        start = at;
    }
    if start < t.len() {
        out.push(&t[start..]);
    }
    out
}

/// Each cluster's normal advance in `f`: what it adds to the width of the text when followed by
/// the next one, so the spacing a font puts between characters (and any kerning) counts. The
/// last cluster adds its own width. Linear in the clusters: two widths are measured per cluster.
fn track_advances(f: &Fmt, clusters: &[&str]) -> Vec<f64> {
    let width = |s: &str| text_width(&f.font, s, f.height, f.wf);
    clusters
        .iter()
        .enumerate()
        .map(|(i, c)| match clusters.get(i + 1) {
            Some(next) => width(&format!("{c}{next}")) - width(next),
            None => width(c),
        })
        .collect()
}

/// The width of text `t` in format `f`: with tracking, the step from each character to the next is
/// its advance times the factor (the characters keep their shapes, and the last one its width).
fn text_width_in(f: &Fmt, t: &str) -> f64 {
    if !tracked(f, t) {
        return text_width(&f.font, t, f.height, f.wf);
    }
    let advances = track_advances(f, &track_clusters(t));
    match advances.split_last() {
        Some((last, steps)) => steps.iter().sum::<f64>() * f.tracking + last,
        None => 0.0,
    }
}

/// Whether `seg` is right-to-left text, which tracking leaves as it is (see [`tracked`]).
fn seg_rtl(seg: &Seg) -> bool {
    matches!(seg, Seg::Text(t) if crate::bidi::has_rtl(t))
}

/// The width of a space between words in format `f`, tracked like any character, except next to
/// right-to-left text: that keeps its normal spacing, so the space between its words does too.
/// `before` is the segment before the space on the line, `after` the word after it. Both layouts
/// decide here, so they wrap alike.
fn space_width_in(f: &Fmt, before: Option<&Seg>, after: &[(Seg, usize)]) -> f64 {
    let width = crate::space_width(&f.font, f.height, f.wf);
    if before.is_some_and(seg_rtl) || after.first().is_some_and(|(seg, _)| seg_rtl(seg)) { width } else { width * f.tracking }
}

/// What tracking adds after the last character of `seg` when something follows it on the line (a
/// space, a tab or the next segment of the word): the step from that character to the next one is
/// its advance times the factor, as it is inside the text. [`seg_width`] ends at the character's
/// own width, so a line still ends where its last character does.
fn seg_trail(seg: &Seg, f: &Fmt) -> f64 {
    match seg {
        Seg::Text(t) if tracked(f, t) => track_clusters(t).last().map_or(0.0, |c| text_width(&f.font, c, f.height, f.wf) * (f.tracking - 1.0)),
        _ => 0.0,
    }
}

/// The width of a word's segments set one after the other, each in its format: the tracking after
/// every segment but the last counts.
fn run_width<'f>(segments: &[(Seg, usize)], fmt: impl Fn(usize) -> &'f Fmt) -> f64 {
    let widths: f64 = segments.iter().map(|(segment, format)| seg_width(segment, fmt(*format))).sum();
    let trails: f64 = segments.iter().rev().skip(1).map(|(segment, format)| seg_trail(segment, fmt(*format))).sum();
    widths + trails
}

fn seg_width(seg: &Seg, f: &Fmt) -> f64 {
    match seg {
        Seg::Text(t) => text_width_in(f, t),
        Seg::Stack(top, bottom, sep) => {
            let hs = f.height * STACK_SCALE;
            let wt = text_width(&f.font, top, hs, f.wf);
            let wb = text_width(&f.font, bottom, hs, f.wf);
            match sep {
                '#' => wt + wb + f.height * 0.5,
                '^' => wt.max(wb),
                _ => wt.max(wb) + f.height * 0.2,
            }
        }
    }
}

/// The box AutoCAD measures a segment by, from its left end on the baseline ([`text_extent`],
/// slanted by an oblique angle); a stacked fraction by its width and the text height.
fn seg_extent(seg: &Seg, f: &Fmt, measure: &Measure) -> Option<Bounds2> {
    match seg {
        // Each character where its tracked advance puts it, as `seg_shape` draws them.
        Seg::Text(t) if tracked(f, t) => {
            let single = Fmt { tracking: 1.0, ..f.clone() };
            let clusters = track_clusters(t);
            let mut at = 0.0;
            let mut out = None;
            for (cluster, advance) in clusters.iter().zip(track_advances(f, &clusters)) {
                let b = seg_extent(&Seg::Text((*cluster).to_string()), &single, measure);
                out = union(out, b.map(|b| shifted(b, at)));
                at += advance * f.tracking;
            }
            out
        }
        // An SHX font's extents come from its cached glyphs; nothing is shaped.
        Seg::Text(t) if f.font.is_shx() => text_extent(&f.font, t, f.height, f.wf, f.oblique),
        Seg::Text(_) if measure.0.get() == 0 => Some(Bounds2::new(Vec2::ZERO, Vec2::new(seg_width(seg, f), f.height))),
        Seg::Text(t) => {
            let sh = crate::shape_line(&f.font, t, f.height, f.wf, f.oblique);
            let points = sh.strokes.iter().map(Vec::len).sum::<usize>() + sh.glyphs.iter().flatten().map(Vec::len).sum::<usize>();
            measure.0.set(measure.0.get().saturating_sub(points));
            crate::ink_extent(&sh)
        }
        Seg::Stack(..) => {
            let k = f.oblique.tan();
            let k = if k.is_finite() { k } else { 0.0 };
            let b = Bounds2::new(Vec2::ZERO, Vec2::new(seg_width(seg, f), f.height));
            Some(Bounds2::from_points(b.corners().map(|p| Vec2::new(p.x + p.y * k, p.y))))
        }
    }
}

/// Union of two optional boxes.
fn union(a: Option<Bounds2>, b: Option<Bounds2>) -> Option<Bounds2> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(&b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// `b` moved right by `dx`.
fn shifted(b: Bounds2, dx: f64) -> Bounds2 {
    Bounds2::new(b.min + Vec2::new(dx, 0.0), b.max + Vec2::new(dx, 0.0))
}

/// The box of a word's segments laid end to end from 0, each in its format.
fn word_extent<'f>(segments: &[(Seg, usize)], fmt: impl Fn(usize) -> &'f Fmt, measure: &Measure) -> Option<Bounds2> {
    word_extents(segments, fmt, measure).0
}

/// [`word_extent`], and the box of each segment from its own left end.
fn word_extents<'f>(segments: &[(Seg, usize)], fmt: impl Fn(usize) -> &'f Fmt, measure: &Measure) -> (Option<Bounds2>, Vec<Option<Bounds2>>) {
    let mut x = 0.0;
    let mut out = None;
    let mut each = Vec::with_capacity(segments.len());
    for (segment, format) in segments {
        let f = fmt(*format);
        let b = seg_extent(segment, f, measure);
        out = union(out, b.map(|b| shifted(b, x)));
        each.push(b);
        x += seg_width(segment, f) + seg_trail(segment, f);
    }
    (out, each)
}

/// Whether two formats draw alike (AutoCAD merges runs that do into one fragment).
fn same_format(a: &Fmt, b: &Fmt) -> bool {
    let same_font = match (&a.font, &b.font) {
        (TextFont::Stroke, TextFont::Stroke) => true,
        (TextFont::Outline(x), TextFont::Outline(y)) => x == y,
        (TextFont::Shx(x), TextFont::Shx(y)) => std::sync::Arc::ptr_eq(x, y) || x.same_fonts(y),
        _ => false,
    };
    same_font
        && a.height.to_bits() == b.height.to_bits()
        && a.wf.to_bits() == b.wf.to_bits()
        && a.tracking.to_bits() == b.tracking.to_bits()
        && a.oblique.to_bits() == b.oblique.to_bits()
        && a.color == b.color
        && a.under == b.under
        && a.over == b.over
        && a.valign == b.valign
}

/// Whether spaces in formats `spaces` between a word ending in format `before` and one starting
/// in `after` make a fragment of their own (formatted unlike both neighbours). AutoCAD then
/// doesn't drop the line's leading side bearing: a line holding such a fragment, like one
/// starting with spaces, is justified from its start (measured against AutoCAD; a run of
/// spaces that shares the format of either word does not do this).
fn lone_spaces<'f>(spaces: &[usize], before: usize, after: usize, fmt: impl Fn(usize) -> &'f Fmt) -> bool {
    !spaces.is_empty() && spaces.iter().all(|&s| !same_format(fmt(s), fmt(before)) && !same_format(fmt(s), fmt(after)))
}

/// Whether a word that fits ends the line's room: AutoCAD breaks when the room the word needs
/// reaches the column exactly, not only when it passes it.
fn overflows(needed: f64, available: f64) -> bool {
    needed > available - 1e-9
}

/// The total width of pending spaces, each in its format (AutoCAD keeps every space of a run),
/// between the segment `before` them on the line and the word `after` ([`space_width_in`]).
fn spaces_width<'f>(pending: &[usize], fmt: impl Fn(usize) -> &'f Fmt, before: Option<&Seg>, after: &[(Seg, usize)]) -> f64 {
    pending.iter().map(|&format| space_width_in(fmt(format), before, after)).sum()
}

/// How far the first line's baseline sits below the top of an MTEXT: its height, or as much
/// as its drawing reaches above the baseline (accents over capitals), as AutoCAD keeps the
/// drawing inside the top.
fn first_drop(height: f64, ext: Option<Bounds2>) -> f64 {
    ext.map_or(height, |b| height.max(b.max.y))
}

/// The baseline-to-baseline step from a line of largest text height `prev_h` to the next line
/// (largest text height `next_h`, drawing `next_ext`) of an MTEXT of height `h`, at AutoCAD's
/// "at least" spacing with factor 1: a third of `prev_h` and `h` below the baseline, then the
/// next line's height or its drawing's top if that is higher. Lines all of height `h` step 5/3
/// `h`; a line twice as high steps `h` more before it and `h`/3 more after it, and a line whose
/// accents rise above its height steps their excess more before it (measured against AutoCAD
/// on SHX and TrueType fonts).
fn line_step(h: f64, prev_h: f64, next_h: f64, next_ext: Option<Bounds2>) -> f64 {
    (prev_h + h) / 3.0 + first_drop(next_h, next_ext)
}

/// How far the last line's drawing reaches below its baseline (descenders), which AutoCAD
/// counts into the MTEXT's height for middle and bottom attachment.
fn last_descent(ext: Option<Bounds2>) -> f64 {
    ext.map_or(0.0, |b| (-b.min.y).max(0.0))
}

/// How much room a word needs at the end of a line, as AutoCAD wraps MTEXT: the width of its
/// extent, not of its advances. AutoCAD keeps a word on the line when the pen position where the
/// word starts plus that width fits the column (measured against AutoCAD on SHX and TrueType
/// fonts: the word's own leading side bearing and the trailing one of its last character don't
/// count, while the advances before it, spaces included, do).
fn room_needed(extent: Option<Bounds2>, advance: f64) -> f64 {
    extent.map_or(advance, |b| b.width())
}

/// Shape a segment with its left end at `origin_x` on the baseline. `budget` is what is left of
/// the layout's allowance. A tracked segment is shaped a character at a time and stops once it
/// has outgrown it, so it holds at most that plus one character's shape (capped like any one
/// shape); a segment that stopped early never fits, and the layout drops it.
fn seg_shape(seg: &Seg, format: &Fmt, origin_x: f64, budget: &Allowance) -> Shaped {
    let height = format.height;
    let mut out = Shaped::default();
    let put = |text: &str, size: f64, at: Vec2| {
        if text.is_empty() {
            return Shaped::default();
        }
        let mut sh = shape_line(&format.font, text, size, format.wf, format.oblique);
        sh.map(|point| point + at);
        sh
    };
    let width = seg_width(seg, format);
    match seg {
        Seg::Text(text) if tracked(format, text) => {
            // Each character where its tracked advance puts it.
            let clusters = track_clusters(text);
            let mut at = origin_x;
            let mut spent = 0;
            for (cluster, advance) in clusters.iter().zip(track_advances(format, &clusters)) {
                if !budget.covers(spent) {
                    break;
                }
                let piece = put(cluster, height, Vec2::new(at, 0.0));
                spent += Allowance::cost(&piece);
                out.extend(piece);
                at += advance * format.tracking;
            }
        }
        Seg::Text(text) => out.extend(put(text, height, Vec2::new(origin_x, 0.0))),
        Seg::Stack(top, bottom, sep) => {
            let hs = height * STACK_SCALE;
            let wt = text_width(&format.font, top, hs, format.wf);
            let wb = text_width(&format.font, bottom, hs, format.wf);
            match sep {
                '#' => {
                    out.extend(put(top, hs, Vec2::new(origin_x, height * 0.4)));
                    let sx = origin_x + wt + height * 0.1;
                    out.extend(put(bottom, hs, Vec2::new(sx + height * 0.4, -height * 0.05)));
                    out.strokes.push(vec![Vec2::new(sx, -height * 0.1), Vec2::new(sx + height * 0.3, height * 1.1)]);
                }
                '^' => {
                    // Tolerances: centred on the line, or the lower value on the baseline (\A0) or
                    // the upper value level with the text (\A2).
                    let (yt, yb) = match format.valign {
                        0 => (hs + height * 0.1, 0.0),
                        2 => (0.0, -hs - height * 0.1),
                        _ => (height * 0.55, height * 0.45 - hs),
                    };
                    out.extend(put(top, hs, Vec2::new(origin_x, yt)));
                    out.extend(put(bottom, hs, Vec2::new(origin_x, yb)));
                }
                _ => {
                    let bar = height * 0.45;
                    out.extend(put(top, hs, Vec2::new(origin_x + (width - wt) / 2.0, bar + height * 0.12)));
                    out.extend(put(bottom, hs, Vec2::new(origin_x + (width - wb) / 2.0, bar - height * 0.12 - hs)));
                    out.strokes.push(vec![Vec2::new(origin_x, bar), Vec2::new(origin_x + width, bar)]);
                }
            }
        }
    }
    if format.under {
        out.strokes.push(vec![Vec2::new(origin_x, -height * 0.2), Vec2::new(origin_x + width, -height * 0.2)]);
    }
    if format.over {
        out.strokes.push(vec![Vec2::new(origin_x, height * 1.2), Vec2::new(origin_x + width, height * 1.2)]);
    }
    out
}

fn seg_plain(seg: &Seg) -> String {
    match seg {
        Seg::Text(t) => t.replace('\u{a0}', " "),
        Seg::Stack(a, b, _) => format!("{a}/{b}"),
    }
}

/// One laid-out piece of a line: a segment (`None`: the space between two words), its format,
/// x offset, width, the character offset of its text in [`Line::text`] and the box it was
/// measured by ([`seg_extent`], from its own left end).
struct Item {
    seg: Option<Seg>,
    fmt: usize,
    x: f64,
    w: f64,
    at: usize,
    ext: Option<Bounds2>,
}

#[derive(Default)]
struct Line {
    items: Vec<Item>,
    width: f64,
    /// Tracking owed after the last segment ([`seg_trail`]), added once something follows it.
    trail: f64,
    max_h: f64,
    text: String,
    /// Running character count of `text`, kept incrementally so appending a segment need not
    /// rescan the whole accumulated line (which is multiplicative on a long line) (CWE-407).
    chars: usize,
    /// Index of the paragraph the line belongs to.
    para: usize,
    /// What the line draws, from its start ([`seg_extent`] of its words): the line is justified
    /// by it, as AutoCAD justifies MTEXT lines by their drawn extent rather than their advances.
    ext: Option<Bounds2>,
    /// The line holds spaces formatted unlike both neighbouring words ([`lone_spaces`]): AutoCAD
    /// justifies it by its drawing's width but draws it from its start, without dropping the
    /// first character's side bearing. (A line starting with spaces is justified from its start
    /// to the end of its drawing instead: `ext` then reaches back to 0.)
    keep_start: bool,
}

impl Line {
    /// The span the line is justified by: what it draws (from its start, for a line that keeps
    /// it), its advances when it draws nothing.
    fn span(&self) -> (f64, f64) {
        match self.ext {
            Some(b) if self.keep_start => (0.0, b.width()),
            Some(b) => (b.min.x, b.max.x),
            None => (0.0, self.width),
        }
    }

    /// Put the items in display order for right-to-left text: the Unicode Bidirectional
    /// Algorithm over the line's text (paragraph direction `base`), pieces reordered by the level
    /// of their first character, x offsets recomputed. Lines without right-to-left text are
    /// left as they are. The line's drawing ([`Line::ext`]) follows the pieces in display order,
    /// each by the box it was measured by in logical order (nothing is measured again): its
    /// height stays, its left and right ends follow the pieces.
    fn reorder_bidi(&mut self, base: Option<bool>) {
        if !crate::bidi::has_rtl(&self.text) {
            return;
        }
        let levels = crate::bidi::char_levels(&self.text, base);
        let item_levels: Vec<u8> = self.items.iter().map(|it| levels.get(it.at).copied().unwrap_or(0)).collect();
        let order = crate::bidi::reorder(&item_levels);
        let mut items: Vec<Option<Item>> = std::mem::take(&mut self.items).into_iter().map(Some).collect();
        let mut x = 0.0;
        for i in order {
            if let Some(mut it) = items.get_mut(i).and_then(Option::take) {
                it.x = x;
                x += it.w;
                self.items.push(it);
            }
        }
        // Reordering moves pieces sideways only: the height measured in logical order stays.
        if let Some(logical) = self.ext {
            // Leading spaces anchor the line where they stand (`ext` reached back to 0 for them).
            let lead = self.items.iter().any(|it| it.at == 0 && it.seg.is_none());
            let display = self.items.iter().fold(None, |ext, it| {
                let drawn = match &it.seg {
                    Some(_) => it.ext.map(|b| shifted(b, it.x)),
                    None if lead && it.at == 0 => Some(Bounds2::new(Vec2::new(it.x, 0.0), Vec2::new(it.x + it.w, 0.0))),
                    None => None,
                };
                union(ext, drawn)
            });
            self.ext = Some(display.map_or(logical, |d| Bounds2::new(Vec2::new(d.min.x, logical.min.y), Vec2::new(d.max.x, logical.max.y))));
        }
    }
}

/// Lay out MTEXT with the stroke font. `attach` 1..=9 (TL, TC, TR, ML, MC, MR, BL, BC, BR).
pub fn layout_mtext(contents: &str, insert: Vec2, height: f64, width: f64, attach: u8, rotation: f64, line_spacing: f64) -> MTextLayout {
    layout_mtext_with(contents, &MTextParams { insert, height, width, attach, rotation, line_spacing, ..MTextParams::new(insert, height) })
}

/// The lines of MTEXT without paragraph codes: words wrap at spaces to `width` (0: no wrapping),
/// and a word too wide for a line of its own wraps between its Thai words.
fn plain_lines(atoms: &[Atom], fmts: &[Fmt], base: &Fmt, width: f64, measure: &Measure) -> Vec<Line> {
    let fmt = |index: usize| fmts.get(index).unwrap_or(base);
    let mut lines = Vec::new();
    let mut line = Line::default();
    // Spaces since the last word, each with its format.
    let mut pending: Vec<usize> = Vec::new();
    // At the start of a paragraph, where AutoCAD keeps leading spaces (a wrapped line drops them).
    let mut para_start = true;
    // Format of the last segment placed on the current line.
    let mut prev_word_fmt: Option<usize> = None;
    let mut last_fmt = 0usize;
    let mut paragraph = 0usize;
    let finish = |lines: &mut Vec<Line>, line: &mut Line, format: &Fmt, paragraph: usize| {
        if line.items.is_empty() {
            line.max_h = format.height;
        }
        line.para = paragraph;
        lines.push(std::mem::take(line));
    };
    // Something follows the last segment on the line: its tracking now counts.
    let settle = |line: &mut Line| {
        if let Some(last) = line.items.last_mut() {
            last.w += line.trail;
            line.width += line.trail;
        }
        line.trail = 0.0;
    };

    for atom in atoms {
        match atom {
            Atom::Space(format) => {
                if !line.items.is_empty() || para_start {
                    pending.push(*format);
                }
                last_fmt = *format;
            }
            Atom::Para(format) => {
                pending.clear();
                finish(&mut lines, &mut line, fmt(*format), paragraph);
                paragraph += 1;
                para_start = true;
                last_fmt = *format;
            }
            Atom::Word(word) => {
                let word_width = |segments: &[(Seg, usize)]| -> f64 { run_width(segments, fmt) };
                // Wider than the column: Thai breaks between its words (see `split_thai`).
                let split;
                let pieces = if width > 0.0 && word_width(word) > width + 1e-9 {
                    split = split_thai(word.clone());
                    split.as_slice()
                } else {
                    std::slice::from_ref(word)
                };
                for segments in pieces {
                    let word_width = word_width(segments);
                    let (word_ext, seg_exts) = word_extents(segments, fmt, measure);
                    let before = line.items.iter().rev().find_map(|item| item.seg.as_ref());
                    let space_width = spaces_width(&pending, fmt, before, segments);
                    // Leading spaces count as the line's first word: AutoCAD wraps a word that
                    // doesn't fit after them and leaves the spaces on a line of their own.
                    if width > 0.0
                        && (!line.items.is_empty() || !pending.is_empty())
                        && overflows(line.width + line.trail + space_width + room_needed(word_ext, word_width), width)
                    {
                        finish(&mut lines, &mut line, fmt(last_fmt), paragraph);
                        pending.clear();
                    }
                    settle(&mut line);
                    // A line is justified by its drawing (its first character's side bearing
                    // dropped), unless it starts with spaces or holds spaces formatted unlike
                    // both neighbouring words: then AutoCAD justifies it from its start.
                    let lone = !line.items.is_empty()
                        && prev_word_fmt.zip(segments.first()).is_some_and(|(before, (_, after))| lone_spaces(&pending, before, *after, fmt));
                    if line.items.is_empty() && !pending.is_empty() {
                        line.ext = union(line.ext, Some(Bounds2::new(Vec2::ZERO, Vec2::ZERO)));
                    } else if lone {
                        line.keep_start = true;
                    }
                    if let Some(&format) = pending.first() {
                        let at = line.chars;
                        line.items.push(Item { seg: None, fmt: format, x: line.width, w: space_width, at, ext: None });
                        line.text.push_str(&" ".repeat(pending.len()));
                        line.chars += pending.len();
                        line.width += space_width;
                    }
                    pending.clear();
                    para_start = false;
                    let start = line.width;
                    line.ext = union(line.ext, word_ext.map(|b| shifted(b, start)));
                    for ((segment, format), ext) in segments.iter().zip(seg_exts) {
                        settle(&mut line);
                        let segment_width = seg_width(segment, fmt(*format));
                        line.trail = seg_trail(segment, fmt(*format));
                        line.max_h = line.max_h.max(fmt(*format).height);
                        let at = line.chars;
                        let plain = seg_plain(segment);
                        line.chars += plain.chars().count();
                        line.text.push_str(&plain);
                        line.items.push(Item { seg: Some(segment.clone()), fmt: *format, x: line.width, w: segment_width, at, ext });
                        line.width += segment_width;
                        last_fmt = *format;
                        prev_word_fmt = Some(*format);
                    }
                }
            }
        }
    }
    finish(&mut lines, &mut line, fmt(last_fmt), paragraph);
    lines
}

/// Lay out MTEXT: inline formatting runs, stacked fractions, paragraphs, word wrap to the
/// column width and the attachment point.
pub fn layout_mtext_with(contents: &str, p: &MTextParams) -> MTextLayout {
    let contents = unescape_codes(contents);
    let contents = contents.as_ref();
    let h = if p.height > 0.0 && p.height.is_finite() { p.height } else { 1.0 };
    let wf = if p.width_factor.is_finite() && p.width_factor > 0.0 { p.width_factor } else { 1.0 };
    let width = if p.width.is_finite() && p.width > 0.0 { p.width } else { 0.0 };
    let rotation = if p.rotation.is_finite() { p.rotation } else { 0.0 };
    let oblique = if p.oblique.is_finite() { p.oblique } else { 0.0 };
    let base = Fmt { font: p.font.clone(), height: h, color: None, under: false, over: false, wf, tracking: 1.0, oblique, valign: 1 };
    if para::needed(contents, p) {
        return para::layout(contents, p, &base);
    }
    let (atoms, fmts) = parse(contents, base.clone());
    let fmt = |i: usize| fmts.get(i).unwrap_or(&base);
    let measure = Measure::new();
    let mut lines = plain_lines(&atoms, &fmts, &base, width, &measure);
    // Right-to-left text: each line in display order, its paragraph's direction from the
    // paragraph's first strong character.
    let mut bases: Vec<Option<bool>> = Vec::new();
    for l in &lines {
        if bases.len() <= l.para {
            bases.resize(l.para + 1, None);
        }
        if let Some(b) = bases.get_mut(l.para)
            && b.is_none()
        {
            *b = crate::bidi::base_rtl(&l.text);
        }
    }
    for l in &mut lines {
        l.reorder_bidi(bases.get(l.para).copied().flatten());
    }
    let ls = sane_line_spacing(p.line_spacing);
    // Baselines below the top of the first line.
    let mut baselines = Vec::with_capacity(lines.len());
    let mut y = 0.0;
    let mut prev_h = h;
    for (i, l) in lines.iter().enumerate() {
        let lh = if l.max_h > 0.0 { l.max_h } else { h };
        y -= if i == 0 {
            first_drop(lh, l.ext)
        } else if p.line_spacing_exact {
            h * 5.0 / 3.0 * ls
        } else {
            line_step(h, prev_h, lh, l.ext) * ls
        };
        prev_h = lh;
        baselines.push(y);
    }
    let block_h = -y + last_descent(lines.last().and_then(|l| l.ext));
    // Without a width the block is as wide as the widest line's drawing, the span each line is
    // justified by: it then starts at, centres on or ends at the insertion point like the lines.
    let block_w = if width > 0.0 {
        width
    } else {
        lines
            .iter()
            .map(|l| {
                let (lo, hi) = l.span();
                hi - lo
            })
            .fold(0.0, f64::max)
    };
    let col = (p.attach.clamp(1, 9) - 1) % 3;
    let row = (p.attach.clamp(1, 9) - 1) / 3;
    let top = match row {
        0 => 0.0,
        1 => block_h / 2.0,
        _ => block_h,
    };
    let insert = p.insert;
    let xf = |q: Vec2| insert + q.rotate(rotation);
    let mut out = MTextLayout { lines: lines.iter().map(|l| l.text.clone()).collect(), ..Default::default() };
    let mut allowance = Allowance::new();
    for (l, base_y) in lines.iter().zip(baselines) {
        // Justified by what the line draws: its ink starts at the insertion point (left), is
        // centred on it, or ends at it (right), as AutoCAD places MTEXT lines.
        let (lo, hi) = l.span();
        let x0 = match col {
            0 => -lo,
            1 => -(lo + hi) / 2.0,
            _ => -hi,
        };
        for it in &l.items {
            let Some(sg) = &it.seg else { continue };
            let fm = fmt(it.fmt);
            if !allowance.left() {
                out.truncated = true;
                continue;
            }
            let mut sh = seg_shape(sg, fm, it.x, &allowance);
            if !allowance.charge(&sh) {
                out.truncated = true;
                continue;
            }
            let off = Vec2::new(x0, top + base_y);
            sh.map(|q| xf(q + off));
            match out.pieces.last_mut() {
                Some(pc) if pc.color == fm.color => pc.shaped.extend(sh),
                _ => out.pieces.push(MTextPiece { color: fm.color, shaped: sh }),
            }
        }
    }
    for pc in &out.pieces {
        out.strokes.extend(pc.shaped.outlines());
    }
    let x0 = match col {
        0 => 0.0,
        1 => -block_w / 2.0,
        _ => -block_w,
    };
    out.bounds = Bounds2::from_points(
        [Vec2::new(x0, top), Vec2::new(x0 + block_w, top), Vec2::new(x0 + block_w, top - block_h), Vec2::new(x0, top - block_h)].map(xf),
    );
    out.column_bounds = vec![out.bounds];
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Incremental character accounting preserves the text of a multi-word line without introducing wrapping.
    #[test]
    fn line_char_offsets_track_incrementally() {
        // A multi-word line lays out correctly even though the per-line character count is now
        // maintained incrementally rather than rescanned per segment (CWE-407, row 20).
        let l = layout_mtext("alpha beta gamma", Vec2::ZERO, 1.0, 0.0, 1, 0.0, 1.0);
        assert_eq!(l.lines.len(), 1, "no wrap width: one line");
        assert_eq!(l.lines[0], "alpha beta gamma");
    }

    /// Measuring words shapes them against one budget per layout; past it a word counts by its
    /// advances and the text height.
    #[test]
    fn a_layout_measures_words_against_one_budget() {
        let f = Fmt { font: TextFont::Stroke, height: 10.0, color: None, under: false, over: false, wf: 1.0, tracking: 1.0, oblique: 0.0, valign: 1 };
        let word = Seg::Text("Ag".to_string());
        let measure = Measure::new();
        let drawn = seg_extent(&word, &f, &measure).expect("the word draws");
        assert!(drawn.min.y < 0.0, "measured by its drawing: the g descends");
        assert!(measure.0.get() < crate::ttf::MAX_SHAPED_POINTS, "and charged");
        measure.0.set(0);
        let advance = seg_extent(&word, &f, &measure).expect("a box");
        assert_eq!((advance.min, advance.max), (Vec2::ZERO, Vec2::new(seg_width(&word, &f), 10.0)));
    }

    /// A right-to-left line keeps the height measured in logical order when it is reordered,
    /// also once the measuring budget has run out.
    #[test]
    fn bidi_reordering_keeps_the_measured_height_past_the_budget() {
        let base =
            Fmt { font: TextFont::Stroke, height: 10.0, color: None, under: false, over: false, wf: 1.0, tracking: 1.0, oblique: 0.0, valign: 1 };
        let (atoms, fmts) = parse("g\u{5d0}", base.clone());
        let measure = Measure::new();
        let mut lines = plain_lines(&atoms, &fmts, &base, 0.0, &measure);
        let logical = lines[0].ext.expect("the line draws");
        assert!(logical.min.y < 0.0, "the g descends");
        measure.0.set(0);
        lines[0].reorder_bidi(Some(true));
        let display = lines[0].ext.expect("still measured");
        assert_eq!((display.min.y, display.max.y), (logical.min.y, logical.max.y));
    }

    /// Reordering keeps each piece's measured drawing: a line measured before the budget ran
    /// out stays justified by its ink, not by its advances.
    #[test]
    fn bidi_reordering_keeps_the_measured_ends_past_the_budget() {
        let base =
            Fmt { font: TextFont::Stroke, height: 10.0, color: None, under: false, over: false, wf: 1.0, tracking: 1.0, oblique: 0.0, valign: 1 };
        let (atoms, fmts) = parse("A\u{200f}", base.clone());
        let measure = Measure::new();
        let mut lines = plain_lines(&atoms, &fmts, &base, 0.0, &measure);
        let logical = lines[0].ext.expect("the line draws");
        assert!(logical.width() < lines[0].width - 1e-9, "measured by its drawing, narrower than its advance");
        measure.0.set(0);
        lines[0].reorder_bidi(Some(true));
        let display = lines[0].ext.expect("still measured");
        assert_eq!((display.min, display.max), (logical.min, logical.max));
    }

    /// `\T` tracking spreads the characters: each one's advance is the factor times its normal
    /// advance, its shape unchanged (#2827). Four equal characters: the last one starts three
    /// tracked advances after the first, so the run is `3 · advance · (factor − 1)` wider.
    #[test]
    fn tracking_multiplies_each_characters_advance() {
        // An H's advance: what a second H adds, with the spacing the font puts between them.
        let advance = crate::text_width(&TextFont::Stroke, "HH", 1.0, 1.0) - crate::text_width(&TextFont::Stroke, "H", 1.0, 1.0);
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
        let normal = width("HHHH");
        for t in [1.55, 0.8, 3.0] {
            let tracked = width(&format!("\\T{t};HHHH"));
            assert!((tracked - normal - 3.0 * advance * (t - 1.0)).abs() < 1e-6, "\\T{t}: {tracked} vs {normal}");
        }
        assert!((width("\\T1.55x;HHHH") - width("\\T1.55;HHHH")).abs() < 1e-9, "x multiplies the normal spacing");
        assert!((width("\\T2;\\T1.5x;HHHH") - width("\\T3;HHHH")).abs() < 1e-9, "x multiplies the current tracking");
        // Only the text after the code, up to the end of its group, is tracked.
        let grouped = width("{\\T2;HH}HH");
        assert!(width("{HH}HH") < grouped && grouped < width("\\T2;HHHH"), "{grouped}");
    }

    /// Tracked text takes more room, so it wraps sooner; spaces between words are tracked too.
    #[test]
    fn tracked_text_wraps_by_its_tracked_width() {
        let one_line = lay("HHH HHH HHH", 0.0).bounds;
        let column = (one_line.max.x - one_line.min.x) * 1.1;
        assert_eq!(lay("HHH HHH HHH", column).lines.len(), 1);
        assert!(lay("\\T2;HHH HHH HHH", column).lines.len() > 1, "twice as wide, it no longer fits");
    }

    /// Tracking spreads every step from one character to the next, also the steps out of a text
    /// segment: from the last letter of a word to the space after it, and across a format change
    /// inside a word. Only the line's last character keeps its own width, so a line is
    /// `(factor − 1) · (width − last character's width)` wider. In both layouts (the paragraph
    /// one runs for `\p` codes).
    #[test]
    fn tracking_spreads_the_steps_between_words_and_across_format_changes() {
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
        // The block is as wide as its drawing, so without one drawn H the steps are left.
        let h = width("H");
        for para in ["", "\\pxi0;"] {
            for text in ["HHH HHH", "HH{\\C1;H}H", "H{\\C1;H} H"] {
                for t in [2.0, 0.8] {
                    let normal = width(&format!("{para}{text}"));
                    let tracked = width(&format!("{para}\\T{t};{text}"));
                    assert!((tracked - normal - (t - 1.0) * (normal - h)).abs() < 1e-6, "{para}{text} \\T{t}: {tracked} vs {normal}");
                }
            }
        }
    }

    /// The box a tracked segment is measured by is the box of what it draws: lines wrap and are
    /// justified by it, and the next segment of the word follows after the tracked step.
    #[test]
    fn tracked_text_is_measured_by_its_drawing() {
        let f = Fmt { font: TextFont::Stroke, height: 10.0, color: None, under: false, over: false, wf: 1.0, tracking: 2.0, oblique: 0.0, valign: 1 };
        let near = |a: Bounds2, b: Bounds2| [(a.min, b.min), (a.max, b.max)].iter().all(|(p, q)| (p.x - q.x).hypot(p.y - q.y) < 1e-9);
        let text = Seg::Text("nAg".to_string());
        let drawn = crate::ink_extent(&seg_shape(&text, &f, 0.0, &Allowance::new())).expect("draws");
        let measured = seg_extent(&text, &f, &Measure::new()).expect("draws");
        assert!(near(drawn, measured), "{drawn:?} vs {measured:?}");
        // A word in two segments: the step out of the first one is tracked.
        let (first, second) = (Seg::Text("nA".to_string()), Seg::Text("g".to_string()));
        let mut drawn = seg_shape(&first, &f, 0.0, &Allowance::new());
        drawn.extend(seg_shape(&second, &f, seg_width(&first, &f) + seg_trail(&first, &f), &Allowance::new()));
        let drawn = crate::ink_extent(&drawn).expect("draws");
        let word = word_extent(&[(first, 0), (second, 0)], |_| &f, &Measure::new()).expect("draws");
        assert!(near(drawn, word), "{drawn:?} vs {word:?}");
    }

    /// The format allows tracking from 0.75 to 4 times: a value outside is held to the nearest end, and
    /// one that isn't a positive number is ignored.
    #[test]
    fn tracking_is_held_to_the_formats_range() {
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
        assert!((width("\\T10;HHHH") - width("\\T4;HHHH")).abs() < 1e-9);
        assert!((width("\\T0.1;HHHH") - width("\\T0.75;HHHH")).abs() < 1e-9);
        for ignored in ["\\T0;HHHH", "\\T-2;HHHH", "\\Tabc;HHHH", "\\TNaN;HHHH"] {
            assert!((width(ignored) - width("HHHH")).abs() < 1e-9, "{ignored}");
        }
    }

    /// Tracking moves letters, not the marks on them: a combining mark stays with its letter, and
    /// right-to-left text, shaped as a whole, keeps its normal spacing.
    #[test]
    fn tracking_keeps_marks_on_their_letters_and_leaves_right_to_left_text() {
        assert_eq!(track_clusters("e\u{301}x\u{200D}y"), ["e\u{301}", "x\u{200D}", "y"]);
        assert_eq!(track_clusters("a"), ["a"]);
        assert!(track_clusters("").is_empty());
        let base =
            Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: 1.0, tracking: 2.0, oblique: 0.0, valign: 1 };
        let hebrew = "\u{5E9}\u{5DC}\u{5D5}\u{5DD}";
        assert!(!tracked(&base, hebrew));
        assert!((text_width_in(&base, hebrew) - text_width(&base.font, hebrew, 1.0, 1.0)).abs() < 1e-12);
        assert!(tracked(&base, "HH"));
    }

    /// Tracking spreads what a reader sees as characters: grapheme clusters, so a joined emoji,
    /// a flag, Thai sara am on its consonant and a Devanagari vowel sign on its letter are each
    /// shaped and moved as one. An invisible format character stays with the one before it.
    #[test]
    fn tracking_keeps_each_grapheme_cluster_whole() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        assert_eq!(track_clusters(&format!("{family}x")), [family, "x"]);
        assert_eq!(track_clusters("\u{1F1EE}\u{1F1F3}a"), ["\u{1F1EE}\u{1F1F3}", "a"]);
        assert_eq!(track_clusters("\u{E01}\u{E48}\u{E33}\u{E02}"), ["\u{E01}\u{E48}\u{E33}", "\u{E02}"]);
        assert_eq!(track_clusters("\u{915}\u{93E}\u{916}"), ["\u{915}\u{93E}", "\u{916}"]);
        assert_eq!(track_clusters("a\u{200B}b\u{200E}"), ["a\u{200B}", "b\u{200E}"]);
    }

    /// Right-to-left words keep their normal spacing under tracking, and so do the spaces next to
    /// them; a left-to-right word on the same line is still spread. In both layouts.
    #[test]
    fn tracking_leaves_the_spaces_beside_right_to_left_words() {
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
        let hebrew = "\u{5E9}\u{5DC}\u{5D5}\u{5DD} \u{5E2}\u{5D5}\u{5DC}\u{5DD}";
        let hhh = crate::text_width(&TextFont::Stroke, "HHH", 1.0, 1.0);
        let h = crate::text_width(&TextFont::Stroke, "H", 1.0, 1.0);
        for para in ["", "\\pxi0;"] {
            for t in [2.0, 0.8] {
                let (normal, tracked) = (width(&format!("{para}{hebrew}")), width(&format!("{para}\\T{t};{hebrew}")));
                assert!((tracked - normal).abs() < 1e-9, "{para}\\T{t}: {tracked} vs {normal}");
                // HHH's steps are spread, the last one into the space too; the space is not.
                let mixed = format!("HHH {hebrew}");
                let (normal, tracked) = (width(&format!("{para}{mixed}")), width(&format!("{para}\\T{t};{mixed}")));
                assert!((tracked - normal - (t - 1.0) * hhh).abs() < 1e-6, "{para}\\T{t} mixed: {tracked} vs {normal}");
                // The space after a Hebrew word isn't spread either; HHH ends the line, so its last
                // H keeps its own width.
                let mixed = format!("{hebrew} HHH");
                let (normal, tracked) = (width(&format!("{para}{mixed}")), width(&format!("{para}\\T{t};{mixed}")));
                assert!((tracked - normal - (t - 1.0) * (hhh - h)).abs() < 1e-6, "{para}\\T{t} after Hebrew: {tracked} vs {normal}");
            }
        }
    }

    /// A tracked segment is shaped a character at a time, each within its own shaping cap: it
    /// stops shaping once it has outgrown what is left of the layout's allowance, so a long
    /// tracked line can't hold many times the allowance before the layout drops it.
    #[test]
    fn a_tracked_segment_stops_shaping_past_the_allowance_left() {
        let f = Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: 1.0, tracking: 2.0, oblique: 0.0, valign: 1 };
        let text = Seg::Text("H".repeat(40));
        let whole = seg_shape(&text, &f, 0.0, &Allowance::new());
        let one = Allowance::cost(&seg_shape(&Seg::Text("H".into()), &f, 0.0, &Allowance::new()));
        assert_eq!(Allowance::cost(&whole), 40 * one, "with room, every character is shaped");
        let budget = Allowance(5 * one);
        let cut = seg_shape(&text, &f, 0.0, &budget);
        assert_eq!(Allowance::cost(&cut), 6 * one, "it stops one character past the budget");
        assert!(!Allowance(5 * one).charge(&cut), "and the layout then drops the segment");
    }

    /// The points of all the segments of one layout are charged against one allowance.
    #[test]
    fn a_layout_shares_one_point_allowance() {
        let big = Shaped { strokes: vec![vec![Vec2::ZERO; crate::ttf::MAX_SHAPED_POINTS / 4 + 1]], ..Default::default() };
        let mut a = Allowance::new();
        assert!(a.left() && a.charge(&big), "the first segment fits");
        assert!(!a.charge(&big), "the second does not, though each alone would");
        assert!(!a.left(), "and nothing is left to shape another");
        assert!(!layout_mtext("plain text", Vec2::ZERO, 1.0, 0.0, 1, 0.0, 1.0).truncated);
    }

    #[test]
    fn strips_formatting() {
        assert_eq!(plain_mtext("{\\fArial|b1;Bold}\\Pline 2"), "Bold\nline 2");
        assert_eq!(plain_mtext("1\\S1/2;\""), "1 1/2\"");
        assert_eq!(plain_mtext("a\\~b\\\\c"), "a b\\c");
        assert_eq!(plain_mtext("\\H2.5x;Big"), "Big");
        assert_eq!(plain_mtext("unterminated \\H2"), "unterminated ");
        assert_eq!(plain_mtext("\\U+0041B \\U+00E8"), "AB è");
        assert_eq!(plain_mtext("\\U+12"), "\\U+12", "a short escape is shown as typed");
    }

    #[test]
    fn unicode_escapes_are_decoded_in_every_parser() {
        // The escape has no `;`, so it must not swallow the rest of the text.
        assert_eq!(plain_mtext("A\\U+00B0 B C;D"), "A\u{b0} B C;D");
        assert_eq!(lay("A\\U+00B0 B C;D", 0.0).lines, vec!["A\u{b0} B C;D"]);
        // The paragraph path (`\p`) and the plain path agree.
        assert_eq!(lay("\\pxql;A\\U+00B0 B C;D", 0.0).lines, vec!["A\u{b0} B C;D"]);
        let scanned = para::Paragraphs::scan("\\U+00B0\\pi1;x\\U+0041 y;z");
        assert!(scanned.formatted());
        // A surrogate pair is one character; a lone surrogate is U+FFFD.
        assert_eq!(plain_mtext("\\U+D83D\\U+DE00!"), "\u{1f600}!");
        assert_eq!(lay("\\U+D83D\\U+DE00!", 0.0).lines, vec!["\u{1f600}!"]);
        assert_eq!(plain_mtext("a\\U+D83Db"), "a\u{fffd}b");
        assert_eq!(plain_mtext("a\\U+DE00b\\U+D83D"), "a\u{fffd}b\u{fffd}");
        // A decoded backslash or brace is text, not markup; an escaped backslash is not an escape.
        assert_eq!(plain_mtext("\\U+005CH2;x"), "\\H2;x");
        assert_eq!(plain_mtext("\\\\U+0041"), "\\U+0041");
        // `\M+n` double-byte characters, decoded like the DXF reader does.
        assert_eq!(plain_mtext("\\M+5BCFE x;y"), "\u{4ef6} x;y");
        // Malformed escapes are shown as typed, backslash included, as AutoCAD 2024 shows them.
        for s in ["a\\U+12 b", "\\U+12x", "a\\U+12;b", "a\\U+123 b", "a\\U+ b", "a\\U+00G1b", "a\\M+ b"] {
            assert_eq!(plain_mtext(s), s);
            assert_eq!(lay(s, 0.0).lines, vec![s]);
            assert_eq!(lay(&format!("\\pxql;{s}"), 0.0).lines, vec![s]);
        }
        // A valid escape takes exactly four digits.
        assert_eq!(plain_mtext("a\\U+12345b"), "a\u{1234}5b");
    }

    #[test]
    fn unknown_code_without_semicolon_keeps_the_text() {
        // An unknown code is shown as typed, as AutoCAD 2024 shows it.
        assert_eq!(plain_mtext("A\\Zbc d"), "A\\Zbc d");
        assert_eq!(lay("A\\Zbc d", 0.0).lines, vec!["A\\Zbc d"]);
        assert_eq!(lay("\\pxql;A\\Zbc d", 0.0).lines, vec!["A\\Zbc d"]);
        // The text after it is read as usual: here a paragraph break.
        assert_eq!(plain_mtext("A\\Z\\Pb"), "A\\Z\nb");
        // A trailing lone backslash is dropped.
        assert_eq!(plain_mtext("A\\"), "A");
        // Codes with an argument still take it up to the `;`, or to the end.
        assert_eq!(plain_mtext("A\\H2;B"), "AB");
        assert_eq!(plain_mtext("A\\H2 B"), "A");
    }

    #[test]
    fn non_finite_oblique_and_line_spacing_are_repaired() {
        let run = |oblique: f64, spacing: f64| {
            let p = MTextParams { oblique, line_spacing: spacing, ..MTextParams::new(Vec2::ZERO, 1.0) };
            layout_mtext_with("AB\\PCD", &p)
        };
        let finite =
            |l: &MTextLayout| l.bounds.min.x.is_finite() && l.bounds.max.x.is_finite() && l.bounds.min.y.is_finite() && l.bounds.max.y.is_finite();
        let reference = run(0.0, 1.0);
        for o in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let l = run(o, 1.0);
            assert!(finite(&l), "oblique {o}");
            assert_eq!(l.bounds, reference.bounds, "oblique {o}");
        }
        for s in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -2.0] {
            let l = run(0.0, s);
            assert!(finite(&l), "spacing {s}");
            assert_eq!(l.bounds, reference.bounds, "spacing {s}");
        }
        // Spacing is clamped to AutoCAD's 0.25..=4 range.
        assert_eq!(run(0.0, 1e9).bounds, run(0.0, 4.0).bounds);
        assert_eq!(run(0.0, 1e-9).bounds, run(0.0, 0.25).bounds);
        assert!(run(0.0, 4.0).bounds.height() > reference.bounds.height());
        // The paragraph layout takes the same path.
        let p = MTextParams { oblique: f64::NAN, line_spacing: f64::NAN, ..MTextParams::new(Vec2::ZERO, 1.0) };
        assert!(finite(&layout_mtext_with("\\pxql;AB\\PCD", &p)));
    }

    #[test]
    fn relative_heights_do_not_run_away() {
        let src = format!("{}A", "\\H999999x;".repeat(60));
        let l = lay(&src, 0.0);
        assert!(l.bounds.height().is_finite() && l.bounds.width().is_finite());
        assert!(l.bounds.height() <= 1e3 * 1.5, "{}", l.bounds.height());
        assert!(l.bounds.height() > 100.0, "the glyph must not vanish: {}", l.bounds.height());
        // Shrinking is bounded too.
        let tiny = lay(&format!("{}A", "\\H0.000001x;".repeat(60)), 0.0);
        assert!(tiny.bounds.height() > 0.0);
    }

    /// The width factor of the last format `parse` derived.
    fn last_wf(contents: &str, base_wf: f64) -> f64 {
        let base =
            Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: base_wf, tracking: 1.0, oblique: 0.0, valign: 1 };
        parse(contents, base).1.last().map_or(f64::NAN, |f| f.wf)
    }

    /// The tracking of the last format `parse` derived.
    fn last_tracking(contents: &str) -> f64 {
        let base =
            Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: 1.0, tracking: 1.0, oblique: 0.0, valign: 1 };
        parse(contents, base).1.last().map_or(f64::NAN, |f| f.tracking)
    }

    /// `\T2x;` multiplies the current tracking, as `\W2x;` does the width factor; the product is
    /// held to the format's 0.75..=4.
    #[test]
    fn tracking_x_is_relative() {
        assert_eq!(last_tracking("\\T2;a"), 2.0, "absolute sets it");
        assert_eq!(last_tracking("\\T2;\\T1.5x;a"), 3.0, "x multiplies the current tracking");
        assert_eq!(last_tracking("\\T1.5X;a"), 1.5, "capital X too, from the normal spacing");
        assert_eq!(last_tracking(&"\\T3x;".repeat(10)), 4.0, "a long chain stays in range");
        assert_eq!(last_tracking("\\T2;\\T0.1x;a"), 0.75);
        assert_eq!(last_tracking("\\Tx;\\T0x;\\T-2x;a"), 1.0, "nothing to read, or not positive: ignored");
    }

    #[test]
    fn width_factor_x_is_relative() {
        assert_eq!(last_wf("\\W2;a", 1.5), 2.0, "absolute sets the factor");
        assert_eq!(last_wf("\\W2x;a", 1.5), 3.0, "x multiplies the current factor");
        assert_eq!(last_wf("\\W2;\\W2x;a", 1.0), 4.0, "relative builds on the last absolute");
        assert_eq!(last_wf("\\W0.5X;a", 1.0), 0.5, "capital X too");
        // Hostile: a long relative chain stays inside the absolute range.
        let chain = "\\W99x;".repeat(50);
        assert_eq!(last_wf(&chain, 1.0), 100.0);
        let down = "\\W0.02x;".repeat(50);
        assert_eq!(last_wf(&down, 1.0), 0.01);
        // Out of range or not a number: ignored.
        assert_eq!(last_wf("\\W1e999x;a", 1.5), 1.5);
        assert_eq!(last_wf("\\WNaNx;a", 1.5), 1.5);
        assert_eq!(last_wf("\\Wx;a", 1.5), 1.5);
    }

    #[test]
    fn wraps_to_width() {
        let l = layout_mtext("the quick brown fox jumps over the lazy dog", Vec2::ZERO, 1.0, 8.0, 1, 0.0, 1.0);
        assert!(l.lines.len() > 2);
        assert!(l.bounds.max.y.abs() < 1e-9);
        assert!((l.bounds.width() - 8.0).abs() < 1e-9);
    }

    #[test]
    fn middle_centre_attach() {
        let l = layout_mtext("AB", Vec2::new(5.0, 5.0), 1.0, 0.0, 5, 0.0, 1.0);
        let c = l.bounds.center();
        assert!((c.x - 5.0).abs() < 1e-9 && (c.y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn stroke_word_space_matches_text() {
        // The words stand as TEXT draws them, and the block without a width spans their drawing
        // (AutoCAD sizes it by the widest line's drawing, not its advances).
        let l = layout_mtext("A B", Vec2::ZERO, 1.0, 0.0, 1, 0.0, 1.0);
        let text = crate::ink_extent(&crate::shape_stroke("A B", 1.0, 1.0, 0.0)).expect("draws");
        let (x0, x1) = l.strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
        assert!((x1 - x0 - text.width()).abs() < 1e-9);
        assert!((l.bounds.width() - text.width()).abs() < 1e-9);
        assert!(l.bounds.min.x.abs() < 1e-9 && x0.abs() < 1e-9);
    }

    fn lay(s: &str, width: f64) -> MTextLayout {
        layout_mtext(s, Vec2::ZERO, 1.0, width, 1, 0.0, 1.0)
    }

    #[test]
    fn indents_are_drawing_units() {
        // An AutoCAD file's `\pi4.8634;` on 4.6652 high text in a 50.2 wide box indents the
        // first line by 4.8634 units.
        let l = layout_mtext("\\pi4.8634;AAA BBB CCC", Vec2::ZERO, 4.6652, 50.2, 1, 0.0, 1.0);
        // The indent is taken in drawing units (4.8634), not scaled by the text height: scaled,
        // only 27.5 of the 50.2 box would remain and every word would wrap onto its own line.
        // At 4.8634 the text still fits on one line: "CCC" is measured by its drawing, which
        // ends inside the remaining 45.34 although its advance would not.
        assert_eq!(l.lines, vec!["AAA BBB CCC"]);
    }

    #[test]
    fn paragraphs_make_lines() {
        let l = lay("one\\Ptwo\\P\\Pfour", 0.0);
        assert_eq!(l.lines, vec!["one", "two", "", "four"]);
        // Four lines: cap height plus three pitches of 5/3.
        assert!((l.bounds.height() - (1.0 + 3.0 * 5.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn absolute_and_relative_height() {
        // The block spans the drawing: "AB" from its first ink to its last, scaled with the height.
        let ink = crate::ink_extent(&crate::shape_stroke("AB", 1.0, 1.0, 0.0)).expect("draws");
        let small = lay("AB", 0.0).bounds.width();
        assert!((small - ink.width()).abs() < 1e-9);
        let abs = lay("\\H2;AB", 0.0);
        assert!((abs.bounds.width() - 2.0 * small).abs() < 1e-6);
        assert!((abs.bounds.height() - 2.0).abs() < 1e-9);
        // "AB" three times as high, then "AB": from the first ink to the end of the second word.
        let rel = lay("{\\H3x;AB}AB", 0.0);
        let want = 3.0 * crate::line_width("AB", 1.0, 1.0) + ink.max.x - 3.0 * ink.min.x;
        assert!((rel.bounds.width() - want).abs() < 1e-6, "{} {want}", rel.bounds.width());
        assert!((rel.bounds.height() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn colour_runs() {
        let l = lay("A{\\C1;B}C", 0.0);
        let cols: Vec<Option<MTextColor>> = l.pieces.iter().map(|p| p.color).collect();
        assert_eq!(cols, vec![None, Some(MTextColor::Aci(1)), None]);
        let l = lay("{\\C256;B}{\\C0;C}{\\C257;D}", 0.0);
        let cols: Vec<Option<MTextColor>> = l.pieces.iter().map(|p| p.color).collect();
        assert_eq!(cols.first(), Some(&Some(MTextColor::Aci(256))), "ByLayer is kept");
        assert!(cols.iter().skip(1).all(Option::is_none), "ByBlock and out of range use the object's colour: {cols:?}");
        let l = lay("\\c16711680;R", 0.0);
        assert_eq!(l.pieces.first().map(|p| p.color), Some(Some(MTextColor::Rgb(0x00FF_0000))));
    }

    #[test]
    fn underline_and_overline() {
        let plain = lay("AB", 0.0).strokes.len();
        let u = lay("\\LAB\\l", 0.0);
        assert_eq!(u.strokes.len(), plain + 1);
        // Top-left attachment: the first baseline is one text height below the insert.
        assert!(u.strokes.iter().any(|s| s.len() == 2 && s.iter().all(|p| (p.y + 1.2).abs() < 1e-9)));
        let o = lay("\\OAB\\o", 0.0);
        assert!(o.strokes.iter().any(|s| s.len() == 2 && s.iter().all(|p| (p.y - 0.2).abs() < 1e-9)));
    }

    #[test]
    fn stacked_fraction_is_small_over_large() {
        let l = lay("\\S1/2;", 0.0);
        assert_eq!(l.lines, vec!["1/2"]);
        // A horizontal bar plus numerator above it and denominator below.
        let bar = l.strokes.iter().find(|s| s.len() == 2 && (s[0].y - s[1].y).abs() < 1e-12 && (s[0].y + 0.55).abs() < 1e-9);
        assert!(bar.is_some());
        let ys: Vec<f64> = l.strokes.iter().flatten().map(|p| p.y).collect();
        let max = ys.iter().copied().fold(f64::MIN, f64::max);
        let min = ys.iter().copied().fold(f64::MAX, f64::min);
        assert!(max > 0.0 && min < -1.0, "{min}..{max}");
        // Narrower than the two digits side by side at full size.
        assert!(l.bounds.width() < crate::line_width("12", 1.0, 1.0));
    }

    #[test]
    fn wrap_respects_runs_and_width() {
        let l = lay("alpha {\\H2x;beta} gamma delta", 6.0);
        assert!(l.lines.len() >= 2);
        let w: f64 = crate::line_width("alpha", 1.0, 1.0);
        assert!(w < 6.0);
        assert_eq!(l.lines.first().map(String::as_str), Some("alpha"));
    }

    #[test]
    fn font_switch_falls_back_to_stroke() {
        let l = lay("{\\fNoSuchFontAnywhere|b1;AB}", 0.0);
        assert!(!l.strokes.is_empty());
        assert!(l.pieces.iter().all(|p| p.shaped.glyphs.is_empty()));
    }

    /// Stroke-font geometry that isn't a missing-glyph box (Latin letters here).
    fn latin_points(l: &MTextLayout) -> Vec<Vec2> {
        l.pieces.iter().flat_map(|p| p.shaped.strokes.iter()).filter(|s| !(s.len() == 5 && s.first() == s.last())).flatten().copied().collect()
    }

    #[test]
    fn rtl_paragraph_lays_words_out_right_to_left() {
        // A Persian paragraph: the first word is rightmost, the Latin word at the end of the
        // sentence is leftmost (without any installed font the Persian letters are boxes).
        let l = lay("سلام دنیا abc", 0.0);
        let xs = latin_points(&l);
        assert!(!xs.is_empty());
        let w = l.bounds.width();
        assert!(xs.iter().all(|p| p.x < w / 2.0), "abc on the left of a right-to-left line");
        assert_eq!(l.lines, vec!["سلام دنیا abc"], "plain text stays in logical order");
        // The same words in a left-to-right paragraph keep abc first.
        let l = lay("abc سلام دنیا", 0.0);
        assert!(latin_points(&l).iter().all(|p| p.x < l.bounds.width() / 2.0));
        assert!((l.bounds.width() - w).abs() < 1e-9, "same width either way");
    }

    #[test]
    fn rtl_wrapping_keeps_the_column_and_attachment() {
        // Top-right attachment, wrapped to a 6-unit column: every line ends at the insertion
        // point's x and nothing leaves the column.
        let text = "قیمت 25 تومان و abc def";
        let l = layout_mtext(text, Vec2::ZERO, 1.0, 6.0, 3, 0.0, 1.0);
        assert!(l.lines.len() >= 2, "{:?}", l.lines);
        assert!(l.bounds.max.x.abs() < 1e-9 && (l.bounds.width() - 6.0).abs() < 1e-9);
        let pts: Vec<Vec2> = l.strokes.iter().flatten().copied().collect();
        // Allow an installed font's overhang (a tenth of the height), so this holds on any machine.
        assert!(pts.iter().all(|p| p.x <= 0.1 && p.x >= -6.0 - 0.1), "inside the column");
        // Centred: the line box is centred on the insertion point.
        let c = layout_mtext(text, Vec2::ZERO, 1.0, 0.0, 2, 0.0, 1.0);
        assert!(c.bounds.center().x.abs() < 1e-9);
    }

    #[test]
    fn hostile_contents_do_not_panic() {
        for s in [
            "\u{202E}{\\C1;سل}ام\\P\u{2067}",
            "\\S\u{05D0}/ب;",
            "\\",
            "\\S",
            "\\S/;",
            "{{{{",
            "}}}}",
            "\\H;",
            "\\H-1;x",
            "\\Hx;",
            "\\C999;a",
            "\\f;",
            "\\W0;a",
            "\\Q90;a",
            "\\P\\P\\P",
        ] {
            let _ = lay(s, 1.0);
        }
        let long = "word ".repeat(5000);
        assert!(lay(&long, 10.0).lines.len() > 100);
        // Thai with stacks, format runs, stray marks and unpaired braces in one word.
        for s in ["ก\\S1/2;ข{\\C1;ภาษา}ไทย\u{0E4C}\u{0E4C}", "{\\H2x;ภาษา}{\\H3x;ไทย}", "\u{0E33}\u{0E49}\\S/;ไทย}}", "ภาษาไทย\tภาษาไทย"]
        {
            let _ = lay(s, 0.5);
            let _ = lay(&format!("\\pi1,l2,t3;{s}"), 0.5);
        }
        // Too long to look up: one unbreakable word, like a long Latin word.
        assert_eq!(lay(&"ภาษาไทย".repeat(20_000), 3.0).lines.len(), 1);
    }

    /// Thai writes no spaces between words: a long line wraps between words, in the plain and the
    /// paragraph layout, without fonts installed (the line breaks don't depend on glyph widths).
    #[test]
    fn thai_wraps_between_words() {
        let text = "เหล็กกล่องขนาดมาตรฐานสำหรับโครงหลังคาเมทัลชีทแผ่นเรียบสีขาว";
        let one = lay(text, 0.0);
        assert_eq!(one.lines, vec![text]);
        let wide = one.bounds.width();
        for contents in [text.to_string(), format!("\\pi0,l0;{text}"), format!("{{\\C1;เหล็กกล่อง}}{}", text.trim_start_matches("เหล็กกล่อง"))]
        {
            let l = lay(&contents, wide / 3.0);
            assert!(l.lines.len() >= 3, "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.concat(), text, "nothing lost or added: {:?}", l.lines);
            for line in &l.lines {
                let first = line.chars().next().unwrap_or(' ');
                assert!(!crate::bidi::is_mark(first) && !matches!(first, 'ะ' | 'า' | 'ำ'), "{line}");
                assert!(!line.ends_with(['เ', 'แ', 'โ', 'ใ', 'ไ']), "{line}");
            }
        }
        // The pieces sit side by side with nothing between them: drawn with a Thai font they are
        // as wide as the word laid out in one piece (up to kerning).
        let pieces = split_thai(vec![(Seg::Text(text.to_string()), 0)]);
        if one.pieces.iter().any(|p| !p.shaped.glyphs.is_empty()) {
            let base =
                Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: 1.0, tracking: 1.0, oblique: 0.0, valign: 1 };
            let sum: f64 = pieces.iter().flatten().map(|(seg, _)| seg_width(seg, &base)).sum();
            assert!((sum - wide).abs() < 0.01 * wide, "{sum} {wide}");
        }
        assert!(pieces.len() > 3);
        // Latin and other words stay whole; stacks keep their place.
        assert_eq!(split_thai(vec![(Seg::Text("hello".into()), 0)]).len(), 1);
        let mixed = split_thai(vec![(Seg::Text("ภาษา".into()), 0), (Seg::Stack("1".into(), "2".into(), '/'), 0), (Seg::Text("ภาษาไทย".into()), 1)]);
        let flat: Vec<String> = mixed.iter().map(|p| p.iter().map(|(s, _)| seg_plain(s)).collect()).collect();
        assert_eq!(flat, ["ภาษา1/2ภาษา", "ไทย"]);
    }

    /// A Thai run that would fit a line at the left indent but not after a first-line indent or a
    /// leading tab still breaks between its words instead of running out of the column. The indent
    /// is well over the slack: with no Thai font the stroke font's pieces are narrower than the run
    /// (each loses its trailing letter gap).
    #[test]
    fn thai_wraps_after_first_line_indent_and_tab() {
        let text = "เหล็กกล่องขนาดมาตรฐานสำหรับโครงหลังคา";
        let wide = lay(text, 0.0).bounds.width();
        for contents in [format!("\\pi4,l0;{text}"), format!("\\pxt4;\t{text}")] {
            let l = lay(&contents, wide + 1.0);
            assert!(l.lines.len() >= 2, "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.concat().trim_start(), text, "{contents}: {:?}", l.lines);
        }
    }

    /// Text that fits at its spaces keeps those line breaks: a note from the sample drawing
    /// (frame, box section 50x50 mm, painted white) at every column width from one word up never
    /// breaks inside ทาสีขาว or any other spaced word, in the plain and the paragraph layout.
    #[test]
    fn spaced_thai_keeps_its_space_breaks() {
        let text = "โครงแนวนอน เหล็กกล่อง ขนาด 50x50 mm. ทาสีขาว";
        let words: Vec<&str> = text.split(' ').collect();
        let widest = words.iter().map(|w| lay(w, 0.0).bounds.width()).fold(0.0, f64::max);
        let full = lay(text, 0.0).bounds.width();
        let mut width = widest * 1.001;
        while width < full * 1.05 {
            for contents in [text.to_string(), format!("\\pxql;\\A1;{text}")] {
                let l = lay(&contents, width);
                assert_eq!(l.lines.join(" "), text, "{width}: {:?}", l.lines);
                assert!(l.lines.iter().flat_map(|line| line.split(' ')).all(|w| words.contains(&w)), "{width}: {:?}", l.lines);
            }
            width *= 1.05;
        }
        // After a Latin word, a Thai run too long for any line breaks between its words, filling
        // the line it starts on.
        let long = "เหล็กกล่องขนาดมาตรฐานสำหรับโครงหลังคา";
        let l = lay(&format!("abc {long}"), lay(long, 0.0).bounds.width() / 2.0);
        assert!(l.lines.len() >= 3 && l.lines.first().is_some_and(|f| f.starts_with("abc ") && f.len() > 4), "{:?}", l.lines);
        assert_eq!(l.lines.concat(), format!("abc {long}"));
    }
}
