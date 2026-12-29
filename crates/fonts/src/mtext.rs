//! MTEXT: inline-format parsing, word wrap and attachment.

use cadcraft_geom::{Bounds2, Vec2};

use crate::{Shaped, TextFont, shape_line, text_width};

pub(crate) mod para;

pub use cadcraft_geom::plain_mtext;

/// A colour set inline with `\C` (ACI) or `\c` (true colour, here as 0xRRGGBB; see [`swap_red_blue`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MTextColor {
    /// 1..=255, or 256 for ByLayer (`\C256;`): the layer's colour, whatever the object's own.
    Aci(u16),
    Rgb(u32),
}

/// Turns the number of a `\c` code into 0xRRGGBB, and back. The code has blue in the high byte and
/// red in the low one, the other way round from DXF group 420: `\c255;` is red.
pub fn swap_red_blue(v: u32) -> u32 {
    (v << 8).swap_bytes()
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
    /// Break a word too wide for a line of its own between its characters, so it stays inside
    /// `width` (table cells). Off: such a word keeps its own line and runs past `width`.
    pub break_long_words: bool,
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
            break_long_words: false,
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
    /// Plain text of each laid-out line, with every space typed before its words.
    pub lines: Vec<String>,
    /// Where each of `lines` starts, on its baseline, in world coordinates.
    pub line_starts: Vec<Vec2>,
    /// Whether the geometry stops short: the layout reached its allowance of retained points
    /// ([`Allowance`]) and the segments after that are not drawn. Always `false` for
    /// [`layout_mtext_rows`], which keeps no geometry.
    pub truncated: bool,
    /// Whether the contents went past the words one layout reads ([`MAX_ATOMS`]): the text after
    /// that is not in `lines`.
    pub cut_off: bool,
}

/// The points all the segments of one layout may keep together, each counted for both copies the
/// layout holds: the allowance one shaped line has (`MAX_SHAPED_POINTS`), so a short repeated detailed glyph over many segments cannot multiply it.
pub(crate) struct Allowance(usize);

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
/// of the contents is dropped from the layout, which says so in [`MTextLayout::cut_off`].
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

/// `\fArial|b1|i0|c0|p34;` → the font, trying a bold/italic face first. `\Ftxt.shx,bigfont.shx;`
/// names a big font after the SHX one.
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
    // A comma can also be part of a font's own name: of an installed font, or of an SHX file (whose folder isn't).
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let whole = || crate::ttf::find(name).is_some() || (file.contains(',') && crate::shx::find(file).is_some());
    Some(styled_face(name, bold, italic).unwrap_or_else(|| match name.split_once(',') {
        Some((main, big)) if !whole() => TextFont::resolve_style(main, big, false),
        _ => TextFont::resolve(name),
    }))
}

/// The bold or italic face of the font `name` (a family, or a file with or without its extension), when it is
/// installed as one of its own.
pub fn styled_face(name: &str, bold: bool, italic: bool) -> Option<TextFont> {
    let style = match (bold, italic) {
        (true, true) => "bold italic",
        (true, false) => "bold",
        (false, true) => "italic",
        (false, false) => return None,
    };
    let name = name.trim();
    let name = match name.rsplit_once('.') {
        Some((stem, kind)) if ["ttf", "otf", "ttc", "otc"].iter().any(|k| kind.eq_ignore_ascii_case(k)) => stem,
        _ => name,
    };
    [format!("{name} {style}"), format!("{name}-{}", style.replace(' ', "")), format!("{name}{}", if bold { "bd" } else { "i" })]
        .iter()
        .find_map(|name| crate::ttf::find(name))
        .map(TextFont::Outline)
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
                    derive(&mut fmts, &mut cur, &|f| f.color = Some(MTextColor::Rgb(swap_red_blue(v))));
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

/// `pieces` (of one word) with each piece wider than its line broken between its characters, for
/// [`MTextParams::break_long_words`]: every new piece holds as much as fits in `room` (on the
/// line the word starts) or `rest` (on the lines after), measured slice by slice in its own
/// format, and at least one character with its marks or one stacked fraction, so even a column
/// narrower than one character moves on. A piece is never only toggles or other zero-width text.
/// Segments keep their formats and order, and a line's share of a format run stays one segment,
/// so it shapes as before.
///
/// `budget` caps the extra pieces of a whole layout, as `MAX_ATOMS` caps its words: once it is
/// spent, the rest of a word stays whole and may run over.
///
/// Also returns the indices, ascending, of the pieces that start after a cut made here: each
/// starts a line, since pieces measured apart are narrower than together and would re-pack. A
/// cut before the first piece (0) leaves the line the word starts on: nothing fits in `room`.
fn break_wide(
    pieces: Vec<Vec<(Seg, usize)>>,
    room: f64,
    rest: f64,
    fmts: &[Fmt],
    base: &Fmt,
    budget: &mut usize,
) -> (Vec<Vec<(Seg, usize)>>, Vec<usize>) {
    let fmt = |index: usize| fmts.get(index).unwrap_or(base);
    let mut b = Breaker {
        out: Vec::with_capacity(pieces.len()),
        cuts: Vec::new(),
        piece: Vec::new(),
        zero_tail: None,
        used: 0.0,
        trail: 0.0,
        room,
        rest,
        budget,
    };
    for word in pieces {
        if run_width(&word, fmt) <= b.room + 1e-9 {
            b.out.push(word);
            b.room = rest;
            continue;
        }
        let mut next = None;
        let breaks: Vec<_> = word
            .iter()
            .rev()
            .map(|(segment, format)| {
                let Seg::Text(t) = segment else {
                    next = None;
                    return None;
                };
                let f = fmt(*format);
                let mut breaks = line_ends(t);
                breaks.joined_after = match (breaks.last, next) {
                    (Some(last), Some((first, width))) if !crate::linebreak::cluster_boundary(last, first) => Some(width),
                    _ => None,
                };
                // Reserve the rest of a cluster before deciding whether its first segment fits.
                if let Some(first) = breaks.first {
                    let end = breaks.ends.first().map_or(t.len(), |&(end, ..)| end);
                    let width = if end == t.len() {
                        seg_width(segment, f) + breaks.joined_after.map_or(0.0, |width| seg_trail(segment, f) + width)
                    } else {
                        text_width_in(f, t.get(..end).unwrap_or_default())
                    };
                    next = Some((first, width));
                } else if let Some((_, width)) = &mut next {
                    *width += seg_width(segment, f) + seg_trail(segment, f);
                }
                Some(breaks)
            })
            .collect();

        let mut joined_before = false;
        for ((segment, format), breaks) in word.into_iter().zip(breaks.into_iter().rev()) {
            let f = fmt(format);
            match (segment, breaks) {
                (Seg::Text(t), Some(breaks)) => {
                    b.text(&t, format, f, &breaks, joined_before);
                    if breaks.first.is_some() {
                        joined_before = breaks.joined_after.is_some();
                    }
                }
                (stack, _) => {
                    joined_before = false;
                    let w = seg_width(&stack, f);
                    if b.used + b.trail + w > b.room + 1e-9 {
                        b.flush(w);
                    }
                    b.push(stack, format, w, f, false);
                }
            }
        }
        if !b.piece.is_empty() {
            b.out.push(std::mem::take(&mut b.piece));
            (b.used, b.trail, b.room, b.zero_tail) = (0.0, 0.0, rest, None);
        }
    }
    (b.out, b.cuts)
}

/// A word being broken into pieces by [`break_wide`].
struct Breaker<'a> {
    out: Vec<Vec<(Seg, usize)>>,
    /// Indices in `out` of the pieces that start after a cut.
    cuts: Vec<usize>,
    piece: Vec<(Seg, usize)>,
    zero_tail: Option<usize>,
    /// Width of `piece`.
    used: f64,
    /// Tracking after the last segment of `piece`, which counts once another segment follows.
    trail: f64,
    /// Room on the current line, then on each line after a cut.
    room: f64,
    rest: f64,
    budget: &'a mut usize,
}

