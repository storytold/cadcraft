//! TCOUNT and TCASE: number many texts at once, and change the case of their letters.
//!
//! Both change what a text says and nothing of how it looks, so they work on the characters a text
//! shows ([`Scan`]) and leave its codes (`%%u`, `\H2x;`, `\pxqc;`, braces) where they are.

mod case;
mod count;

use std::ops::Range;

use cadcraft_doc::{ArcText, Attrib, Drawing, EntityKind, Handle, Insert, MText, MultilineAttrib, Text, mtext_literal};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::blocks::attedit::set_value;
use super::props::LeftOut;
use super::{CommandSpec, table};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![count::spec(), case::spec()]
}

// ---------------- the characters a text shows ----------------

/// How a text is written: with `%%` codes only, or with MTEXT's codes too.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Markup {
    Text,
    MText,
}

/// What a piece of a text is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece {
    /// A character, written as itself, or a letter by its number (`\U+0041`, `%%065`).
    Char,
    /// A character only a code can write (`%%c`, `\~`, `\{`).
    Code,
    /// A letter in a symbol font, where it is the code of a symbol.
    Symbol,
    /// The end of a line.
    Break,
    /// An end of a stacked fraction or the mark between its two parts: the text on the two sides is
    /// not one word.
    Edge,
}

/// One piece of a text: where it is written, and the character it shows.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    at: Range<usize>,
    c: char,
    piece: Piece,
}

/// A text read for what it shows.
#[derive(Debug, Default)]
struct Scan {
    shown: Vec<Shown>,
    /// Where what is shown starts, after the codes before it; for a text that shows nothing, a
    /// place inside its codes.
    lead: usize,
    /// Where what is shown ends, before the codes after it.
    tail: usize,
    /// How many groups are open at `lead`.
    open: usize,
    /// The text ends in a code with no `;` to end it, which would take in what is put after it.
    unended: bool,
}

/// The character of a `\U+XXXX` or `\M+nXXXX` code `s` starts with, and the code's length. In a
/// TEXT a number that is no character is shown as typed.
fn escape(s: &str, markup: Markup) -> Option<(usize, char, Piece)> {
    let hex = |r: Range<usize>| s.get(r).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u32::from_str_radix(h, 16).ok());
    if s.starts_with("\\U+") || (markup == Markup::Text && s.starts_with("\\u+")) {
        let unit = hex(3..7)?;
        return Some(match char::from_u32(unit) {
            Some(c @ ('\\' | '{' | '}')) => (7, c, Piece::Code),
            Some(c) => (7, c, Piece::Char),
            None if markup == Markup::Text => return None,
            None => (7, '\u{fffd}', Piece::Code),
        });
    }
    let double = markup == Markup::MText && s.starts_with("\\M+") && s.as_bytes().get(3).is_some_and(u8::is_ascii_digit);
    (double && hex(4..8).is_some()).then(|| {
        let code: Vec<char> = s.chars().take(8).collect();
        (8, craft_dxf::mif_escape_at(&code, 0).unwrap_or('\u{fffd}'), Piece::Code)
    })
}

/// The font the `\f` or `\F` code `s` starts with switches to; an empty name keeps the font.
fn font_switch(s: &str, markup: Markup) -> Option<&str> {
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    if markup != Markup::MText || !(s.starts_with("\\f") || s.starts_with("\\F")) {
        return None;
    }
    let Some(Token::Argument(_, arg)) = Tokens::new(s, StackMode::Structured).next() else { return None };
    arg.split('|').next().map(str::trim).filter(|name| !name.is_empty())
}

/// The `%%` code `s` starts with: its length, and what it shows (nothing for the codes that turn a
/// line under or over the text on and off). A letter given by its number is a letter as any other.
fn percent(s: &str) -> Option<(usize, Option<(char, Piece)>)> {
    let code = s.strip_prefix("%%")?;
    let c = code.chars().next()?.to_ascii_lowercase();
    Some(match c {
        'd' => (3, Some(('°', Piece::Code))),
        'p' => (3, Some(('±', Piece::Code))),
        'c' => (3, Some(('⌀', Piece::Code))),
        '%' => (3, Some(('%', Piece::Code))),
        'u' | 'o' => (3, None),
        c if c.is_ascii_digit() => {
            let digits: String = code.chars().take(3).take_while(char::is_ascii_digit).collect();
            let c = digits.parse().ok().and_then(char::from_u32).unwrap_or('?');
            (2 + digits.len(), Some((c, if c.is_alphabetic() { Piece::Char } else { Piece::Code })))
        }
        _ => return None,
    })
}

