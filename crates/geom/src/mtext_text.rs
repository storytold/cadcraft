//! MTEXT inline-format helpers shared by the crates above the geometry layer.

/// Whether an MTEXT's contents show nothing: empty, or only spaces, paragraph breaks and formatting
/// codes. Text without codes is checked as it is, without allocating.
pub fn is_blank_mtext(s: &str) -> bool {
    let blank = |s: &str| s.chars().all(char::is_whitespace);
    blank(s) || (s.contains(['\\', '{', '}']) && blank(&plain_mtext(s)))
}

/// Strip MTEXT formatting codes to plain text with `\n` paragraph breaks.
/// Stacked fractions `\S1/2;` become `1/2`; `\~` is a space; braces are dropped.
pub fn plain_mtext(s: &str) -> String {
    formatted_mtext(s, 1.0, 0.0, 1.0, false).0
}

/// Approximate the unwrapped `(width, height)` of the text an MTEXT shows, following the rules
/// `cadcraft_fonts::layout_mtext_with` lays it out by. Every drawn character advances `advance`
/// text heights at its own height and width factor, so inline `\H` and `\W` codes (absolute or
/// relative, nested groups restored at their closing brace) scale the run that follows them.
/// Spaces that are not drawn (at a line start, or the extra ones in a row) take no room. A line is
/// as tall as its tallest drawn run (tall glyphs, overlines and stacked text reach further above it,
/// descenders and stacked text below); the lines are `line_spacing` apart by the renderer's pitch
/// (5/3 of the line's height, or of the entity height when `exact`). `\T` tracking and the text
/// style's width factor are not measured.
pub fn mtext_size(s: &str, base: f64, advance: f64, line_spacing: f64, exact: bool) -> MTextSize {
    formatted_mtext(s, base, advance, line_spacing, exact).1
}

/// The estimated size of an MTEXT's text: the widest line, the height the lines are stacked over
/// (the renderer's block height), how far the ink rises above the top of that block, and how far it
/// falls below its bottom (descenders, underlines, stacked text). A drawn line's glyphs, overlines and
/// stacks can reach above its height, so the first line rises past the top. `offset` is how far
/// paragraph indents and tab stops (drawing units) can push a line's end beyond `width`, and
/// `aligned` whether a `\p` code sets a paragraph's alignment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MTextSize {
    pub width: f64,
    pub height: f64,
    pub rise: f64,
    pub fall: f64,
    pub offset: f64,
    pub aligned: bool,
}

/// How far the deepest stroke-font descender reaches below the baseline, in text heights: 2 grid
/// units under a cap height of 6 (`stroke.rs` in `cadcraft-fonts`, whose `CAP` is 6). It is a copy
/// because `geom` sits below `fonts`. An underline is drawn at 0.2 heights below the baseline
/// (`seg_shape` in `fonts/src/mtext.rs`), so the descent covers it.
const DESCENT: f64 = 2.0 / 6.0;

/// How far the tallest stroke-font glyph (a capital with a circumflex, 9 grid units) reaches above
/// the baseline, in text heights. It also covers an overline (drawn at 1.2) and a stack's upper text.
const GLYPH_REACH: f64 = 1.5;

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

/// What the `\p` codes of an MTEXT can do to a line, the largest over all of them: the indents and
/// tab stops that push it right, and whether one sets the alignment. Items are read as
/// `ParaProps::apply` in `fonts/src/mtext/para.rs` reads them.
#[derive(Default)]
struct Paragraph {
    first: f64,
    left: f64,
    right: f64,
    tab: f64,
    aligned: bool,
}