impl Breaker<'_> {
    /// End the piece so the rest of the word starts a line; false (nothing done) when the piece
    /// has no width or the budget is spent. A piece with no width leaves the word's first line
    /// only when that line is narrower than the rest and the `next` width fits a line after it.
    fn flush(&mut self, next: f64) -> bool {
        let leave = self.room < self.rest && next <= self.rest + 1e-9;
        if *self.budget == 0 || (self.used <= 0.0 && !leave) {
            return false;
        }
        *self.budget -= 1;
        if self.used > 0.0 {
            // The trailing runs have no advance on their own. Leaving them on this line would
            // count tracking after its last visible character.
            let tail = self.zero_tail.take().map_or_else(Vec::new, |at| self.piece.split_off(at));
            self.out.push(std::mem::replace(&mut self.piece, tail));
        }
        self.cuts.push(self.out.len());
        (self.used, self.trail, self.room) = (0.0, 0.0, self.rest);
        true
    }

    fn push(&mut self, segment: Seg, format: usize, width: f64, f: &Fmt, can_carry: bool) {
        let trail = seg_trail(&segment, f);
        if can_carry && width == 0.0 && trail == 0.0 && self.used > 0.0 {
            if self.trail != 0.0 || matches!(&segment, Seg::Text(t) if tracked(f, t)) {
                self.zero_tail.get_or_insert(self.piece.len());
            }
        } else {
            self.zero_tail = None;
        }
        self.used += self.trail + width;
        self.trail = trail;
        self.piece.push((segment, format));
    }

    /// Add text `t` in format `f`, one slice per line, each measured as a whole. Each slice is
    /// decoded on its own, so a slice starting inside an underlined or overlined run
    /// opens with that run's toggles.
    fn text(&mut self, t: &str, format: usize, f: &Fmt, breaks: &TextBreaks, joined_before: bool) {
        let TextBreaks { ends, joined_after, .. } = breaks;
        // Units before the zero-width run that ends `t` (measured from the back, stopping at the
        // first unit with width), which no slice leaves on a line alone. Each unit is measured on
        // its own, so a long zero-width run costs linear time, not one measure per suffix.
        let zero = |s: &str| text_width_in(f, s) <= 0.0;
        let tail = if joined_after.is_some() {
            ends.len()
        } else {
            ends.len() - ends.windows(2).rev().take_while(|w| matches!(w, [(a, ..), (b, ..)] if t.get(*a..*b).is_some_and(zero))).count()
        };
        let (mut done, mut start, mut under, mut over) = (0usize, 0usize, false, false);
        while let Some(rest) = ends.get(done..).filter(|rest| !rest.is_empty()) {
            let can_flush = !joined_before || start != 0;
            let reopen = match (under, over) {
                (true, true) => "%%u%%o",
                (true, false) => "%%u",
                (false, true) => "%%o",
                (false, false) => "",
            };
            let measure_slice = |s| {
                if reopen.is_empty() { text_width_in(f, s) } else { text_width_in(f, &format!("{reopen}{s}")) }
            };
            let measure = |k: usize| {
                let Some(s) = rest.get(k.saturating_sub(1)).and_then(|&(end, ..)| t.get(start..end)) else { return f64::INFINITY };
                let width = measure_slice(s);
                match joined_after {
                    Some(next) if k == rest.len() => width + seg_trail(&Seg::Text(s.to_owned()), f) + next,
                    _ => width,
                }
            };
            let (fit, width) = if *self.budget == 0 {
                (rest.len(), measure(rest.len()))
            } else {
                match longest_fit(rest.len(), self.room - self.used - self.trail, measure) {
                    (0, _) if can_flush && self.flush(measure(1)) => continue,
                    (0, _) => (1, measure(1)),
                    found => found,
                }
            };
            let (fit, width) = if fit < rest.len() && done + fit >= tail { (rest.len(), measure(rest.len())) } else { (fit, width) };
            // Keeping a zero-width prefix on this line would count a tracking step after its
            // last visible character. Retry on the next line with the text that follows it.
            if fit < rest.len() && width == 0.0 && can_flush && self.used > 0.0 && (self.trail != 0.0 || self.zero_tail.is_some()) {
                let first = rest.first().and_then(|&(end, ..)| t.get(start..end)).unwrap_or_default();
                if !crate::decode_controls(first).first().is_some_and(|&(c, ..)| crate::bidi::is_mark(c)) && self.flush(0.0) {
                    continue;
                }
            }
            let Some(&(end, end_under, end_over)) = rest.get(fit.saturating_sub(1)) else { break };
            done += fit;
            // A piece with no width yet can't end a line: it goes on with the next slice, in one segment.
            if done < ends.len() && self.used + self.trail + width <= 0.0 {
                continue;
            }
            let slice = t.get(start..end).unwrap_or_default();
            // A mark can extend a carried run, but starting at one would detach it from its base.
            let joins = joined_before || breaks.first.is_some_and(crate::bidi::is_mark);
            let can_carry = start == 0 && width == 0.0 && if joins { self.zero_tail.is_some() } else { done == ends.len() };
            let width = if done == ends.len() && joined_after.is_some() { measure_slice(slice) } else { width };
            self.push(Seg::Text(format!("{reopen}{slice}")), format, width, f, can_carry);
            (start, under, over) = (end, end_under, end_over);
            if done < ends.len() {
                self.flush(0.0);
            }
        }
    }
}

/// Where one text segment of a word may end a line, from [`line_ends`].
struct TextBreaks {
    ends: Vec<(usize, bool, bool)>,
    /// First and last drawn characters, past toggles, with codes decoded.
    first: Option<char>,
    last: Option<char>,
    /// When the last character joins the next segment's first (one cluster across a format
    /// change), the width the rest of that cluster needs on this line.
    joined_after: Option<f64>,
}

/// Byte offsets in `t` where a line may end inside a word: after each character with its marks
/// (and a Thai following vowel), never inside a `%%` code such as `%%d` or `%%nnn`, which draws as
/// one character: codes are read as [`crate::decode_controls`] reads them, so each slice decodes
/// to its share of the word. A `\U+XXXX` escape is one character too. The last is `t.len()`.
/// Each offset comes with whether underline and overline are on there, after the `%%u` and `%%o`
/// toggles before it. A toggle has no width, so it is never a line of its own: no line ends right
/// after one, nor right before toggles that end `t`.
fn line_ends(t: &str) -> TextBreaks {
    let chars: Vec<char> = t.chars().collect();
    let mut ends: Vec<(usize, bool, bool)> = Vec::new();
    let (mut under, mut over) = (false, false);
    // Byte offset where the run of toggles just read starts.
    let mut toggles_from = None;
    // `i` in characters and `at` in bytes.
    let (mut i, mut at) = (0, 0);
    let token_len = |i: usize| if crate::unicode_escape(&chars, i).is_some() { 7 } else { crate::percent_code_len(&chars, i).unwrap_or(1) };
    let is_toggle = |i: usize| token_len(i) == 3 && matches!(chars.get(i + 2), Some('u' | 'U' | 'o' | 'O'));
    // The character drawn at or after `i`, past any toggles, with a code decoded: a coded mark
    // stays with its base as a literal one does, across a toggle too.
    let drawn = |mut i: usize| {
        while is_toggle(i) {
            i += 3;
        }
        if !matches!(chars.get(i), Some('%' | '\\')) {
            return chars.get(i).copied();
        }
        let token: String = chars.get(i..i + token_len(i)).unwrap_or_default().iter().collect();
        crate::decode_controls(&token).first().map(|c| c.0)
    };
    let (mut first, mut last) = (None, None);
    while i < chars.len() {
        let len = token_len(i);
        let toggle = is_toggle(i);
        let c = if toggle { None } else { drawn(i) };
        first = first.or(c);
        last = c.or(last);
        if len == 3 {
            match chars.get(i + 2).map(char::to_ascii_lowercase) {
                Some('u') => under = !under,
                Some('o') => over = !over,
                _ => {}
            }
        }
        toggles_from = if toggle { toggles_from.or(Some(at)) } else { None };
        at += chars.get(i..i + len).unwrap_or_default().iter().map(|c| c.len_utf8()).sum::<usize>();
        i += len;
        match (c, chars.get(i)) {
            (_, None) => {
                ends.pop_if(|&mut (end, ..)| Some(end) == toggles_from);
                ends.push((t.len(), under, over));
            }
            _ if toggle => {}
            (Some(c), Some(_)) if drawn(i).is_none_or(|next| crate::linebreak::cluster_boundary(c, next)) => ends.push((at, under, over)),
            _ => {}
        }
    }
    TextBreaks { ends, first, last, joined_after: None }
}

