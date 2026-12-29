//! MTEXT inline-format helpers shared by the crates above the geometry layer.

use std::rc::Rc;

use crate::mtext_columns::{ColumnFlow, LineSpacing, ParagraphSpacing};

/// Whether `c` is an East Asian wide character (CJK ideographs and punctuation, kana, Hangul,
/// fullwidth forms): drawn in a square cell, like a big font's characters.
pub fn is_wide(c: char) -> bool {
    matches!(u32::from(c),
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD)
}

/// Whether an MTEXT's contents show nothing: empty, or only spaces, paragraph breaks and formatting
/// codes that draw no line. An underlined or overlined `\~` and a stack with a bar or a slash draw
/// one without any character. Text without codes is checked as it is, without allocating.
pub fn is_blank_mtext(s: &str) -> bool {
    let blank = |s: &str| s.chars().all(char::is_whitespace);
    if blank(s) {
        return true;
    }
    if !s.contains(['\\', '{', '}']) {
        return false;
    }
    let walked = formatted_mtext(s, &MTextSetting::default());
    blank(&walked.text) && !walked.lines_drawn
}

/// Strip MTEXT formatting codes to plain text with `\n` paragraph breaks.
/// Stacked fractions `\S1/2;` become `1/2`; `\~` is a space; braces are dropped.
pub fn plain_mtext(s: &str) -> String {
    formatted_mtext(s, &MTextSetting::default()).text
}

/// Approximate the size of the text an MTEXT shows: its width unwrapped, and its height with its lines
/// wrapped at `column`, the wrap width (0: none), as [`Wrap`] estimates them. It follows the rules
/// `cadcraft_fonts::layout_mtext_with` lays it out by. Every drawn character advances `advance` text heights at its own height, width
/// factor and tracking, so inline `\H`, `\W` and `\T` codes (absolute or relative, nested groups
/// restored at their closing brace) scale the run that follows them; tracking that draws characters
/// closer together is left out, since the last one keeps its width. An East Asian wide character
/// ([`is_wide`]) advances at least 1.6: a TrueType font draws it an em wide, with the text height as
/// its cap height.
/// Spaces that are not drawn (at a line start, or the extra ones in a row) take no room. A line is
/// as tall as its tallest drawn run (tall glyphs, overlines and stacked text reach further above it,
/// descenders and stacked text below); the lines are `line_spacing` apart by the renderer's pitch
/// (5/3 of the line's height, or of the entity height when `exact`). Obliquing, the style's or an
/// inline `\Q`, leans the ink past the ends of a line. Format codes past the renderer's limit are
/// ignored, as it ignores them. No font is loaded: another TrueType glyph wider than `advance` (`@` or `W` in some fonts),
/// or a wide one of a font whose cap height is under 0.625 em, can draw past the estimate.
pub fn mtext_size(s: &str, setting: &MTextSetting<'_>) -> MTextSize {
    formatted_mtext(s, setting).size
}

/// What an MTEXT's text is measured by ([`mtext_size`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct MTextSetting<'a> {
    /// The text height.
    pub height: f64,
    /// How far a character advances, in text heights.
    pub advance: f64,
    pub line_spacing: f64,
    pub line_spacing_exact: bool,
    /// The text style's width factor.
    pub width_factor: f64,
    /// The text style's obliquing, in radians.
    pub oblique: f64,
    /// The wrap width; 0 for none.
    pub column: f64,
    /// The heights of dynamic columns, for a text with a wrap width; the last one repeats. Empty:
    /// one column.
    pub column_heights: &'a [f64],
}

/// The estimated size of an MTEXT's text: the widest line, the widest `word` (a wrapped text draws one
/// wider than its column past it, as lines break only at spaces and tabs; Thai text, which breaks
/// between its words too, counts as one word), the height the lines are stacked over (the renderer's block height), how far the ink rises above the top of that block, and how far it
/// falls below its bottom (descenders, underlines, stacked text). A drawn line's glyphs, overlines and
/// stacks can reach above its height, so the first line rises past the top. `offset` is how far
/// paragraph indents and tab stops (drawing units) can push a line's end beyond `width`, and
/// `lean_left` and `lean_right` how far oblique ink reaches past a line's ends.
///
/// A drawn line sits in its column by the attachment point (`attached`) or by its paragraph's `\p`
/// alignment: `placed` is the leftmost and rightmost of those, as the share of the column's spare
/// width left of the line (0 left, 0.5 centre, 1 right). A justified line that does not wrap is
/// drawn left; a distributed line with a gap between words spans the column, so it counts as both
/// 0 and 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MTextSize {
    pub width: f64,
    pub word: f64,
    pub height: f64,
    pub rise: f64,
    pub fall: f64,
    pub offset: f64,
    pub lean_left: f64,
    pub lean_right: f64,
    pub attached: bool,
    pub placed: Option<(f64, f64)>,
    /// How many dynamic columns ([`MTextSetting::column_heights`]) the lines take, as many as the
    /// renderer lays out or more; 1 without them.
    pub columns: usize,
}

/// How far the deepest stroke-font descender reaches below the baseline, in text heights: 2 grid
/// units under a cap height of 6 (`stroke.rs` in `cadcraft-fonts`, whose `CAP` is 6). It is a copy
/// because `geom` sits below `fonts`. An underline is drawn at 0.2 heights below the baseline
/// (`seg_shape` in `fonts/src/mtext.rs`), so the descent covers it.
const DESCENT: f64 = 2.0 / 6.0;