impl Paragraph {
    fn read(&mut self, argument: &str) {
        let units = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.abs() <= MAX_UNITS).map_or(0.0, |v| v.max(0.0));
        let argument = argument.trim();
        let mut in_tabs = false;
        for item in argument.strip_prefix('x').unwrap_or(argument).split(',').map(str::trim) {
            let mut chars = item.chars();
            let Some(key) = chars.next() else { continue };
            let rest = chars.as_str();
            match key {
                'c' | 'r' | 'd' if in_tabs => self.tab = self.tab.max(units(rest)),
                '0'..='9' | '.' | '-' if in_tabs => self.tab = self.tab.max(units(item)),
                't' => {
                    in_tabs = true;
                    self.tab = self.tab.max(units(rest.trim().trim_start_matches(['c', 'r', 'd'])));
                }
                _ => {
                    in_tabs = false;
                    match key {
                        'i' => self.first = self.first.max(units(rest)),
                        'l' => self.left = self.left.max(units(rest)),
                        'r' => self.right = self.right.max(units(rest)),
                        'q' => self.aligned |= matches!(rest.chars().next(), Some('l' | 'c' | 'r' | 'j' | 'd')),
                        _ => {}
                    }
                }
            }
        }
    }

    /// How far the indents and tab stops can push a line's end.
    fn offset(&self) -> f64 {
        (self.left + self.first).max(self.tab) + self.right
    }
}

/// The running size of the lines laid out so far, one line at a time, as the renderer lays them out.
struct Lines {
    base: f64,
    advance: f64,
    spacing: f64,
    exact: bool,
    width: f64,
    widest: f64,
    /// Tallest drawn run of the open line; 0 until it has drawn something.
    tallest: f64,
    /// How far the open line's stacks reach below its baseline; 0 without any.
    sink: f64,
    /// The width of the space a following word is preceded by, once the line has a drawn run or a
    /// space after one.
    pending_space: Option<f64>,
    /// Height of the format at the latest drawn run, space or line break: the height an undrawn line takes.
    last: f64,
    total: f64,
    rise: f64,
    /// The deepest reach of a drawn line's ink below the top of the block.
    deepest: f64,
    lines: usize,
}

impl Lines {
    /// A drawn character at `height` and width `factor`.
    fn word_char(&mut self, height: f64, factor: f64) {
        if let Some(space) = self.pending_space.take() {
            // A space is only drawn between two words of a line.
            if self.tallest > 0.0 {
                self.width += space;
            }
        }
        self.width += height * factor * self.advance;
        self.tallest = self.tallest.max(height);
        self.last = height;
    }

    /// A tab: past the last tab stop it moves the text on by up to a whole default interval.
    fn tab(&mut self, height: f64) {
        self.word_char(height, 0.0);
        self.width += self.base * DEFAULT_TAB;
    }

    /// A drawn stack at `height`, after its characters, with its separator and `\A` alignment.
    fn stack(&mut self, height: f64, separator: char, valign: u8) {
        self.sink = self.sink.max(height * stack_sink(separator, valign));
    }

    /// A space: a row of them is one space, and none at a line start is drawn.
    fn space(&mut self, height: f64, factor: f64) {
        self.last = height;
        if self.tallest > 0.0 || self.pending_space.is_some() {
            self.pending_space = Some(height * factor * self.advance);
        }
    }

    /// The end of a line at a line break in the format of `height`.
    fn end_line(&mut self, height: f64) {
        self.last = height;
        let own = if self.tallest > 0.0 { self.tallest } else { height };
        self.total += if self.lines == 0 {
            own
        } else if self.exact {
            self.base * 5.0 / 3.0 * self.spacing
        } else {
            own * 5.0 / 3.0 * self.spacing
        };
        self.lines += 1;
        // This line's baseline is `total` below the top; its glyphs can reach above its height.
        if self.tallest > 0.0 {
            self.rise = self.rise.max(own * GLYPH_REACH - self.total);
            self.deepest = self.deepest.max(self.total + (own * DESCENT).max(self.sink));
        }
        self.widest = self.widest.max(self.width);
        (self.width, self.tallest, self.pending_space) = (0.0, 0.0, None);
        self.sink = 0.0;
    }
}