/// The most of `n` units whose run fits `avail` (`width(k)`: the width of the first `k`), with
/// that width; (0, 0) when not even one fits. A run with no width always fits. Doubles `k`, then
/// bisects: O(log n) measures, none of more than twice the units that fit, so breaking a word
/// costs O(k log k) per line of k units, never a re-measure of the rest of the word.
fn longest_fit(n: usize, avail: f64, width: impl Fn(usize) -> f64) -> (usize, f64) {
    let avail = avail.max(0.0);
    let (mut ok, mut ok_width, mut over) = (0usize, 0.0, n + 1);
    let mut k = 1usize;
    while k <= n {
        let w = width(k);
        if w > avail + 1e-9 {
            over = k;
            break;
        }
        (ok, ok_width) = (k, w);
        k = if k == n { n + 1 } else { (k * 2).min(n) };
    }
    while over - ok > 1 {
        let mid = ok + (over - ok) / 2;
        let w = width(mid);
        if w > avail + 1e-9 {
            over = mid;
        } else {
            (ok, ok_width) = (mid, w);
        }
    }
    (ok, ok_width)
}

/// Whether `t` is spread by `f`'s tracking. Right-to-left text is shaped as a whole, so it keeps
/// its normal spacing.
fn tracked(f: &Fmt, t: &str) -> bool {
    (f.tracking - 1.0).abs() > 1e-9 && !decoded_rtl(t)
}

/// Whether `t` holds right-to-left text once its `%%` codes and `\U+XXXX` escapes are read: the
/// characters tracking spreads are the decoded ones, not the spelling of the codes.
fn decoded_rtl(t: &str) -> bool {
    crate::bidi::has_rtl(t) || (t.contains(['%', '\\']) && crate::decode_controls(t).iter().any(|&(c, ..)| crate::bidi::is_rtl(c)))
}

/// Whether `seg` is text that decodes to no character (`%%u` alone, say): it draws nothing, so
/// it neither ends a word's tracking nor settles the tracking owed before it.
fn decodes_empty(seg: &Seg) -> bool {
    matches!(seg, Seg::Text(t) if t.contains('%') && crate::decode_controls(t).is_empty())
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

/// Text spread by tracking: its `%%` codes read before it is cut into clusters, since a cluster on
/// its own is too short to hold one.
pub(crate) struct Tracked {
    /// The characters `t` stands for.
    pub(crate) text: String,
    /// For each character of `text`: its byte offset, and whether `%%u` / `%%o` under- or overline it.
    rules: Vec<(usize, bool, bool)>,
}

impl Tracked {
    pub(crate) fn new(t: &str) -> Self {
        let mut out = Tracked { text: String::with_capacity(t.len()), rules: Vec::new() };
        for (c, under, over) in crate::decode_controls(t) {
            out.rules.push((out.text.len(), under, over));
            out.text.push(c);
        }
        out
    }

    pub(crate) fn clusters(&self) -> Vec<&str> {
        track_clusters(&self.text)
    }

    /// Whether any character at the bytes `from..to` (a cluster) is underlined, and whether any is
    /// overlined: a toggle typed inside a cluster rules the whole of it.
    pub(crate) fn rules_in(&self, from: usize, to: usize) -> (bool, bool) {
        let i = self.rules.partition_point(|&(start, ..)| start < from);
        self.rules.iter().skip(i).take_while(|&&(start, ..)| start < to).fold((false, false), |(u, o), &(_, under, over)| (u || under, o || over))
    }
}

/// Each cluster's normal advance in `f`: what it adds to the width of the text when followed by
/// the next one, so the spacing a font puts between characters (and any kerning) counts. The
/// last cluster adds its own width. Linear in the clusters: two widths are measured per cluster.
fn track_advances(f: &Fmt, clusters: &[&str]) -> Vec<f64> {
    advances(&f.font, f.height, f.wf, clusters)
}

/// [`track_advances`] in `font` at this height and width factor.
pub(crate) fn advances(font: &TextFont, height: f64, width_factor: f64, clusters: &[&str]) -> Vec<f64> {
    let width = |s: &str| text_width(font, s, height, width_factor);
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
    let advances = track_advances(f, &Tracked::new(t).clusters());
    match advances.split_last() {
        Some((last, steps)) => steps.iter().sum::<f64>() * f.tracking + last,
        None => 0.0,
    }
}

/// Whether `seg` is right-to-left text, which tracking leaves as it is (see [`tracked`]).
fn seg_rtl(seg: &Seg) -> bool {
    matches!(seg, Seg::Text(t) if decoded_rtl(t))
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
        Seg::Text(t) if tracked(f, t) => {
            Tracked::new(t).clusters().last().map_or(0.0, |c| text_width(&f.font, c, f.height, f.wf) * (f.tracking - 1.0))
        }
        _ => 0.0,
    }
}

/// The width of a word's segments set one after the other, each in its format: the tracking after
/// every segment but the last one that draws something counts (a segment that decodes to no
/// character, see [`decodes_empty`], has nothing after it to track).
fn run_width<'f>(segments: &[(Seg, usize)], fmt: impl Fn(usize) -> &'f Fmt) -> f64 {
    let widths: f64 = segments.iter().map(|(segment, format)| seg_width(segment, fmt(*format))).sum();
    let trails: f64 =
        segments.iter().filter(|(segment, _)| !decodes_empty(segment)).rev().skip(1).map(|(segment, format)| seg_trail(segment, fmt(*format))).sum();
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
            let text = Tracked::new(text);
            let clusters = text.clusters();
            let mut spans = Vec::with_capacity(clusters.len());
            let mut start = 0;
            let mut at = origin_x;
            let mut spent = 0;
            let (mut was_under, mut was_over) = (false, false);
            for (cluster, advance) in clusters.iter().zip(track_advances(format, &clusters)) {
                if !budget.covers(spent) {
                    break;
                }
                let piece = put(cluster, height, Vec2::new(at, 0.0));
                spent += Allowance::cost(&piece);
                out.extend(piece);
                let (under, over) = text.rules_in(start, start + cluster.len());
                // A line starts where the rule turns on and costs its two end points, kept twice
                // like any others; a run of ruled clusters is one line.
                spent += 4 * (usize::from(under && !was_under) + usize::from(over && !was_over));
                (was_under, was_over) = (under, over);
                let end = if under || over { at + text_width(&format.font, cluster, height, format.wf) } else { at };
                spans.push((at, end, under, over));
                start += cluster.len();
                at += advance * format.tracking;
            }
            out.strokes.extend(crate::decorations(&spans, height));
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
        // Nothing below: the upper text alone, as in `plain_mtext`.
        Seg::Stack(a, b, _) => format!("{a}/{b}").trim_end_matches('/').to_string(),
    }
}

/// Add a segment to a line's plain text, with a space between a whole number and its stacked
/// fraction, as in `plain_mtext`. That space is not drawn. Returns the characters added, the
/// space first.
fn push_seg_plain(text: &mut String, seg: &Seg) -> (usize, usize) {
    let plain = seg_plain(seg);
    let mixed = matches!(seg, Seg::Stack(..)) && text.ends_with(|c: char| c.is_ascii_digit()) && plain.starts_with(|c: char| c.is_ascii_digit());
    if mixed {
        text.push(' ');
    }
    text.push_str(&plain);
    (usize::from(mixed), plain.chars().count())
}

/// One laid-out piece of a line: a segment (`None`: the space between two words), its format,
/// x offset, width and the character offset of its text in [`Line::text`].
struct Item {
    seg: Option<Seg>,
    fmt: usize,
    x: f64,
    w: f64,
    at: usize,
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
}

impl Line {
    /// Put the items in display order for right-to-left text: the Unicode Bidirectional
    /// Algorithm over the line's text (paragraph direction `base`), pieces reordered by the level
    /// of their first character, x offsets recomputed. Lines without right-to-left text are
    /// left as they are.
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
    }
}

/// Lay out MTEXT with the stroke font. `attach` 1..=9 (TL, TC, TR, ML, MC, MR, BL, BC, BR).
pub fn layout_mtext(contents: &str, insert: Vec2, height: f64, width: f64, attach: u8, rotation: f64, line_spacing: f64) -> MTextLayout {
    layout_mtext_with(contents, &MTextParams { insert, height, width, attach, rotation, line_spacing, ..MTextParams::new(insert, height) })
}

