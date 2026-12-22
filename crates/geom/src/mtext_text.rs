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
/// as tall as its tallest drawn run (overlines and stacked text reach further above and below); the
/// lines are `line_spacing` apart by the renderer's pitch (5/3 of the line's height, or of the entity
/// height when `exact`).
pub fn mtext_size(s: &str, base: f64, advance: f64, line_spacing: f64, exact: bool) -> MTextSize {
    formatted_mtext(s, base, advance, line_spacing, exact).1
}

/// The estimated size of an MTEXT's text: the widest line, the height the lines are stacked over
/// (the renderer's block height), how far the ink rises above the top of that block, and how far it
/// falls below its bottom (descenders, underlines, stacked text). A run rises past the top when a line
/// is taller than the pitch to the line above, as under exact line spacing, or carries an overline or
/// a stack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MTextSize {
    pub width: f64,
    pub height: f64,
    pub rise: f64,
    pub fall: f64,
}

/// How far the deepest stroke-font descender reaches below the baseline, in text heights: 2 grid
/// units under a cap height of 6 (`stroke.rs` in `cadcraft-fonts`, whose `CAP` is 6). It is a copy
/// because `geom` sits below `fonts`. An underline is drawn at 0.2 heights below the baseline
/// (`seg_shape` in `fonts/src/mtext.rs`), so the descent covers it.
const DESCENT: f64 = 2.0 / 6.0;

/// How far an overline (drawn at 1.2) reaches above the baseline, in text heights, with the margin a
/// fraction's upper text has (`seg_shape` in `fonts/src/mtext.rs`).
const DECORATED_REACH: f64 = 1.27;

/// The scale of a stack's upper and lower text (`STACK_SCALE` in `fonts/src/mtext.rs`).
const STACK_SCALE: f64 = 0.7;

/// How far a stack reaches above and below the baseline, in text heights, by its separator and the
/// `\A` alignment, where `seg_shape` in `fonts/src/mtext.rs` puts its upper and lower text: the upper
/// text's top is its baseline plus the stack scale, the lower text may have descenders at that scale.
fn stack_extent(separator: char, valign: u8) -> (f64, f64) {
    let (top, bottom) = match (separator, valign) {
        // A slanted stack: the upper text at 0.4, the lower text and the slash just under the baseline.
        ('#', _) => (0.4, -0.1),
        // A tolerance on the baseline, level with the text, or centred on the line.
        ('^', 0) => (STACK_SCALE + 0.1, 0.0),
        ('^', 2) => (0.0, -STACK_SCALE - 0.1),
        ('^', _) => (0.55, 0.45 - STACK_SCALE),
        // A fraction: the texts 0.12 above and under the bar at 0.45.
        _ => (0.57, 0.33 - STACK_SCALE),
    };
    (top + STACK_SCALE, -bottom + STACK_SCALE * DESCENT)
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
    /// How far the open line's overlines and stacks reach above its baseline; 0 without any.
    reach: f64,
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

    /// A drawn stack at `height`, after its characters, with its separator and `\A` alignment.
    fn stack(&mut self, height: f64, separator: char, valign: u8) {
        let (reach, sink) = stack_extent(separator, valign);
        self.reach = self.reach.max(height * reach);
        self.sink = self.sink.max(height * sink);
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
        // This line's baseline is `total` below the top; its tallest glyphs reach `own` above it.
        if self.tallest > 0.0 {
            self.rise = self.rise.max(own.max(self.reach) - self.total);
            self.deepest = self.deepest.max(self.total + (own * DESCENT).max(self.sink));
        }
        self.widest = self.widest.max(self.width);
        (self.width, self.tallest, self.pending_space) = (0.0, 0.0, None);
        (self.reach, self.sink) = (0.0, 0.0);
    }
}

/// The shared MTEXT walker: the plain text, and the size of its runs for `base` height, a
/// per-character `advance` in heights and the line spacing.
fn formatted_mtext(s: &str, base: f64, advance: f64, line_spacing: f64, exact: bool) -> (String, MTextSize) {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens, split_stack};
    let base = if base.is_finite() && base > 0.0 { base } else { 1.0 };
    // Relative heights stay within a thousandth to a thousand times the base height.
    let (min_height, max_height) = (base * 1e-3, if (base * 1e3).is_finite() { base * 1e3 } else { f64::MAX });
    let (mut height, mut factor, mut over, mut valign) = (base, 1.0, false, 1u8);
    let mut formats = Vec::new();
    let spacing = if line_spacing.is_finite() && line_spacing > 0.0 { line_spacing.clamp(0.25, 4.0) } else { 1.0 };
    let mut lines = Lines {
        base,
        advance,
        spacing,
        exact,
        width: 0.0,
        widest: 0.0,
        tallest: 0.0,
        reach: 0.0,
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
    let text = |lines: &mut Lines, c: char, height: f64, factor: f64, over: bool| match c {
        '\r' => {}
        '\n' => lines.end_line(height),
        ' ' => lines.space(height, factor),
        _ => {
            lines.word_char(height, factor);
            if over {
                lines.reach = lines.reach.max(height * DECORATED_REACH);
            }
        }
    };
    for token in Tokens::new(s, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') => {
                out.push('\n');
                lines.end_line(height);
            }
            Token::Control('~') => {
                out.push(' ');
                text(&mut lines, '\u{a0}', height, factor, over);
            }
            Token::Control(c @ ('\\' | '{' | '}')) => {
                out.push(c);
                text(&mut lines, c, height, factor, over);
            }
            Token::Control('O') => over = true,
            Token::Control('o') => over = false,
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
                text(&mut lines, '\\', height, factor, over);
                if c != '\r' {
                    out.push(c);
                }
                text(&mut lines, c, height, factor, over);
            }
            Token::Char('\r') => {}
            Token::Char(c) => {
                out.push(c);
                text(&mut lines, c, height, factor, over);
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
                    formats.push((height, factor, over, valign));
                }
            }
            Token::CloseGroup => {
                if let Some(saved) = formats.pop() {
                    (height, factor, over, valign) = saved;
                }
            }
            _ => {}
        }
    }
    // The last line is always laid out, even when empty; it takes the height of the latest run.
    lines.end_line(lines.last);
    (out, MTextSize { width: lines.widest, height: lines.total, rise: lines.rise, fall: (lines.deepest - lines.total).max(0.0) })
}