/// The shared MTEXT walker: the plain text, and the size of its runs for `base` height, a
/// per-character `advance` in heights and the line spacing.
fn formatted_mtext(s: &str, base: f64, advance: f64, line_spacing: f64, exact: bool) -> (String, MTextSize) {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens, split_stack};
    let base = if base.is_finite() && base > 0.0 { base } else { 1.0 };
    // Relative heights stay within a thousandth to a thousand times the base height.
    let (min_height, max_height) = (base * 1e-3, if (base * 1e3).is_finite() { base * 1e3 } else { f64::MAX });
    let (mut height, mut factor, mut valign) = (base, 1.0, 1u8);
    let mut formats = Vec::new();
    let mut paragraph = Paragraph::default();
    let spacing = if line_spacing.is_finite() && line_spacing > 0.0 { line_spacing.clamp(0.25, 4.0) } else { 1.0 };
    let mut lines = Lines {
        base,
        advance,
        spacing,
        exact,
        width: 0.0,
        widest: 0.0,
        tallest: 0.0,
        sink: 0.0,
        pending_space: None,
        last: base,
        total: 0.0,
        rise: 0.0,
        deepest: 0.0,
        lines: 0,
    };
    let s = craft_dxf::mtext::unescape_codes(s);
    let s = s.as_ref();
    let mut out = String::with_capacity(s.len());
    // The text-reading rules of the renderer: a line feed ends the line, a space is a space, a
    // carriage return is dropped and anything else is drawn.
    let text = |lines: &mut Lines, c: char, height: f64, factor: f64| match c {
        '\r' => {}
        '\n' => lines.end_line(height),
        ' ' => lines.space(height, factor),
        '\t' => lines.tab(height),
        _ => lines.word_char(height, factor),
    };
    for token in Tokens::new(s, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') => {
                out.push('\n');
                lines.end_line(height);
            }
            Token::Control('~') => {
                out.push(' ');
                text(&mut lines, '\u{a0}', height, factor);
            }
            Token::Control(c @ ('\\' | '{' | '}')) => {
                out.push(c);
                text(&mut lines, c, height, factor);
            }
            Token::Argument('p', argument) => paragraph.read(argument),
            Token::Argument('A', argument) => {
                if let Ok(v @ 0..=2) = argument.trim().parse::<u8>() {
                    valign = v;
                }
            }
            Token::Stack(raw) => {
                let stack: String = raw.chars().map(|c| if matches!(c, '^' | '#') { '/' } else { c }).collect();
                if out.chars().last().is_some_and(|c| c.is_ascii_digit()) && stack.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                let shown = stack.trim_end_matches('/');
                out.push_str(shown);
                // An empty stack is still one drawn object.
                for _ in shown.chars().chain(shown.is_empty().then_some(' ')) {
                    lines.word_char(height, factor);
                }
                lines.stack(height, split_stack(raw).2.unwrap_or('/'), valign);
            }
            // An unknown code or a malformed `\U+` / `\M+` is shown as typed:
            // keep the backslash and read the code as text. A trailing lone backslash is dropped.
            Token::Unknown(c) => {
                out.push('\\');
                text(&mut lines, '\\', height, factor);
                if c != '\r' {
                    out.push(c);
                }
                text(&mut lines, c, height, factor);
            }
            Token::Char('\r') => {}
            Token::Char(c) => {
                out.push(c);
                text(&mut lines, c, height, factor);
            }
            Token::Argument(code @ ('H' | 'W'), argument) => {
                let argument = argument.trim();
                let relative = argument.strip_suffix(['x', 'X']);
                if let Some(value) = relative.unwrap_or(argument).trim().parse::<f64>().ok().filter(|v| v.is_finite()) {
                    match code {
                        // An absolute height is used as written; a relative one compounds within the bounds.
                        'H' if value > 0.0 && value < 1e6 => {
                            height = if relative.is_some() { (height * value).min(max_height).max(min_height) } else { value };
                        }
                        'W' if value > 0.01 && value < 100.0 => {
                            factor = if relative.is_some() { (factor * value).clamp(0.01, 100.0) } else { value };
                        }
                        _ => {}
                    }
                }
            }
            // The renderer saves at most 256 formats; a closing brace restores the latest saved one.
            Token::OpenGroup => {
                if formats.len() < 256 {
                    formats.push((height, factor, valign));
                }
            }
            Token::CloseGroup => {
                if let Some(saved) = formats.pop() {
                    (height, factor, valign) = saved;
                }
            }
            _ => {}
        }
    }
    // The last line is always laid out, even when empty; it takes the height of the latest run.
    lines.end_line(lines.last);
    let size = MTextSize {
        width: lines.widest,
        height: lines.total,
        rise: lines.rise,
        fall: (lines.deepest - lines.total).max(0.0),
        offset: paragraph.offset(),
        aligned: paragraph.aligned,
    };
    (out, size)
}