/// The lines of MTEXT without paragraph codes: words wrap at spaces to `width` (0: no wrapping),
/// and a word too wide for a line of its own wraps between its Thai words, then, with
/// `break_long`, between its characters ([`break_wide`]).
fn plain_lines(atoms: &[Atom], fmts: &[Fmt], base: &Fmt, width: f64, break_long: bool) -> Vec<Line> {
    let fmt = |index: usize| fmts.get(index).unwrap_or(base);
    let mut splits = MAX_ATOMS;
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut pending_space = None;
    // The spaces typed since the last word: the line's text keeps them all, though a run is drawn
    // as one and those that start a paragraph are not drawn.
    let mut spaces = 0usize;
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
                if !line.items.is_empty() || pending_space.is_some() {
                    pending_space = Some(*format);
                }
                spaces += 1;
                last_fmt = *format;
            }
            Atom::Para(format) => {
                pending_space = None;
                spaces = 0;
                finish(&mut lines, &mut line, fmt(*format), paragraph);
                paragraph += 1;
                last_fmt = *format;
            }
            Atom::Word(word) => {
                let word_width = |segments: &[(Seg, usize)]| -> f64 { run_width(segments, fmt) };
                // Wider than the column: Thai breaks between its words (see `split_thai`).
                let split;
                let mut cuts = Vec::new();
                let pieces = if width > 0.0 && word_width(word) > width + 1e-9 {
                    split = if break_long {
                        let broken;
                        (broken, cuts) = break_wide(split_thai(word.clone()), width, width, fmts, base, &mut splits);
                        broken
                    } else {
                        split_thai(word.clone())
                    };
                    split.as_slice()
                } else {
                    std::slice::from_ref(word)
                };
                for (k, segments) in pieces.iter().enumerate() {
                    let word_width = word_width(segments);
                    let before = line.items.iter().rev().find_map(|item| item.seg.as_ref());
                    let space_width = pending_space.map(|format| space_width_in(fmt(format), before, segments)).unwrap_or(0.0);
                    let cut = cuts.binary_search(&k).is_ok();
                    if width > 0.0 && !line.items.is_empty() && (cut || line.width + line.trail + space_width + word_width > width + 1e-9) {
                        finish(&mut lines, &mut line, fmt(last_fmt), paragraph);
                        spaces = 0;
                    } else if !line.items.is_empty() || pending_space.is_some() {
                        settle(&mut line);
                        if let Some(format) = pending_space {
                            let at = line.chars;
                            line.items.push(Item { seg: None, fmt: format, x: line.width, w: space_width, at });
                        }
                        line.width += space_width;
                    }
                    line.text.extend(std::iter::repeat_n(' ', spaces));
                    line.chars += spaces;
                    spaces = 0;
                    pending_space = None;
                    for (segment, format) in segments {
                        // A segment that draws nothing leaves the tracking before it pending.
                        let empty = decodes_empty(segment);
                        if !empty {
                            settle(&mut line);
                        }
                        let segment_width = seg_width(segment, fmt(*format));
                        if !empty {
                            line.trail = seg_trail(segment, fmt(*format));
                        }
                        line.max_h = line.max_h.max(fmt(*format).height);
                        let (gap, added) = push_seg_plain(&mut line.text, segment);
                        let at = line.chars + gap;
                        line.chars = at + added;
                        line.items.push(Item { seg: Some(segment.clone()), fmt: *format, x: line.width, w: segment_width, at });
                        line.width += segment_width;
                        last_fmt = *format;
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
    layout_with(contents, p, true)
}

/// [`layout_mtext_with`] without the geometry: `lines`, `line_starts`, `cut_off`, `bounds` and
/// `column_bounds` are the same, but no segment is shaped, so `pieces` and `strokes` are empty and
/// `truncated` is `false`. For a caller that wants the rows of text and where they start.
pub fn layout_mtext_rows(contents: &str, p: &MTextParams) -> MTextLayout {
    layout_with(contents, p, false)
}

/// The layout of [`layout_mtext_with`], shaping the segments only when `shape` is set.
fn layout_with(contents: &str, p: &MTextParams, shape: bool) -> MTextLayout {
    let contents = unescape_codes(contents);
    let contents = contents.as_ref();
    let h = if p.height > 0.0 && p.height.is_finite() { p.height } else { 1.0 };
    let wf = if p.width_factor.is_finite() && p.width_factor > 0.0 { p.width_factor } else { 1.0 };
    let width = if p.width.is_finite() && p.width > 0.0 { p.width } else { 0.0 };
    let rotation = if p.rotation.is_finite() { p.rotation } else { 0.0 };
    let oblique = if p.oblique.is_finite() { p.oblique } else { 0.0 };
    let base = Fmt { font: p.font.clone(), height: h, color: None, under: false, over: false, wf, tracking: 1.0, oblique, valign: 1 };
    if para::needed(contents, p) {
        return para::layout(contents, p, &base, shape);
    }
    let (atoms, fmts) = parse(contents, base.clone());
    let fmt = |i: usize| fmts.get(i).unwrap_or(&base);
    let mut lines = plain_lines(&atoms, &fmts, &base, width, p.break_long_words);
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
    for (i, l) in lines.iter().enumerate() {
        let lh = if l.max_h > 0.0 { l.max_h } else { h };
        y -= if i == 0 {
            lh
        } else if p.line_spacing_exact {
            h * 5.0 / 3.0 * ls
        } else {
            lh * 5.0 / 3.0 * ls
        };
        baselines.push(y);
    }
    let block_h = -y;
    let block_w = if width > 0.0 { width } else { lines.iter().map(|l| l.width).fold(0.0, f64::max) };
    let col = (p.attach.clamp(1, 9) - 1) % 3;
    let row = (p.attach.clamp(1, 9) - 1) / 3;
    let top = match row {
        0 => 0.0,
        1 => block_h / 2.0,
        _ => block_h,
    };
    let insert = p.insert;
    let xf = |q: Vec2| insert + q.rotate(rotation);
    let mut out = MTextLayout { lines: lines.iter().map(|l| l.text.clone()).collect(), cut_off: atoms.len() > MAX_ATOMS, ..Default::default() };
    let mut allowance = Allowance::new();
    for (l, base_y) in lines.iter().zip(baselines) {
        let x0 = match col {
            0 => 0.0,
            1 => -l.width / 2.0,
            _ => -l.width,
        };
        out.line_starts.push(xf(Vec2::new(x0, top + base_y)));
        if !shape {
            continue;
        }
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
#[path = "../tests/support/names.rs"]
mod names;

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
        let h = crate::text_width(&TextFont::Stroke, "H", 1.0, 1.0);
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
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

    /// Tracked `%%` codes stand for the same characters as untracked ones, and `%%u` / `%%o` draw
    /// the line `\L` / `\O` do (#4693).
    #[test]
    fn tracked_control_codes_draw_as_what_they_stand_for() {
        let cases = [("45%%d C", "45° C"), ("%%p5 100%%%", "±5 100%"), ("%%c10%%065B", "⌀10AB"), ("%%uWW", "\\LWW"), ("%%oWW", "\\OWW")];
        for para in ["", "\\pxi0;"] {
            for (coded, plain) in cases {
                let strokes = |text: &str| lay(&format!("{para}\\T2;{text}"), 0.0).strokes;
                let (coded_strokes, plain_strokes) = (strokes(coded), strokes(plain));
                assert_eq!(coded_strokes.len(), plain_strokes.len(), "{para}{coded}");
                let near = |(a, b): (&Vec2, &Vec2)| (*a - *b).len() < 1e-6;
                assert!(coded_strokes.concat().iter().zip(&plain_strokes.concat()).all(near), "{para}{coded}");
            }
        }
    }

    /// `%%u` around part of a tracked word underlines that part in one line, from its first
    /// character to the end of its last (#4693).
    #[test]
    fn a_tracked_underline_covers_only_the_characters_between_its_codes() {
        let whole = lay("\\T2;ABCD", 0.0).strokes;
        let ruled = lay("\\T2;A%%uBC%%uD", 0.0).strokes;
        let (glyphs, rules) = ruled.split_at(whole.len());
        assert_eq!(glyphs, whole, "the characters stay where they are");
        let [rule] = rules else { panic!("one line: {rules:?}") };
        let end = |s: &str| lay(s, 0.0).bounds.max.x;
        assert!(rule[0].x > end("\\T2;A"), "{rule:?}");
        assert!((rule[1].x - end("\\T2;ABC")).abs() < 1e-6, "{rule:?}");
    }

    /// A toggle typed inside a tracked cluster rules the whole cluster: `%%u` between a letter and
    /// its vowel sign still draws the line.
    #[test]
    fn a_toggle_inside_a_tracked_cluster_rules_the_cluster() {
        for (coded, plain) in [("\u{915}%%u\u{93E}%%u", "\u{915}\u{93E}"), ("\u{915}%%o\u{93E}%%o", "\u{915}\u{93E}")] {
            let ruled = lay(&format!("\\T2;{coded}"), 0.0).strokes.len();
            assert_eq!(ruled, lay(&format!("\\T2;{plain}"), 0.0).strokes.len() + 1, "{coded}");
        }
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
        // Right-to-left characters a `\U+XXXX` escape stands for count as well.
        assert!(!tracked(&base, "\\U+05E9\\U+05DC"));
        assert!(tracked(&base, "H%%d"));
    }

    /// A segment that decodes to no character draws nothing, so the tracking after the text
    /// before it counts only once something visible follows (both layouts).
    #[test]
    fn tracking_waits_for_a_visible_character_after_a_segment_that_decodes_to_nothing() {
        let width = |s: &str| {
            let b = lay(s, 0.0).bounds;
            b.max.x - b.min.x
        };
        for para in ["", "\\pxi0;"] {
            let at = |s: &str| width(&format!("{para}{s}"));
            assert!((at("\\T2;H{\\C1;%%u}") - at("\\T2;H")).abs() < 1e-6);
            assert!((at("\\T2;H{\\C1;%%u}X") - at("\\T2;H{\\C2;X}")).abs() < 1e-6);
        }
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

    /// The lines a tracked segment's `%%u` / `%%o` draw count against the allowance as it is
    /// shaped, though the characters they rule have no points of their own (spaces): a long
    /// run of toggles stops early, and a line over many ruled characters is still one line.
    #[test]
    fn a_tracked_segments_rules_count_against_the_allowance() {
        let f = Fmt { font: TextFont::Stroke, height: 1.0, color: None, under: false, over: false, wf: 1.0, tracking: 2.0, oblique: 0.0, valign: 1 };
        let toggled = Seg::Text("%%u%%032%%u%%032".repeat(500));
        let all = seg_shape(&toggled, &f, 0.0, &Allowance::new());
        assert_eq!(all.strokes.len(), 500, "with room, every line is drawn");
        let cut = seg_shape(&toggled, &f, 0.0, &Allowance(40));
        assert!(cut.strokes.len() < 20, "it stops once the lines outgrow the budget: {}", cut.strokes.len());
        assert!(!Allowance(40).charge(&cut), "and the layout then drops the segment");
        let steady = Seg::Text(format!("%%u{}", "%%032".repeat(500)));
        let line = seg_shape(&steady, &f, 0.0, &Allowance(4));
        assert_eq!(line.strokes.len(), 1, "one line over all of them");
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
        let l = layout_mtext("A B", Vec2::ZERO, 1.0, 0.0, 1, 0.0, 1.0);
        assert!((l.bounds.width() - crate::line_width("A B", 1.0, 1.0)).abs() < 1e-9);
    }

    fn lay(s: &str, width: f64) -> MTextLayout {
        layout_mtext(s, Vec2::ZERO, 1.0, width, 1, 0.0, 1.0)
    }

    #[test]
    fn indents_are_drawing_units() {
        // An AutoCAD file's `\pi4.8634;` on 4.6652 high text in a 50.2 wide box indents the
        // first line by 4.8634 units.
        let l = layout_mtext("\\pi4.8634;AAA BBB CCC", Vec2::ZERO, 4.6652, 50.2, 1, 0.0, 1.0);
        // The indent is taken in drawing units (4.8634), not scaled by the text
        // height: scaled, only 27.5 of the 50.2 box would remain and every word
        // would wrap onto its own line. At 4.8634 the first line holds
        // "AAA BBB"; the Hershey metrics make the whole string a hair wider
        // than the remaining 45.34, so "CCC" wraps alone to the second line.
        // (The exact break depends on the stroke table's advances.)
        assert_eq!(l.lines, vec!["AAA BBB", "CCC"]);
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
        let small = lay("AB", 0.0).bounds.width();
        let abs = lay("\\H2;AB", 0.0);
        assert!((abs.bounds.width() - 2.0 * small).abs() < 1e-6);
        assert!((abs.bounds.height() - 2.0).abs() < 1e-9);
        let rel = lay("{\\H3x;AB}AB", 0.0);
        assert!((rel.bounds.width() - 4.0 * small).abs() < 1e-6, "{}", rel.bounds.width());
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
        // 33023 is 0x0080FF: blue 0, green 128, red 255.
        let l = lay("\\c33023;O", 0.0);
        assert_eq!(l.pieces.first().map(|p| p.color), Some(Some(MTextColor::Rgb(0x00FF_8000))));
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

    /// A comma divides an SHX font from its big font, unless a file has one in its own name.
    #[test]
    fn font_switch_finds_an_shx_font_with_a_comma_in_its_name() {
        // Of our own making: an A that is one line up.
        let font = crate::shx::compile("*0,4,cadcraft comma test\n6,2,0,0\n*65,5,UCA\n1,064,040,0\n").unwrap();
        crate::shx::register("cadcraft-comma,main.shx", &font).unwrap();
        crate::shx::register("cadcraft-comma-big.shx", &font).unwrap();
        for name in ["cadcraft-comma,main.shx", "nowhere.shx,C:/fonts/cadcraft-comma-big.shx"] {
            assert!(font_switch(name).unwrap().is_shx(), "{name}");
        }
        // The folder of the big font does not make the two names one: the font named first is still looked for.
        let TextFont::Shx(both) = font_switch("nowhere.shx,C:/fonts/cadcraft-comma-big.shx").unwrap() else { panic!("SHX") };
        assert!(both.main.is_none() && both.big.is_some());
    }

    /// A style names its font by file: the bold face is looked for by that name without its extension.
    #[test]
    fn styled_face_of_a_font_named_by_its_file() {
        for (file, style) in [("cadcraft-faces.ttf", "Regular"), ("cadcraft-facesbd.ttf", "Bold"), ("cadcraft-faces-italic.ttf", "Italic")] {
            crate::ttf::register(file, names::font_with_names("CADCraft Faces", style));
        }
        for name in ["cadcraft-faces", "cadcraft-faces.ttf", "CADCRAFT-FACES.TTF "] {
            for (bold, italic, file) in [(true, false, "cadcraft-facesbd.ttf"), (false, true, "cadcraft-faces-italic.ttf")] {
                let Some(TextFont::Outline(face)) = styled_face(name, bold, italic) else { panic!("{name}: no {file}") };
                assert!(Some(face) == crate::ttf::find(file), "{name}: {file}");
            }
        }
    }

    /// Stroke-font geometry that isn't a missing-glyph box (Latin letters here).
    fn latin_points(l: &MTextLayout) -> Vec<Vec2> {
        l.pieces.iter().flat_map(|p| p.shaped.strokes.iter()).filter(|s| !crate::is_missing_glyph_box(s)).flatten().copied().collect()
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

    /// A word too wide for its column stays whole on a line of its own unless the caller asks for
    /// long words to break (table cells), in the plain and the paragraph layout.
    #[test]
    fn long_words_break_only_when_asked() {
        let word = "W".repeat(40);
        for contents in [word.clone(), format!("\\pxql;{word}")] {
            assert_eq!(lay(&contents, 5.0).lines, vec![word.clone()], "{contents}");
            let on = layout_mtext_with(&contents, &MTextParams { width: 5.0, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert!(on.lines.len() > 1, "{contents}: {:?}", on.lines);
        }
    }

    #[test]
    fn tracked_long_words_fit_the_column() {
        let w = crate::text_width(&TextFont::Stroke, "W", 1.0, 1.0);
        let width = crate::text_width(&TextFont::Stroke, "WWW", 1.0, 1.0) * 1.05;
        let mut overflow = Vec::new();
        for (contents, width, attach) in [
            (r"\T2;WWWWWWWWWW", width, 1),
            (r"\pxql;\T2;WWWWWWWWWW", width, 1),
            (r"\T2;W{\C1;W}", 2.0, 1),
            (r"{\T2;\C1;W}{\T2;\C2;W}", 2.5 * w, 1),
            (r"\pxql;\T2;W{\C1;W}", 2.0, 1),
            (r"\T2;W{\C1;WW}", 2.0, 1),
            (r"\pxi-4,l4;\T2;W WWW", 7.5, 1),
            ("\\T2;W{\\C1;\u{200B}W}", 1.0, 3),
            ("\\T2;W{\\C1;\u{200B}}W", 1.0, 3),
            ("\\T2;W{\\C1;\u{200B}}W", 1.0, 1),
            ("\\pxql;\\T2;W{\\C1;\u{200B}}W", 1.0, 3),
            ("\\pxql;\\T2;W{\\C1;\u{200B}}W", 1.0, 1),
            ("\\pxqr;\\T2;W{\\C1;\u{200B}}W", 1.0, 3),
            ("\\T2;W{\\C1;\u{200B}}{\\C2;\u{200B}}W", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}}W", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}}W", 1.0, 1),
            ("\\pxqr;\\T0.75;W{\\C1;\u{200B}}W", 1.0, 3),
            ("\\pxql;\\T0.75;W{\\C1;\u{200B}}W", 1.0, 1),
            ("\\T0.75;W{\\C1;\u{200B}}{\\C2;\u{200B}}W", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}}\\S1/2;", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}W}", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}W}", 1.0, 1),
            ("\\pxqr;\\T0.75;W{\\C1;\u{200B}W}", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}\u{200B}W}", 1.0, 3),
            ("\\T0.75;W{\\C1;\u{200B}}\u{200B}W", 1.0, 3),
            ("\\T1.5;W{\\C1;\u{200B}}\u{200B}W", 1.0, 3),
            ("\\pxqc;\\T1.5;W{\\C1;\u{200B}}\u{200B}W", 1.0, 2),
            (r"\T2;%%uWWWW", 5.5, 1),
            (r"\T2;WW\\U+200BWW", width, 1),
        ] {
            let layout = layout_mtext_with(contents, &MTextParams { width, attach, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            let visible = |lines: &[String]| lines.concat().replace(' ', "").replace("%%u", "");
            let wrapped = visible(&layout.lines);
            assert_eq!(wrapped.matches('W').count(), contents.matches('W').count(), "{contents}");
            assert_eq!(wrapped, visible(&lay(contents, 0.0).lines), "{contents}");
            let xs = || layout.strokes.iter().flatten().map(|p| p.x);
            let min_x = xs().reduce(f64::min).expect("word draws strokes");
            let max_x = xs().reduce(f64::max).expect("word draws strokes");
            let (left, right) = match attach {
                2 => (-width / 2.0, width / 2.0),
                3 => (-width, 0.0),
                _ => (0.0, width),
            };
            let separates_zero_width = contents.contains('\u{200B}')
                && layout.lines.iter().any(|line| line.ends_with('\u{200B}') || !(line.contains('W') || line.contains("1/2")));
            let splits_escape = contents.contains(r"\\U+") && !layout.lines.iter().any(|line| line.contains(r"\U+200B"));
            if separates_zero_width || splits_escape || layout.lines.len() <= 1 || min_x < left - 1e-6 || max_x > right + 1e-6 {
                overflow.push((contents, width, min_x, max_x, layout.lines));
            }
        }
        assert!(overflow.is_empty(), "words did not wrap within their columns: {overflow:?}");
    }

    #[test]
    fn tracked_zero_width_prefixes_wrap_in_each_alignment() {
        let z = '\u{200B}';
        let words = [
            format!("W{{\\C1;{z}}}W"),
            format!("W{{\\C1;{z}W}}"),
            format!("W{{\\C1;{z}}}{z}W"),
            format!("W{{\\C1;{z}}}{{\\C2;{z}}}W"),
            format!("W{{\\C1;{z}}}\\S1/2;"),
        ];
        let width = 1.0;
        for word in &words {
            for tracking in [0.75, 1.5, 2.0] {
                for alignment in ["", r"\pxql;", r"\pxqc;", r"\pxqr;"] {
                    let contents = format!("{alignment}\\T{tracking};{word}");
                    for (attach, left) in [(1, 0.0), (2, -width / 2.0), (3, -width)] {
                        let params = MTextParams { width, attach, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) };
                        let layout = layout_mtext_with(&contents, &params);
                        assert!(layout.lines.len() > 1, "{contents}, attach {attach}: {:?}", layout.lines);
                        assert_eq!(layout.lines.concat().matches('W').count(), word.matches('W').count(), "{contents}, attach {attach}");
                        assert_eq!(layout.lines.concat(), lay(&contents, 0.0).lines.concat(), "{contents}, attach {attach}");
                        assert!(layout.lines.iter().all(|line| !line.ends_with(z)), "{contents}, attach {attach}: {:?}", layout.lines);
                        assert!(
                            layout.lines.iter().all(|line| line.contains('W') || line.contains("1/2")),
                            "{contents}, attach {attach}: {:?}",
                            layout.lines
                        );
                        assert!(
                            layout.strokes.iter().flatten().all(|p| p.x >= left - 1e-6 && p.x <= left + width + 1e-6),
                            "{contents}, attach {attach}: {:?}",
                            layout.lines
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tracked_zero_width_runs_keep_joined_marks_when_wrapping() {
        let z = '\u{200B}';
        let m = '\u{301}';
        let cluster = format!("{z}{z}{m}");
        let font = TextFont::Outline(crate::ttf::synthetic_face(&[('W', 800), (m, 0)]));
        let width = 1.5 * crate::text_width(&font, "W", 1.0, 1.0);
        let params = MTextParams { width, font, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) };
        let mut failures = Vec::new();
        for tracking in [2.0, 0.75] {
            let contents = format!("\\T{tracking};W{{\\C1;{z}{z}}}{{\\C2;{m}}}W");
            let whole = layout_mtext_with(&contents, &MTextParams { width: 0.0, ..params.clone() }).lines.concat();
            for attach in [3, 1] {
                let layout = layout_mtext_with(&contents, &MTextParams { attach, ..params.clone() });
                assert_eq!(layout.lines.concat(), whole, "{contents}, attach {attach}");
                assert!(layout.lines.iter().any(|line| line.contains(&cluster)), "{contents}, attach {attach}: {:?}", layout.lines);
                let cut_before_cluster =
                    layout.lines.len() > 1 && layout.lines.iter().take(layout.lines.len() - 1).all(|line| !line.ends_with([z, m]));
                let left = if attach == 3 { -width } else { 0.0 };
                let in_bounds = layout.strokes.iter().flatten().all(|p| p.x >= left - 1e-6 && p.x <= left + width + 1e-6);
                if !cut_before_cluster || !in_bounds {
                    failures.push((tracking, attach, layout.lines));
                }
            }
        }
        assert!(failures.is_empty(), "joined clusters did not wrap within their columns: {failures:?}");
    }

    #[test]
    fn tracked_joined_zero_width_runs_do_not_add_lines() {
        let z = '\u{200B}';
        let m = '\u{301}';
        let font = TextFont::Outline(crate::ttf::synthetic_face(&[('W', 800), (m, 0)]));
        let advance = crate::text_width(&font, "W", 1.0, 1.0);
        let mut extra_lines = Vec::new();
        for (tracking, wrap_width) in [(2.0, 3.0 * advance), (0.75, 1.75 * advance)] {
            let cluster = format!("{{\\C1;{z}}}{{\\C2;{m}}}");
            for (suffix, width) in [("WWW", wrap_width), ("", advance)] {
                let params = MTextParams { width, attach: 3, font: font.clone(), break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) };
                let plain = layout_mtext_with(&format!("\\T{tracking};W{suffix}"), &params);
                let contents = format!("\\T{tracking};W{cluster}{suffix}");
                let layout = layout_mtext_with(&contents, &params);
                assert_eq!(
                    layout.lines.concat(),
                    layout_mtext_with(&contents, &MTextParams { width: 0.0, ..params.clone() }).lines.concat(),
                    "{contents}"
                );
                if layout.lines.len() != plain.lines.len() {
                    extra_lines.push((contents, layout.lines, plain.lines));
                }
            }
        }
        assert!(extra_lines.is_empty(), "joined zero-width runs added lines: {extra_lines:?}");
    }

    #[test]
    fn compressed_word_with_zero_width_run_stays_whole_when_it_fits() {
        for contents in ["\\T0.75;W{\\C1;\u{200B}}W", "\\pxqr;\\T0.75;W{\\C1;\u{200B}}W"] {
            let params = MTextParams { width: 1.5, attach: 3, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) };
            let layout = layout_mtext_with(contents, &params);
            assert_eq!(layout.lines, lay(contents, 0.0).lines, "{contents}");
        }
    }

    #[test]
    fn tracked_continuations_reopen_toggles() {
        let width = 5.5;
        let params = MTextParams { width, attach: 1, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) };
        for para in ["", r"\pxql;"] {
            let plain = layout_mtext_with(&format!(r"{para}\T2;WWWW"), &params);
            for (toggles, styles, rules_per_line) in [("%%u", r"\L", 1), ("%%o", r"\O", 1), ("%%u%%o", r"\L\O", 2)] {
                let contents = format!(r"{para}\T2;{toggles}WWWW");
                let wrapped = layout_mtext_with(&contents, &params);
                assert!(wrapped.lines.len() > 1, "{contents}");
                assert_eq!(wrapped.lines.concat().matches('W').count(), contents.matches('W').count(), "{contents}");
                // A W has no horizontal stroke. The only extra strokes should be the rules.
                let (rules, glyphs): (Vec<_>, Vec<_>) =
                    wrapped.strokes.iter().partition(|stroke| matches!(stroke.as_slice(), [a, b] if (a.y - b.y).abs() < 1e-6));
                assert_eq!(glyphs, plain.strokes.iter().collect::<Vec<_>>(), "{contents}");
                assert_eq!(rules.len(), wrapped.lines.len() * rules_per_line, "{contents}: one stroke per active toggle on each line");
                assert!(wrapped.strokes.iter().flatten().all(|p| p.x >= -1e-6 && p.x <= width + 1e-6), "{contents}");
                // Each line's rules sit where `\L` / `\O` draw them for the same word on that line.
                let mut styled = layout_mtext_with(&format!(r"{para}\T2;{styles}WWWW"), &params).strokes;
                let mut coded = wrapped.strokes.clone();
                assert_eq!(styled.len(), coded.len(), "{contents}");
                let key = |s: &Vec<Vec2>| s.iter().map(|p| (p.x, p.y)).fold((f64::INFINITY, f64::INFINITY), |a, p| (a.0.min(p.0), a.1.min(p.1)));
                styled.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
                coded.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
                let near = |(a, b): (&Vec2, &Vec2)| (*a - *b).len() < 1e-6;
                assert!(
                    coded.iter().zip(&styled).all(|(c, s)| c.len() == s.len() && c.iter().zip(s).all(near)),
                    "{contents}: rules as {styles} draws them"
                );
            }
        }
    }

    /// A broken word keeps every character, its format runs and stacked fraction, never starts a
    /// line with a combining mark and never cuts a `%%` code; it stays inside the column.
    #[test]
    fn broken_words_keep_marks_formats_and_codes() {
        let word = format!("{{\\C1;ab{m}cd}}{{\\H2x;efgh}}%%dij\\S1/2;kl{m}m", m = '\u{301}');
        for contents in [word.clone(), format!("\\pxql;{word}")] {
            let whole = lay(&contents, 0.0).lines.concat();
            let l = layout_mtext_with(&contents, &MTextParams { width: 2.5, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert!(l.lines.len() > 2, "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.concat(), whole, "{contents}");
            for line in &l.lines {
                assert!(!line.starts_with('\u{301}') && !line.ends_with('%'), "{contents}: {:?}", l.lines);
            }
            assert!(l.strokes.iter().flatten().all(|p| p.x > -1e-6 && p.x < 2.5 + 1e-6), "{contents}: {:?}", l.lines);
        }
    }

    /// Adjacent `%%` codes of different lengths are cut only between codes, so the lines decode
    /// to the word's characters, in the plain and the paragraph layout.
    #[test]
    fn broken_words_cut_between_percent_codes() {
        let decode = |s: &str| crate::decode_controls(s).iter().map(|c| c.0).collect::<String>();
        let word = "%%d%%p%%65%%c%%%x";
        let width = crate::line_width("A", 1.0, 1.0) * 1.2;
        for contents in [word.to_string(), format!("\\pxql;{word}")] {
            let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert!(l.lines.len() > 2, "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.iter().map(|line| decode(line)).collect::<String>(), decode(word), "{contents}: {:?}", l.lines);
        }
    }

    /// A literal `\U+XXXX` in the text (from an escaped backslash) draws as one character, so a
    /// cut falls only before or after its seven characters, in the plain and the paragraph layout.
    #[test]
    fn broken_words_keep_unicode_escapes_whole() {
        let decode = |s: &str| crate::decode_controls(s).iter().map(|c| c.0).collect::<String>();
        let word = "\\U+0041\\U+0042\\U+0043\\U+0044";
        let escaped = word.replace('\\', "\\\\");
        let width = crate::line_width("A", 1.0, 1.0) * 1.5;
        for contents in [escaped.clone(), format!("\\pxql;{escaped}")] {
            let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert!(l.lines.len() > 1, "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.iter().map(|line| decode(line)).collect::<String>(), decode(word), "{contents}: {:?}", l.lines);
        }
    }

    /// A combining mark or Thai leading vowel written as a code (`\U+0301`, `%%769`, `\U+0E40`)
    /// stays in its cluster as the literal character does, across a toggle too: no line starts
    /// with the mark or ends with the vowel, in the plain and the paragraph layout.
    #[test]
    fn broken_words_keep_coded_marks_with_their_base() {
        let decode = |s: &str| crate::decode_controls(s).iter().map(|c| c.0).collect::<String>();
        let width = crate::line_width("W", 1.0, 1.0) * 1.2;
        for word in ["W\\U+0301".repeat(4), "W%%769".repeat(4), "W%%u%%769".repeat(4), "\\U+0E40W".repeat(4)] {
            let escaped = word.replace('\\', "\\\\");
            for contents in [escaped.clone(), format!("\\pxql;{escaped}")] {
                let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
                assert!(l.lines.len() > 1, "{contents}: {:?}", l.lines);
                assert_eq!(l.lines.iter().map(|line| decode(line)).collect::<String>(), decode(&word), "{contents}: {:?}", l.lines);
                for line in &l.lines {
                    assert!(!decode(line).starts_with('\u{301}') && !decode(line).ends_with('\u{e40}'), "{contents}: {:?}", l.lines);
                }
            }
        }
    }

    #[test]
    fn broken_words_keep_thai_clusters_across_formats() {
        let width = crate::line_width("\u{0E40}", 1.0, 1.0).max(crate::line_width("\u{0E01}", 1.0, 1.0)) * 1.01;
        let with_prefix = crate::line_width("W", 1.0, 1.0).max(crate::line_width("\u{0E40}\u{0E01}", 1.0, 1.0)) * 1.01;
        let three = crate::line_width("W", 1.0, 1.0).max(crate::line_width("\u{0E40}\u{0E01}\u{0E32}", 1.0, 1.0)) * 1.01;
        for (contents, width) in [
            ("\u{0E40}{\\C1;\u{0E01}}", width),
            ("\u{0E40}{\\C1;\u{0E01}\u{0E40}\u{0E01}}", width),
            ("\u{0E40}{\\C1;%%u}{\\C2;\u{0E01}}", width),
            ("W\u{0E40}{\\C1;\u{0E01}}", with_prefix),
            ("W\u{0E40}{\\C1;\u{0E01}}{\\C2;\u{0E32}}", three),
            ("\\pxql;W\u{0E40}{\\C1;\u{0E01}}{\\C2;\u{0E32}}", three),
        ] {
            let l = layout_mtext_with(contents, &MTextParams { width, attach: 1, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            let decode = |line: &str| crate::decode_controls(line).into_iter().map(|(c, ..)| c).collect::<String>();
            assert_eq!(l.lines.iter().map(|line| decode(line)).collect::<String>(), decode(&lay(contents, 0.0).lines.concat()));
            if contents.contains('W') {
                assert!(l.lines.len() > 1, "{contents}: {:?}", l.lines);
            }
            assert!(
                l.lines
                    .iter()
                    .map(|line| decode(line))
                    .all(|line| { !line.ends_with('\u{0E40}') && !line.starts_with(crate::bidi::is_mark) && !line.starts_with('\u{0E32}') }),
                "{contents}: {:?}",
                l.lines
            );
        }
    }

    #[test]
    fn broken_words_keep_combining_marks_across_formats() {
        let width = crate::line_width("W", 1.0, 1.0) / 2.0;
        for contents in ["W{\\C1;\u{0301}}", r"W{\C1;\U+0301}"] {
            let l = layout_mtext_with(contents, &MTextParams { width, attach: 1, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert_eq!(l.lines.concat(), lay(contents, 0.0).lines.concat(), "{contents}");
            assert!(l.lines.iter().all(|line| !line.starts_with(crate::bidi::is_mark)), "{contents}: {:?}", l.lines);
        }
    }

    /// A broken word draws each character underlined and overlined as the whole word does: every
    /// line, decoded on its own, carries the styles of the toggles on earlier lines, in the plain
    /// and the paragraph layout, with and without tracking.
    #[test]
    fn broken_words_keep_underline_and_overline() {
        let (two, three) = (crate::line_width("WW", 1.0, 1.0), crate::line_width("WWW", 1.0, 1.0));
        let words = ["%%uWWWW", "%%uWWW%%uW", "WW%%u%%o%%oWW", "%%oWWWW", "%%uW%%oWWW%%uWW%%oW", "%%UWWW%%uW", "WWWWW"];
        for word in words {
            for prefix in ["", r"\pxql;", r"\T2;", r"\pxql;\T2;"] {
                let contents = format!("{prefix}{word}");
                let l = layout_mtext_with(
                    &contents,
                    &MTextParams { width: (two + three) / 2.0, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) },
                );
                assert!(l.lines.len() > 1, "{contents}: {:?}", l.lines);
                let drawn: Vec<_> = l.lines.iter().flat_map(|line| crate::decode_controls(line)).collect();
                assert_eq!(drawn, crate::decode_controls(word), "{contents}: {:?}", l.lines);
            }
        }
    }

    /// `%%u` and `%%o` have no width, so a broken word never leaves them on a line of their own,
    /// in a column narrower than one character or wider: every line draws a character and the
    /// styles stay as the whole word draws them, in the plain and the paragraph layout.
    #[test]
    fn broken_words_never_leave_a_toggle_alone() {
        let [one, two, three] = ["W", "WW", "WWW"].map(|s| crate::line_width(s, 1.0, 1.0));
        for word in ["%%uW", "%%oW", "%%u%%oW", "WW%%u", "W%%u%%oW%%u", "%%uWWW%%uW"] {
            let whole = crate::decode_controls(word);
            for width in [one / 2.0, (two + three) / 2.0] {
                for contents in [word.to_string(), format!("\\pxql;{word}")] {
                    let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
                    let drawn: Vec<Vec<_>> = l.lines.iter().map(|line| crate::decode_controls(line)).collect();
                    assert!(drawn.iter().all(|line| !line.is_empty()), "{contents} at {width}: {:?}", l.lines);
                    assert!(l.lines.len() <= whole.len(), "{contents} at {width}: {:?}", l.lines);
                    assert_eq!(drawn.concat(), whole, "{contents} at {width}: {:?}", l.lines);
                }
            }
        }
    }

    /// Under a hanging indent a word that fits after the label on the first line stays there
    /// whole, though it is wider than a continuation line.
    #[test]
    fn hanging_indent_word_that_fits_stays_whole() {
        let l = layout_mtext_with("\\pxi-5,l5;1. WWWWWW", &MTextParams { width: 10.0, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
        assert_eq!(l.lines.len(), 1, "{:?}", l.lines);
    }

    /// Pieces cut from one word never share a line, though apart they measure narrower than
    /// together, in the plain and the paragraph layout.
    #[test]
    fn broken_word_pieces_keep_their_own_lines() {
        let word = "W".repeat(10);
        let (one, two) = (crate::line_width("W", 1.0, 1.0), crate::line_width("WW", 1.0, 1.0));
        assert!(2.0 * one < two, "the stroke font measures a run without its trailing gap");
        for contents in [word.clone(), format!("\\pxql;{word}")] {
            let l = layout_mtext_with(
                &contents,
                &MTextParams { width: (2.0 * one + two) / 2.0, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) },
            );
            assert_eq!(l.lines.len(), word.len(), "{contents}: {:?}", l.lines);
            assert!(l.lines.iter().all(|line| line.chars().count() == 1), "{contents}: {:?}", l.lines);
        }
    }

    /// Indents that leave a word no room at all keep it whole rather than one character a line.
    #[test]
    fn no_room_keeps_a_long_word_whole() {
        let l = layout_mtext_with("\\pl10;HELLO", &MTextParams { width: 5.0, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
        assert_eq!(l.lines, ["HELLO"]);
    }

    /// A first-line indent or a leading tab that leaves a short first line shortens only that
    /// line: the rest of a broken word fills lines from the left indent, inside the column.
    #[test]
    fn broken_words_fill_the_lines_after_a_short_first_line() {
        let (width, word) = (10.0, "W".repeat(60));
        let (one, total) = (crate::line_width("W", 1.0, 1.0), crate::line_width(&word, 1.0, 1.0));
        let start = width - one / 2.0;
        for contents in [format!("\\pi{start},l0;{word}"), format!("\\pxt{start};\t{word}"), format!("\\pi8,l0;{word}")] {
            let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
            assert!(l.lines.len() as f64 <= total / width + 2.0, "{contents}: {:?}", l.lines);
            let middle = l.lines.get(1..l.lines.len().saturating_sub(1)).unwrap_or_default();
            assert!(!middle.is_empty() && middle.iter().all(|line| line.chars().count() > 1), "{contents}: {:?}", l.lines);
            assert_eq!(l.lines.concat().trim_start(), word, "{contents}: {:?}", l.lines);
            let points: Vec<_> = l.strokes.iter().flatten().collect();
            assert!(!points.is_empty() && points.iter().all(|p| p.x > -1e-6 && p.x < width + 1e-6), "{contents}: {:?}", l.lines);
        }
    }

    /// A piece with no width (a `%%u` or `%%o` toggle, a zero-width character) never makes a line
    /// of its own next to another format run or a stacked fraction, in a column narrower than one
    /// character, also when it ends the word after a cut, and after a first-line indent that
    /// leaves no room: every line draws something, in the plain and the paragraph layout.
    #[test]
    fn broken_words_never_leave_a_zero_width_piece_alone() {
        let narrow = crate::line_width("W", 1.0, 1.0) / 4.0;
        let drawn = |c: char| crate::line_width(&c.to_string(), 1.0, 1.0) > 0.0;
        let words = ["%%u\\S1111/2222;", "{\\C1;%%u}W", "\\S1111/2222;%%u", "{\\C1;W}{\\C2;%%u}", "\u{200B}W", "\u{200C}W"];
        for word in words.into_iter().chain(["W\u{200B}", "W\u{200C}", "WW\u{200B}"]) {
            let whole: Vec<_> = lay(word, 0.0).lines.iter().flat_map(|line| crate::decode_controls(line)).collect();
            for (contents, width) in [(word.to_string(), narrow), (format!("\\pxql;{word}"), narrow), (format!("\\pi0.25,l0;{word}"), 0.25)] {
                let l = layout_mtext_with(&contents, &MTextParams { width, break_long_words: true, ..MTextParams::new(Vec2::ZERO, 1.0) });
                let lines: Vec<Vec<_>> = l.lines.iter().map(|line| crate::decode_controls(line)).collect();
                assert!(lines.iter().all(|line| line.iter().any(|&(c, ..)| drawn(c))), "{contents}: {:?}", l.lines);
                assert_eq!(lines.concat(), whole, "{contents}: {:?}", l.lines);
            }
        }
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