/// Whether `font`, a file or a family as a text style or a `\F` code names it, draws symbols in the
/// place of letters.
fn symbol_font(font: &str) -> bool {
    let file = font.rsplit(['/', '\\']).next().unwrap_or_default().trim().to_ascii_lowercase();
    let name = [".shx", ".ttf"].iter().find_map(|end| file.strip_suffix(end)).unwrap_or(&file);
    ["gdt", "amgdt", "wingding", "wingdng"].iter().any(|start| name.starts_with(start))
        || ["syastro", "symap", "symath", "symeteo", "symusic", "symbol", "webdings"].contains(&name)
}

impl Scan {
    /// Read `s`, whose text style has a symbol font when `symbols`.
    fn new(s: &str, markup: Markup, symbols: bool) -> Scan {
        let mut scan = Scan::default();
        // Whether the font is a symbol font, here and outside each open group.
        let (mut symbols, mut outside) = (symbols, Vec::new());
        let mut first = None;
        let mut depth = 0usize;
        // The end of the last code that is not a closing brace, and the groups open there.
        let mut inside = (0, 0);
        let mut at = 0;
        while let Some(rest) = s.get(at..).filter(|r| !r.is_empty()) {
            let before = scan.shown.len();
            let len = scan.read(rest, at, markup);
            let Some(len) = len else { break };
            match rest.chars().next() {
                Some('{') if markup == Markup::MText => {
                    depth += 1;
                    outside.push(symbols);
                }
                Some('}') if markup == Markup::MText => {
                    depth = depth.saturating_sub(1);
                    symbols = outside.pop().unwrap_or(symbols);
                }
                _ => inside = (at + len, depth),
            }
            if let Some(font) = font_switch(rest, markup) {
                symbols = symbol_font(font);
            }
            if symbols {
                let new = scan.shown.iter_mut().skip(before);
                new.filter(|p| p.piece == Piece::Char && p.c.is_alphabetic()).for_each(|p| p.piece = Piece::Symbol);
            }
            if scan.shown.get(before..).is_some_and(|new| new.iter().any(|p| p.piece != Piece::Break)) {
                if first.is_none() {
                    first = Some(at);
                    scan.open = depth;
                }
                scan.tail = at + len;
            }
            at += len;
        }
        match first {
            Some(f) => scan.lead = f,
            None => (scan.lead, scan.tail, scan.open) = (inside.0, inside.0, inside.1),
        }
        scan
    }

    /// Read the piece or code `rest` (at `at` in the text) starts with; its length, or none for a
    /// lone backslash at the end.
    fn read(&mut self, rest: &str, at: usize, markup: Markup) -> Option<usize> {
        use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
        if let Some((len, c, piece)) = escape(rest, markup) {
            self.push(at, len, c, piece);
            return Some(len);
        }
        if let Some((len, c)) = percent(rest) {
            if let Some((c, piece)) = c {
                self.push(at, len, c, piece);
            }
            return Some(len);
        }
        let plain = |c: char| if c == '\n' { Piece::Break } else { Piece::Char };
        if markup == Markup::Text {
            let c = rest.chars().next()?;
            self.push(at, c.len_utf8(), c, plain(c));
            return Some(c.len_utf8());
        }
        // An argument runs to its semicolon, or to the end of a text without one.
        let ended = |arg: &str| rest.get(2 + arg.len()..).is_some_and(|r| r.starts_with(';'));
        Some(match Tokens::new(rest, StackMode::Structured).next()? {
            Token::Char(c) => {
                self.push(at, c.len_utf8(), c, plain(c));
                c.len_utf8()
            }
            Token::OpenGroup | Token::CloseGroup => 1,
            Token::Control(c) => {
                match c {
                    'P' | 'N' => self.push(at, 2, '\n', Piece::Break),
                    '~' => self.push(at, 2, '\u{a0}', Piece::Code),
                    '\\' | '{' | '}' => self.push(at, 2, c, Piece::Code),
                    _ => {}
                }
                2
            }
            Token::Argument(_, arg) => {
                self.unended = !ended(arg);
                2 + arg.len() + usize::from(ended(arg))
            }
            Token::Stack(raw) => {
                self.push(at, 0, ' ', Piece::Edge);
                self.read_stack(raw, at + 2);
                self.unended = !ended(raw);
                let len = 2 + raw.len() + usize::from(ended(raw));
                self.push(at + len, 0, ' ', Piece::Edge);
                len
            }
            // Shown as typed, and with its letter in the other case it could be a code.
            Token::Unknown(c) => {
                self.push(at, 1, '\\', Piece::Code);
                self.push(at + 1, c.len_utf8(), c, Piece::Code);
                1 + c.len_utf8()
            }
        })
    }