/// How far the tallest stroke-font glyph (a capital with a circumflex, 9 grid units) reaches above
/// the baseline, in text heights. It also covers an overline (drawn at 1.2) and a stack's upper text.
const GLYPH_REACH: f64 = 1.5;

/// The least a wide character advances, in text heights: one em of a TrueType font whose cap height,
/// which is the text height, is 0.625 em.
const WIDE_ADVANCE: f64 = 1.6;

/// The largest indent or tab position the renderer accepts (`MAX_UNITS` in `fonts/src/mtext/para.rs`).
const MAX_UNITS: f64 = 10_000.0;

/// The tab interval past the last tab stop, in entity text heights (`DEFAULT_TAB` in `fonts/src/mtext/para.rs`).
const DEFAULT_TAB: f64 = 4.0;

/// The scale of a stack's upper and lower text (`STACK_SCALE` in `fonts/src/mtext.rs`).
const STACK_SCALE: f64 = 0.7;

/// How far a stack reaches below the baseline, in text heights, by its separator and the `\A`
/// alignment, where `seg_shape` in `fonts/src/mtext.rs` puts its lower text, which may have
/// descenders at the stack scale.
fn stack_sink(separator: char, valign: u8) -> f64 {
    let bottom = match (separator, valign) {
        // A slanted stack: the lower text and the slash just under the baseline.
        ('#', _) => -0.1,
        // A tolerance on the baseline, level with the text, or centred on the line.
        ('^', 0) => 0.0,
        ('^', 2) => -STACK_SCALE - 0.1,
        ('^', _) => 0.45 - STACK_SCALE,
        // A fraction: the lower text 0.12 under the bar at 0.45.
        _ => 0.33 - STACK_SCALE,
    };
    -bottom + STACK_SCALE * DESCENT
}

/// The formats the renderer keeps for one MTEXT (`fmts` in `parse`, `fonts/src/mtext.rs`): its own,
/// and one for each format code until the list is full. Codes after that change nothing.
const MAX_FORMATS: usize = 100_000;

/// The paragraph property sets the renderer keeps (`MAX_STATES` in `fonts/src/mtext/para.rs`): the
/// default, and one for each `\p` code until the list is full.
const MAX_STATES: usize = 10_000;

/// The most tab stops the renderer keeps for a paragraph.
const MAX_TABS: usize = 64;

/// The room between two words where a line is wrapped, in text heights: the stroke font's space with
/// the gap after the last character before it, a gap [`wrap_advance`] counts to that character.
const SPACE_ADVANCE: f64 = 6.4 / 6.0;
const CHAR_GAP: f64 = 1.6 / 6.0;

/// How far a character moves a line on where it is wrapped, in text heights: at least as far as the
/// stroke font moves it (`char_advance` in `cadcraft-fonts`; its `stroke_bounds` test compares the two),
/// and for ordinary text further than the usual TrueType fonts. The widest glyph for every character
/// would wrap a paragraph in such a font to twice its lines. `None`: count the widest.
pub fn wrap_advance(c: char) -> Option<f64> {
    Some(match c {
        'i' | 'I' | 'l' | 'j' | '|' | '!' | '\'' | ',' | '.' | ':' | ';' | '`' => 0.6,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' => 0.75,
        'm' => return None,
        'a'..='l' | 'n'..='v' | 'x'..='z' | '"' | '*' | '^' | '_' | '?' => 0.9,
        'M' | 'W' | '%' | '&' | '+' | '-' | '<' | '=' | '>' | '@' | '~' => 1.2,
        'A'..='Z' | '0'..='9' | 'w' | '#' | '$' | '/' => 1.0,
        // The stroke font draws Latin accents with the spacing of the base letter.
        'Ì'..='Ï' | 'ì'..='ï' => 0.6,
        'à'..='å' | 'ç'..='ë' | 'ñ'..='ö' | 'ø'..='ý' | 'ÿ' => 0.9,
        'À'..='Å' | 'Ç'..='Ë' | 'Ñ'..='Ö' | 'Ø'..='Ý' | 'Ÿ' => 1.0,
        // Fallback fonts can advance Greek and Cyrillic letters by more than a cap height.
        _ => return None,
    })
}

/// How a paragraph's `\p…q` code aligns its lines.
#[derive(Clone, Copy, Default)]
enum Align {
    /// By the attachment point.
    #[default]
    Attachment,
    Left,
    Centre,
    Right,
    Justify,
    Distributed,
}

/// What the `\p` codes of an MTEXT can do to a line: the indents and tab stops that push it right,
/// the largest over all of them, and the alignment and the indents (`open`) of the open paragraph. Items are read as
/// `ParaProps::apply` in `fonts/src/mtext/para.rs` reads them.
#[derive(Default)]
struct Paragraph {
    first: f64,
    left: f64,
    right: f64,
    tab: f64,
    align: Align,
    spacing: ParagraphSpacing,
    codes: usize,
    open: Indents,
    /// The tab stops of the open paragraph, ascending.
    stops: Vec<f64>,
}

/// The indents of one paragraph: of its first line, against `left`, and of its sides.
#[derive(Clone, Copy, Default)]
struct Indents {
    first: f64,
    left: f64,
    right: f64,
}