    /// Read the stacked fraction `raw` (at `at` in the text) in the order it is drawn: characters
    /// given by their number first, then the first `/`, `#` or `^` without a backslash, which only
    /// says how the two parts are stacked ([`craft_dxf::mtext_tokens::split_stack`]), then the codes
    /// in each part as they read without their backslashes.
    fn read_stack(&mut self, raw: &str, at: usize) {
        let mut parts: (Vec<Shown>, Vec<Shown>) = Default::default();
        let mut mark = None;
        let mut i = 0;
        while let Some(rest) = raw.get(i..) {
            let mut chars = rest.chars();
            let Some(c) = chars.next() else { break };
            let (len, c, piece) = if let Some(code) = escape(rest, Markup::MText) {
                code
            } else if c == '\\' {
                let Some(c) = chars.next() else { break };
                (1 + c.len_utf8(), c, if c.is_alphabetic() { Piece::Char } else { Piece::Code })
            } else {
                (c.len_utf8(), c, Piece::Char)
            };
            let shown = Shown { at: at + i..at + i + len, c, piece };
            if mark.is_some() {
                parts.1.push(shown);
            } else if piece == Piece::Char && matches!(c, '/' | '#' | '^') {
                mark = Some(Shown { piece: Piece::Edge, ..shown });
            } else {
                parts.0.push(shown);
            }
            i += len;
        }
        self.read_part(&parts.0);
        self.shown.extend(mark);
        self.read_part(&parts.1);
    }

    /// Read one part of a stacked fraction, given as the characters its codes are read from.
    fn read_part(&mut self, part: &[Shown]) {
        let text: String = part.iter().map(|p| p.c).collect();
        let mut rest = text.as_str();
        let mut left = part.iter();
        while let Some(p) = left.next() {
            let code = escape(rest, Markup::Text).map(|(len, c, piece)| (len, Some((c, piece)))).or_else(|| percent(rest));
            let Some((len, shows)) = code else {
                rest = rest.get(p.c.len_utf8()..).unwrap_or_default();
                self.shown.push(p.clone());
                continue;
            };
            // A code is all ASCII: as many characters as bytes.
            rest = rest.get(len..).unwrap_or_default();
            let end = left.by_ref().take(len.saturating_sub(1)).last().unwrap_or(p).at.end;
            if let Some((c, piece)) = shows {
                self.shown.push(Shown { at: p.at.start..end, c, piece });
            }
        }
    }

    fn push(&mut self, at: usize, len: usize, c: char, piece: Piece) {
        self.shown.push(Shown { at: at..at + len, c, piece });
    }

    /// Whether the text shows nothing but spaces.
    fn blank(&self) -> bool {
        self.shown.iter().all(|p| p.piece == Piece::Break || (p.piece == Piece::Char && p.c.is_whitespace()))
    }

    /// `s`, the text read, with each piece written as `new` gives for it, by its place in `shown`.
    fn rewrite(&self, s: &str, new: impl Fn(usize) -> Option<String>) -> String {
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for (i, p) in self.shown.iter().enumerate() {
            if let Some(n) = new(i) {
                out.push_str(s.get(last..p.at.start).unwrap_or_default());
                out.push_str(&n);
                last = p.at.end;
            }
        }
        out.push_str(s.get(last..).unwrap_or_default());
        out
    }
}

// ---------------- the texts of an object ----------------

/// One text of an object that can be changed.
enum Slot<'a> {
    /// Single-line text: a TEXT or an attribute, with the multiline text of a multiline one.
    Single(&'a mut Text, Option<&'a mut MultilineAttrib>),
    Multi(&'a mut MText),
    Arc(&'a mut ArcText),
    /// The text of a dimension or a table cell.
    Raw(&'a mut String),
}

impl Slot<'_> {
    /// The text style the text names, for a text with a style of its own.
    fn style(&self) -> Option<&str> {
        match self {
            Slot::Single(_, Some(m)) => Some(&m.mtext.style),
            Slot::Single(t, None) => Some(&t.style),
            Slot::Multi(m) => Some(&m.style),
            Slot::Arc(t) => Some(&t.style),
            Slot::Raw(_) => None,
        }
    }

    /// Change the text to what `f` gives for it; whether it changed.
    fn edit(self, f: impl FnOnce(&str, Markup) -> Option<String>) -> bool {
        let change = |t: &mut String, markup| match f(t, markup).filter(|n| n != t) {
            Some(n) => {
                *t = n;
                true
            }
            None => false,
        };
        match self {
            Slot::Raw(t) => change(t, Markup::MText),
            Slot::Multi(m) => change(&mut m.contents, Markup::MText),
            Slot::Arc(t) => change(&mut t.value, Markup::Text),
            Slot::Single(t, Some(m)) => {
                // A value edited since the multiline text was read stands in for it.
                let mut contents = if t.value == m.read_as { m.mtext.contents.clone() } else { mtext_literal(&t.value) };
                if !change(&mut contents, Markup::MText) {
                    return false;
                }
                m.read_as = cadcraft_fonts::plain_mtext(&contents);
                m.mtext.contents = contents;
                set_value(t, m.read_as.clone());
                true
            }
            Slot::Single(t, None) => {
                let mut value = t.value.clone();
                let changed = change(&mut value, Markup::Text);
                if changed {
                    set_value(t, value);
                }
                changed
            }
        }
    }

    /// The point the text is placed by and its height, for a text with a place of its own.
    fn place(&self) -> Option<(Vec2, f64)> {
        match self {
            Slot::Single(_, Some(m)) => Some((m.mtext.insert.xy(), m.mtext.height)),
            Slot::Single(t, None) => Some((t.justify_point(), t.height)),
            Slot::Multi(m) => Some((m.insert.xy(), m.height)),
            Slot::Arc(t) => Some((t.geom_arc().mid_point(), t.height)),
            Slot::Raw(_) => None,
        }
    }
}

/// The attributes of `ins` that are drawn and can be changed, each with its tag: not the constant
/// ones nor those hidden with their definition by a visibility state, and none at all when ATTMODE
/// (`attmode`) shows none. The invisible ones count only when ATTMODE shows them.
fn attributes(ins: &mut Insert, attmode: i64) -> impl Iterator<Item = (&str, Slot<'_>)> {
    ins.attribs
        .iter_mut()
        .filter(move |a| !a.constant && drawn(a, attmode))
        .map(|a| (a.tag.as_str(), Slot::Single(&mut a.text, a.multiline.as_mut())))
}

/// The attribute of `ins` with this tag, though it is not drawn; one that is drawn comes first.
fn tagged<'a>(ins: &'a mut Insert, tag: &str, attmode: i64) -> Option<Slot<'a>> {
    let with_tag = ins.attribs.iter_mut().filter(|a| !a.constant && a.tag.eq_ignore_ascii_case(tag));
    with_tag.min_by_key(|a| !drawn(a, attmode)).map(|a| Slot::Single(&mut a.text, a.multiline.as_mut()))
}

/// Whether a reference's attribute is drawn: as the renderer has it, ATTMODE 0 shows none and 1 the
/// visible ones, 2 the invisible ones too, and one hidden by a visibility state is never drawn.
pub(super) fn drawn(a: &Attrib, attmode: i64) -> bool {
    !a.modes.hidden && cadcraft_render::attribute_shown(a.invisible, attmode)
}

/// ATTMODE, which says what attributes are drawn.
pub(super) fn attmode_of(d: &Drawing) -> i64 {
    d.header.i64("ATTMODE", 1)
}

/// Put the changed objects in the drawing, as one step of the session's undo.
fn commit(s: &mut Session, edits: Vec<(Handle, EntityKind)>) -> Result<()> {
    if edits.is_empty() {
        // `doc_mut` would record an empty undo step.
        return Ok(());
    }
    let tables: Vec<Handle> = edits.iter().filter(|(_, k)| matches!(k, EntityKind::Table(_))).map(|(h, _)| *h).collect();
    let d = s.doc_mut()?;
    for (h, k) in edits {
        d.modify_entity(h, |e| e.kind = k)?;
    }
    if !tables.is_empty() {
        // A formula may read a cell that changed.
        table::recalc(s, Some(tables))?;
    }
    Ok(())
}

/// The result of a command that changed `changed` objects and passed over `ignored`.
fn result(changed: usize, ignored: usize, left_out: &LeftOut) -> Value {
    let mut r = json!({ "changed": changed, "ignored": ignored });
    left_out.add_to(&mut r, changed);
    r
}

/// Say at the command line what the command `name` did.
fn report(s: &mut Session, name: &str, r: &Value) {
    match r["changed"].as_u64() {
        Some(1) => s.echo("1 object changed."),
        Some(n) if n > 0 => s.echo(format!("{n} objects changed.")),
        _ => s.echo(format!("{name}: no text objects changed.")),
    }
    if let Some(m) = r["message"].as_str() {
        s.echo(m.to_string());
    }
    s.set_selection(Vec::new());
}