impl Paragraph {
    fn read(&mut self, argument: &str) {
        let parsed = |v: &str| if v.trim() == "*" { Some(0.0) } else { v.trim().parse::<f64>().ok().filter(|v| v.abs() <= MAX_UNITS) };
        let units = |v: &str| parsed(v).unwrap_or(0.0).max(0.0);
        // The renderer keeps the properties it has once its list of property sets is full.
        let kept = self.codes + 1 < MAX_STATES;
        self.codes = self.codes.saturating_add(1);
        let argument = argument.trim();
        let mut in_tabs = false;
        for item in argument.strip_prefix('x').unwrap_or(argument).split(',').map(str::trim) {
            let mut chars = item.chars();
            let Some(key) = chars.next() else { continue };
            let rest = chars.as_str();
            match key {
                'c' | 'r' | 'd' if in_tabs => self.add_stop(parsed(rest), kept),
                '0'..='9' if in_tabs => self.add_stop(parsed(item), kept),
                // One of these that is no number ends the list of stops.
                '.' | '-' if in_tabs && parsed(item).is_some() => self.add_stop(parsed(item), kept),
                't' => {
                    in_tabs = true;
                    if kept {
                        self.stops.clear();
                    }
                    let rest = rest.trim();
                    if rest != "*" {
                        self.add_stop(parsed(rest.trim_start_matches(['c', 'r', 'd'])), kept);
                    }
                }
                _ => {
                    in_tabs = false;
                    match key {
                        'i' => self.first = self.first.max(units(rest)),
                        'l' => self.left = self.left.max(units(rest)),
                        'r' => self.right = self.right.max(units(rest)),
                        _ => {}
                    }
                    match key {
                        _ if !kept => {}
                        // A value that can't be read leaves the one before.
                        'i' => self.open.first = parsed(rest).unwrap_or(self.open.first),
                        'l' => self.open.left = parsed(rest).unwrap_or(self.open.left).max(0.0),
                        'r' => self.open.right = parsed(rest).unwrap_or(self.open.right).max(0.0),
                        'q' => {
                            self.align = match rest.chars().next() {
                                Some('l') => Align::Left,
                                Some('c') => Align::Centre,
                                Some('r') => Align::Right,
                                Some('j') => Align::Justify,
                                Some('d') => Align::Distributed,
                                Some('*') | None => Align::Attachment,
                                Some(_) => self.align,
                            }
                        }
                        'b' => self.spacing.before = parsed(rest).unwrap_or(self.spacing.before).max(0.0),
                        'a' => self.spacing.after = parsed(rest).unwrap_or(self.spacing.after).max(0.0),
                        's' => self.read_spacing(rest.trim()),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Read an `s` item: the line spacing (`sm`, `se`, `sd`), or the room before or after (`sb`, `sa`).
    fn read_spacing(&mut self, item: &str) {
        let mut chars = item.chars();
        let mode = chars.next();
        let value = chars.as_str().trim();
        let value = value.strip_suffix(['x', 'X']).unwrap_or(value).trim();
        let number = value.parse::<f64>().ok().filter(|v| v.abs() <= MAX_UNITS);
        match mode {
            // Only the whole item `*` resets; the renderer ignores an item such as `*oops`.
            None => self.spacing.lines = None,
            Some('*') if item == "*" => self.spacing.lines = None,
            Some('m' | 'e' | 'd') if value == "*" => self.spacing.lines = None,
            Some(mode @ ('m' | 'e' | 'd')) => {
                if let Some(factor) = number.filter(|v| *v > 0.0) {
                    self.spacing.lines = Some(LineSpacing { factor: factor.clamp(0.25, 4.0), exact: mode == 'e', at_least: mode == 'd' });
                }
            }
            Some('b') if value == "*" => self.spacing.before = 0.0,
            Some('a') if value == "*" => self.spacing.after = 0.0,
            Some('b') => self.spacing.before = number.unwrap_or(self.spacing.before).max(0.0),
            Some('a') => self.spacing.after = number.unwrap_or(self.spacing.after).max(0.0),
            _ => {}
        }
    }

    fn add_stop(&mut self, stop: Option<f64>, kept: bool) {
        let Some(stop) = stop.filter(|v| *v >= 0.0) else { return };
        self.tab = self.tab.max(stop);
        if kept && self.stops.len() < MAX_TABS {
            self.stops.insert(self.stops.partition_point(|at| *at < stop), stop);
        }
    }

    /// How far the indents and tab stops can push a line's end.
    fn offset(&self) -> f64 {
        (self.left + self.first).max(self.tab) + self.right
    }
}

/// The indents and tab stops of a paragraph.
type Shape = (Indents, Rc<[f64]>);

/// The shape of every paragraph of `s`, whose codes are unescaped. A `\p` code counts for its whole
/// paragraph, the text before it too, so the shapes are known before the lines are wrapped.
fn paragraph_shapes(s: &str) -> std::vec::IntoIter<Shape> {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    let mut paragraph = Paragraph::default();
    let mut open: Shape = Shape::default();
    let mut shapes = Vec::new();
    for token in Tokens::new(s, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') | Token::Char('\n') | Token::Unknown('\n') => shapes.push(open.clone()),
            Token::Argument('p', argument) => {
                // Past the renderer's limit the shape stays, and a copy of its stops would only take memory.
                let kept = paragraph.codes + 1 < MAX_STATES;
                paragraph.read(argument);
                if kept {
                    open = (paragraph.open, paragraph.stops.as_slice().into());
                }
            }
            _ => {}
        }
    }
    shapes.push(open);
    shapes.into_iter()
}

/// The inline format the walker tracks, saved at `{` and restored at `}`.
#[derive(Clone, Copy)]
struct Format {
    height: f64,
    factor: f64,
    /// `\T`: the room of a character, as a factor of its normal advance.
    tracking: f64,
    /// `\A`: the vertical alignment of tolerance stacks.
    valign: u8,
    /// The tangent of the oblique angle, the style's or that of a `\Q`.
    shear: f64,
    underline: bool,
    overline: bool,
}

impl Format {
    /// How wide a character is drawn and spaced: its width factor, and tracking that spreads it.
    fn spread(self) -> f64 {
        self.factor * self.tracking.max(1.0)
    }
}

/// Where the open line of an MTEXT with a wrap width breaks: only before a word that does not fit the
/// rest of its column, as in `fonts/src/mtext/para.rs`. The widths are [`wrap_advance`]'s, so the
/// text wraps to at least the lines the stroke font draws; a wider font can wrap to more.
#[derive(Default)]
struct Wrap {
    /// The wrap width; 0 for none.
    column: f64,
    /// The shapes of the paragraphs after the open one, and its own.
    shapes: std::vec::IntoIter<Shape>,
    indents: Indents,
    stops: Rc<[f64]>,
    /// Where the next word or tab starts; `None` at the start of a paragraph.
    at: Option<f64>,
    /// Whether the open line has a word, and how tall its tallest two words are.
    begun: bool,
    tallest: [f64; 2],
    /// The gap that the width of the last word counts after its last character.
    gap: f64,
    /// The open word: the space before it, its width and its height.
    space: f64,
    word: f64,
    word_tallest: f64,
}

impl Wrap {
    fn room(&self) -> f64 {
        (self.column - self.indents.right).max(0.0)
    }

    /// Where the next word or tab starts.
    fn start(&self) -> f64 {
        self.at.unwrap_or((self.indents.left + self.indents.first).max(0.0))
    }

    /// Start the next paragraph.
    fn next_paragraph(&mut self) {
        let column = self.column;
        let mut shapes = std::mem::take(&mut self.shapes);
        let (indents, stops) = shapes.next().unwrap_or_default();
        *self = Wrap { column, shapes, indents, stops, ..Wrap::default() };
    }

    /// Start the next line of the paragraph, and give the tallest two words of the one it follows.
    fn break_line(&mut self) -> [f64; 2] {
        self.at = Some(self.indents.left);
        self.begun = false;
        std::mem::take(&mut self.tallest)
    }

    /// Put the open word on the line, or on a new one when it does not fit; then the line before is
    /// given back.
    fn place_word(&mut self) -> Option<[f64; 2]> {
        let fits = self.start() + self.space + self.word <= self.room();
        let full = (self.begun && !fits).then(|| self.break_line());
        let space = std::mem::take(&mut self.space);
        self.at = Some(self.start() + if full.is_some() { 0.0 } else { space } + std::mem::take(&mut self.word));
        self.begun = true;
        let word = std::mem::take(&mut self.word_tallest);
        let [first, second] = self.tallest;
        self.tallest = [first.max(word), second.max(first.min(word))];
        full
    }

    /// Move on to the next tab stop, or every `interval` past the last one. A tab past the column
    /// ends a line that has a word; then that line is given back.
    fn place_tab(&mut self, interval: f64) -> Option<[f64; 2]> {
        self.space = 0.0;
        let from = self.start();
        let left = self.indents.left;
        let hang = (from < left).then_some(left);
        let stop = self.stops.iter().copied().find(|stop| *stop > from);
        let to = stop.into_iter().chain(hang).reduce(f64::min).unwrap_or_else(|| ((from / interval).floor() + 1.0) * interval);
        if self.begun && to > self.room() {
            return Some(self.break_line());
        }
        self.at = Some(to);
        None
    }
}

/// The running size of the lines laid out so far, one line at a time, as the renderer lays them out.
struct Lines<'a> {
    base: f64,
    advance: f64,
    spacing: f64,
    exact: bool,
    width: f64,
    widest: f64,
    /// The width of the open word with the tabs before it that can't wrap, and of the widest one so far.
    word: f64,
    widest_word: f64,
    /// Whether the open word has a character or a stack yet.
    in_word: bool,
    /// Tallest drawn run of the open paragraph; 0 until it has drawn something.
    tallest: f64,
    /// How far the open paragraph's stacks reach below their baseline; 0 without any.
    sink: f64,
    /// The height and width factor, multiplied, of the space a following word is preceded by, once the line has a drawn run or a
    /// space after one.
    pending_space: Option<f64>,
    /// Height of the format at the latest drawn run, space or line break: the height an undrawn line takes.
    last: f64,
    /// The height of the lines so far, and the least it is when the text wraps to fewer lines than
    /// counted: the widths [`Wrap`] goes by are not less than the drawn ones.
    total: f64,
    least: f64,
    /// How far ink reaches above the top of the block, and below the last baseline so far.
    rise: f64,
    fall: f64,
    lines: usize,
    /// The lines above the open paragraph.
    above: usize,
    /// The height of the first line.
    first: f64,
    /// The tallest two words of each line of the open paragraph that was wrapped off, and their
    /// heights as counted.
    words: Vec<f64>,
    counted: f64,
    /// Whether the open line has a gap between two words.
    gap: bool,
    attached: bool,
    placed: Option<(f64, f64)>,
    lean_left: f64,
    lean_right: f64,
    /// Whether a line is drawn that no character of the plain text stands for.
    lines_drawn: bool,
    wrap: Wrap,
    columns: ColumnFlow<'a>,
}

impl Lines<'_> {
    /// Room on the open line for a part of the open word.
    fn widen(&mut self, by: f64) {
        self.width += by;
        self.word += by;
        self.widest_word = self.widest_word.max(self.word);
    }

    /// The end of the open word, where the line can wrap; `false` when there is none.
    fn end_word(&mut self) -> bool {
        if self.in_word {
            self.word = 0.0;
            self.wrap_word();
        }
        std::mem::take(&mut self.in_word)
    }

    /// Put the open word on the open line, or wrap the line before it.
    fn wrap_word(&mut self) {
        if self.wrap.column > 0.0
            && let Some(tallest) = self.wrap.place_word()
        {
            self.lay_wrapped(tallest);
        }
    }

    /// How far below the line before it the baseline of a line `own` high is.
    fn pitch(&self, own: f64) -> f64 {
        (if self.exact { self.base } else { own }) * 5.0 / 3.0 * self.spacing
    }

    /// Stack a line, `own` high, under those before it.
    fn lay(&mut self, own: f64) {
        if self.lines == 0 {
            self.first = own;
            self.total = own;
        } else {
            self.total += self.pitch(own);
        }
        self.lines += 1;
    }

    /// Stack a line of a paragraph that wraps, by its tallest two words.
    fn lay_wrapped(&mut self, words: [f64; 2]) {
        self.lay(words[0]);
        self.words.extend(words);
        self.counted += words[0];
    }

    /// How much taller the lines of the open paragraph, which wraps, can be than counted, all
    /// together. The drawn words are no wider than counted, so the words of a counted line are on
    /// at most two drawn lines, and there are no more drawn lines than counted ones: together they
    /// are at most as tall as that many of the tallest two words of each line.
    fn regrouped(&mut self) -> f64 {
        let mut words = std::mem::take(&mut self.words);
        words.sort_unstable_by(|a, b| b.total_cmp(a));
        let lines = words.len() / 2;
        (words.iter().take(lines).sum::<f64>() - std::mem::take(&mut self.counted)).max(0.0)
    }

    /// Stack the last line of a paragraph, whose tallest two words are `last`, and note how far the
    /// paragraph's ink reaches.
    fn lay_paragraph(&mut self, last: [f64; 2], spacing: ParagraphSpacing) {
        let before = self.above;
        let own = last[0];
        self.lay_wrapped(last);
        self.columns.paragraph(&self.words, spacing);
        self.above = self.lines;
        let wrapped = self.lines - before > 1;
        let tallest = self.tallest.max(own);
        // At least one line, the one with the tallest word. It can be the first of the text, which
        // takes its whole height.
        let step = match (before, wrapped) {
            (0, false) => own,
            (0, true) => tallest.min(self.pitch(tallest)),
            _ => self.pitch(tallest),
        };
        let regrouped = self.regrouped();
        if wrapped {
            // What a line's own height adds to its pitch.
            let share = if self.exact { 0.0 } else { self.pitch(1.0) };
            self.total += share * regrouped;
            if before == 0 {
                // The first line, which can be the tallest, takes its whole height.
                self.total += (1.0 - share).max(0.0) * (tallest - self.first).max(0.0);
            }
        }
        self.least += step;
        self.fall -= step;
        if self.tallest > 0.0 {
            self.rise = self.rise.max(tallest * GLYPH_REACH - self.least);
            self.fall = self.fall.max((tallest * DESCENT).max(self.sink));
        }
    }

    /// Keep the widest-glyph allowance for non-ASCII text unless a height limit makes an
    /// extra wrap add a whole column to the box.
    fn wrap_width(&self, c: char) -> f64 {
        if c.is_ascii() || self.columns.has_height_limit { wrap_advance(c).unwrap_or(self.advance) } else { self.advance }
    }

    /// The character `c` (`None`: not one that is measured) at `height` and width `factor`.
    fn word_char(&mut self, c: Option<char>, height: f64, factor: f64) {
        if let Some(space) = self.pending_space.take() {
            // A space is only drawn between two words of a line.
            if self.tallest > 0.0 {
                self.width += space * self.advance;
                self.gap = true;
                self.wrap.space = (space * SPACE_ADVANCE - self.wrap.gap).max(0.0);
            }
        }
        self.widen(height * factor * self.advance);
        self.wrap.word += height * factor * c.map_or(self.advance, |c| self.wrap_width(c));
        self.wrap.gap = height * factor * CHAR_GAP;
        self.wrap.word_tallest = self.wrap.word_tallest.max(height);
        self.tallest = self.tallest.max(height);
        self.last = height;
    }

    /// The ink of a character: its underline or overline, and how far obliquing leans it.
    fn ink(&mut self, format: Format) {
        self.lines_drawn |= format.underline || format.overline;
        let (above, below) = (format.shear * format.height * GLYPH_REACH, format.shear * format.height * DESCENT);
        self.lean_right = self.lean_right.max(above).max(-below);
        self.lean_left = self.lean_left.max(-above).max(below);
    }

    /// A character other than a space or a tab.
    fn drawn_char(&mut self, c: char, format: Format) {
        // A word with Thai text, which breaks between its words too, wraps where it is too wide.
        if matches!(c, '\u{e00}'..='\u{e7f}')
            && self.wrap.word > 0.0
            && self.wrap.word + format.height * format.spread() * self.advance > self.wrap.room() - self.wrap.indents.left
        {
            self.wrap_word();
        }
        self.word_char(Some(c), format.height, format.spread());
        self.in_word = true;
        if is_wide(c) {
            let more = format.height * format.spread() * (WIDE_ADVANCE - self.advance).max(0.0);
            self.widen(more);
            self.wrap.word += more;
        }
        self.ink(format);
    }

    /// A tab: past the last tab stop it moves the text on by up to a whole default interval. A line
    /// can't wrap before its first word, so tabs there carry the word along, past the column too.
    fn tab(&mut self, height: f64) {
        // A tab has no height: lines take that of their characters, and an empty line after the tab
        // that of the text before it.
        let heights = (self.last, self.tallest, self.wrap.word_tallest);
        self.word_char(None, height, 0.0);
        (self.last, self.tallest, self.wrap.word_tallest) = heights;
        let interval = self.base * DEFAULT_TAB;
        self.width += interval;
        if !self.end_word() {
            self.word += interval;
        }
        if self.wrap.column > 0.0
            && let Some(tallest) = self.wrap.place_tab(interval)
        {
            self.lay_wrapped(tallest);
        }
    }

    /// A drawn stack, after its characters, with its separator.
    fn stack(&mut self, format: Format, separator: char) {
        // A bar or a slash takes room of its own, whatever the width factor (`seg_width`).
        let mark = format.height
            * match separator {
                '#' => 0.5,
                '^' => 0.0,
                _ => 0.2,
            };
        self.widen(mark);
        self.wrap.word += mark;
        self.wrap.gap = 0.0;
        self.in_word = true;
        self.lines_drawn |= separator != '^';
        self.ink(format);
        self.sink = self.sink.max(format.height * stack_sink(separator, format.valign));
    }

    /// A space: a row of them is one space, and none at a line start is drawn.
    fn space(&mut self, height: f64, factor: f64) {
        self.last = height;
        self.end_word();
        if self.tallest > 0.0 || self.pending_space.is_some() {
            self.pending_space = Some(height * factor);
        }
    }

    /// Note where the open line, which has drawn something, sits in its column.
    fn place(&mut self, align: Align) {
        let (low, high) = match align {
            Align::Attachment => {
                self.attached = true;
                return;
            }
            // Justified: only a wrapped line is spread, and a wrapping text fills its column anyway.
            Align::Left | Align::Justify => (0.0, 0.0),
            Align::Centre => (0.5, 0.5),
            Align::Right => (1.0, 1.0),
            Align::Distributed => (0.0, if self.gap { 1.0 } else { 0.0 }),
        };
        self.placed = Some(self.placed.map_or((low, high), |(a, b)| (a.min(low), b.max(high))));
    }

    /// The end of a line at a line break in the format of `height`, in the open `paragraph`.
    fn end_line(&mut self, height: f64, paragraph: &Paragraph) {
        self.last = height;
        self.end_word();
        // The lines wrapped off already left the height of the last one.
        let last = if self.wrap.begun {
            self.wrap.tallest
        } else if self.tallest > 0.0 && self.lines == self.above {
            [self.tallest, 0.0]
        } else {
            [height, 0.0]
        };
        self.lay_paragraph(last, paragraph.spacing);
        if self.tallest > 0.0 {
            self.place(paragraph.align);
        }
        self.widest = self.widest.max(self.width);
        (self.width, self.tallest, self.pending_space) = (0.0, 0.0, None);
        (self.sink, self.gap) = (0.0, false);
        (self.word, self.in_word) = (0.0, false);
        self.wrap.next_paragraph();
    }
}

/// What the shared MTEXT walker finds.
struct Walked {
    text: String,
    size: MTextSize,
    lines_drawn: bool,
}

/// The shared MTEXT walker: the plain text, and the size of its runs measured by `setting`.
fn formatted_mtext(s: &str, setting: &MTextSetting<'_>) -> Walked {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens, split_stack};
    let MTextSetting { height: base, advance, line_spacing, line_spacing_exact: exact, width_factor, oblique, column, column_heights } = *setting;
    let base = if base.is_finite() && base > 0.0 { base } else { 1.0 };
    // Relative heights stay within a thousandth to a thousand times the base height.
    let (min_height, max_height) = (base * 1e-3, if (base * 1e3).is_finite() { base * 1e3 } else { f64::MAX });
    // The fonts draw a factor this small at 1.
    let factor = if width_factor.is_finite() && width_factor > 1e-6 { width_factor } else { 1.0 };
    let shear = if oblique.is_finite() { oblique.tan().clamp(-10.0, 10.0) } else { 0.0 };
    let mut format = Format { height: base, factor, tracking: 1.0, valign: 1, shear, underline: false, overline: false };
    let mut saved_formats = Vec::new();
    // Format codes applied so far, counted as the renderer counts its list of formats.
    let mut formats = 1;
    let mut paragraph = Paragraph::default();
    let spacing = if line_spacing.is_finite() && line_spacing > 0.0 { line_spacing.clamp(0.25, 4.0) } else { 1.0 };
    let line_spacing = LineSpacing { factor: spacing, exact, at_least: false };
    let mut lines = Lines {
        base,
        advance,
        spacing,
        exact,
        width: 0.0,
        widest: 0.0,
        word: 0.0,
        widest_word: 0.0,
        in_word: false,
        tallest: 0.0,
        sink: 0.0,
        pending_space: None,
        last: base,
        total: 0.0,
        least: 0.0,
        rise: 0.0,
        fall: 0.0,
        lines: 0,
        above: 0,
        first: 0.0,
        words: Vec::new(),
        counted: 0.0,
        gap: false,
        attached: false,
        placed: None,
        lean_left: 0.0,
        lean_right: 0.0,
        lines_drawn: false,
        wrap: Wrap::default(),
        columns: ColumnFlow::new(&[], base, line_spacing),
    };
    let s = craft_dxf::mtext::unescape_codes(s);
    let s = s.as_ref();
    if column.is_finite() && column > 0.0 {
        lines.wrap.column = column;
        lines.columns = ColumnFlow::new(column_heights, base, line_spacing);
        if s.contains("\\p") {
            lines.wrap.shapes = paragraph_shapes(s);
            lines.wrap.next_paragraph();
        }
    }
    let mut out = String::with_capacity(s.len());
    // The text-reading rules of the renderer: a line feed ends the line, a space is a space, a
    // carriage return is dropped and anything else is drawn.
    let text = |lines: &mut Lines, c: char, format: Format, paragraph: &Paragraph| match c {
        '\r' => {}
        '\n' => lines.end_line(format.height, paragraph),
        ' ' => lines.space(format.height, format.spread()),
        '\t' => lines.tab(format.height),
        _ => lines.drawn_char(c, format),
    };
    for token in Tokens::new(s, StackMode::Plain) {
        // The format a code asks for; `None` when the token is no format code.
        let mut next = None;
        match token {
            Token::Control(c @ ('P' | 'N')) => {
                out.push('\n');
                lines.end_line(format.height, &paragraph);
                lines.columns.force = c == 'N';
            }
            Token::Control('~') => {
                out.push(' ');
                text(&mut lines, '\u{a0}', format, &paragraph);
            }
            Token::Control(c @ ('\\' | '{' | '}')) => {
                out.push(c);
                text(&mut lines, c, format, &paragraph);
            }
            Token::Control(c @ ('L' | 'l')) => next = Some(Format { underline: c == 'L', ..format }),
            Token::Control(c @ ('O' | 'o')) => next = Some(Format { overline: c == 'O', ..format }),
            Token::Argument('p', argument) => paragraph.read(argument),
            Token::Stack(raw) => {
                let stack: String = raw.chars().map(|c| if matches!(c, '^' | '#') { '/' } else { c }).collect();
                if out.chars().last().is_some_and(|c| c.is_ascii_digit()) && stack.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                let shown = stack.trim_end_matches('/');
                out.push_str(shown);
                // An empty stack is still one drawn object.
                let word = lines.wrap.word;
                for _ in shown.chars().chain(shown.is_empty().then_some(' ')) {
                    lines.word_char(None, format.height, format.factor);
                }
                // Where the lines are wrapped, the two texts take their own room, at the stack's scale.
                let (upper, lower, separator) = split_stack(raw);
                let separator = separator.unwrap_or('/');
                let [upper, lower] = [&upper, &lower].map(|text| text.chars().map(|c| lines.wrap_width(c)).sum::<f64>());
                let room = if separator == '#' { upper + lower } else { upper.max(lower) };
                lines.wrap.word = word + room * STACK_SCALE * format.height * format.factor;
                lines.stack(format, separator);
            }
            // An unknown code or a malformed `\U+` / `\M+` is shown as typed:
            // keep the backslash and read the code as text. A trailing lone backslash is dropped.
            Token::Unknown(c) => {
                out.push('\\');
                text(&mut lines, '\\', format, &paragraph);
                if c != '\r' {
                    out.push(c);
                }
                text(&mut lines, c, format, &paragraph);
            }
            Token::Char('\r') => {}
            Token::Char(c) => {
                out.push(c);
                text(&mut lines, c, format, &paragraph);
            }
            Token::Argument(code @ ('H' | 'W' | 'T'), argument) => {
                let argument = argument.trim();
                let relative = argument.strip_suffix(['x', 'X']);
                if let Some(value) = relative.unwrap_or(argument).trim().parse::<f64>().ok().filter(|v| v.is_finite()) {
                    match code {
                        // An absolute height is used as written; a relative one compounds within the bounds.
                        'H' if value > 0.0 && value < 1e6 => {
                            let height = if relative.is_some() { (format.height * value).min(max_height).max(min_height) } else { value };
                            next = Some(Format { height, ..format });
                        }
                        'W' if value > 0.01 && value < 100.0 => {
                            let factor = if relative.is_some() { (format.factor * value).clamp(0.01, 100.0) } else { value };
                            next = Some(Format { factor, ..format });
                        }
                        // The range the renderer holds tracking to (`MIN_TRACKING`, `MAX_TRACKING`).
                        'T' if value > 0.0 => {
                            let tracking = (if relative.is_some() { format.tracking * value } else { value }).clamp(0.75, 4.0);
                            next = Some(Format { tracking, ..format });
                        }
                        _ => {}
                    }
                }
            }
            Token::Argument('Q', argument) => {
                if let Some(angle) = argument.trim().parse::<f64>().ok().filter(|v| v.abs() < 85.0) {
                    next = Some(Format { shear: angle.to_radians().tan().clamp(-10.0, 10.0), ..format });
                }
            }
            Token::Argument('A', argument) => {
                if let Ok(valign @ 0..=2) = argument.trim().parse::<u8>() {
                    next = Some(Format { valign, ..format });
                }
            }
            // Fonts and colours change no measure, but each takes a place in the list of formats.
            Token::Argument('f' | 'F', argument) if argument.split('|').next().is_some_and(|name| !name.trim().is_empty()) => {
                next = Some(format);
            }
            Token::Argument('C', argument) if argument.trim().parse::<u16>().is_ok() => next = Some(format),
            Token::Argument('c', argument) if argument.trim().parse::<u32>().is_ok() => next = Some(format),
            // The renderer saves at most 256 formats; a closing brace restores the latest saved one.
            Token::OpenGroup => {
                if saved_formats.len() < 256 {
                    saved_formats.push(format);
                }
            }
            Token::CloseGroup => {
                if let Some(saved) = saved_formats.pop() {
                    format = saved;
                }
            }
            _ => {}
        }
        if let Some(next) = next
            && formats < MAX_FORMATS
        {
            formats += 1;
            format = next;
        }
    }
    // The last line is always laid out, even when empty; it takes the height of the latest run.
    lines.end_line(lines.last, &paragraph);
    let size = MTextSize {
        width: lines.widest,
        word: lines.widest_word,
        height: lines.total,
        rise: lines.rise,
        fall: lines.fall.max(0.0),
        offset: paragraph.offset(),
        lean_left: lines.lean_left,
        lean_right: lines.lean_right,
        attached: lines.attached,
        placed: lines.placed,
        columns: lines.columns.count(),
    };
    Walked { text: out, size, lines_drawn: lines.lines_drawn }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The columns the estimate counts for `s` in columns 5 wide and `heights` tall, with text 1 high.
    fn columns(s: &str, heights: &[f64], line_spacing: f64, exact: bool) -> usize {
        let setting = MTextSetting {
            height: 1.0,
            advance: 1.0,
            line_spacing,
            line_spacing_exact: exact,
            width_factor: 1.0,
            oblique: 0.0,
            column: 5.0,
            column_heights: heights,
        };
        mtext_size(s, &setting).columns
    }

    /// An unknown spacing item such as `*oops` changes nothing, as in the renderer: only a bare `*`
    /// returns to the entity's spacing.
    #[test]
    fn a_spacing_item_resets_only_when_it_is_a_bare_star() {
        let lines = "AAAAA ".repeat(9);
        // Nine lines in columns 9 high: five fit at the entity's spacing, three at the doubled one.
        assert_eq!(columns(&format!(r"\pxsm2;{lines}"), &[9.0], 1.0, false), 3);
        assert_eq!(columns(&format!(r"\pxsm2;\pxs*oops;{lines}"), &[9.0], 1.0, false), 3);
        assert_eq!(columns(&format!(r"\pxsm2;\pxs*;{lines}"), &[9.0], 1.0, false), 2);
        assert_eq!(columns(&format!(r"\pxsm2;\pxs;{lines}"), &[9.0], 1.0, false), 2);
    }

    /// With exact spacing under the text height, a tall line that starts a column takes its full
    /// height: the count after a paragraph of mixed heights stays at the columns the renderer needs.
    #[test]
    fn exact_spacing_under_the_text_height_keeps_the_columns_after_a_mixed_paragraph() {
        let word = |height: f64, n: usize| format!(r"{{\H{height}x;{}}} ", "A".repeat(n));
        let first: String = [(0.5, 8), (4.0, 1), (0.1, 40), (0.1, 40)].iter().map(|&(h, n)| word(h, n)).collect();
        let next = word(4.0, 1).repeat(11);
        // By the renderer's rules the second paragraph reaches the third column.
        assert!(columns(&format!(r"{first}\P{next}"), &[5.0], 0.25, true) >= 3);
    }

    /// Codes past the renderer's limit change no paragraph, so they take no copy of the tab stops: a
    /// long text of nothing but `\p` codes would otherwise hold one for each.
    #[test]
    fn paragraph_codes_past_the_limit_share_the_last_shape_kept() {
        let shapes: Vec<Shape> = paragraph_shapes(&r"\pi1,t2,4,6;A\P".repeat(MAX_STATES + 5)).collect();
        let [.., kept, past, last, _] = &shapes[..MAX_STATES + 2] else { panic!("{} shapes", shapes.len()) };
        assert!(Rc::ptr_eq(&past.1, &last.1), "two codes past the limit");
        assert!(!Rc::ptr_eq(&shapes[0].1, &kept.1), "two codes before it");
        assert_eq!((last.0.first, &last.1), (kept.0.first, &kept.1));
    }
}
