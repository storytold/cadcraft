//! The model behind the in-place MTEXT editor: MTEXT contents as plain text with a format per
//! character and the properties of each paragraph, so a text box can show and change bold,
//! italic, underline, font, height, colour, indents and tabs and hand back MTEXT contents.
//!
//! Codes the editor has no control for (stacked fractions `\S`, `\W`, `\T`, `\Q`, `\A`, column
//! breaks `\N`, non-breaking spaces …) are kept as opaque *atoms*: one placeholder character in
//! the text ([`ATOM_BASE`] + n) that [`Formatted::to_contents`] writes back as the original
//! code, so opening and closing the editor never loses them.

use cadcraft_fonts::ParaProps;
pub use cadcraft_fonts::{ListStyle, MTextColor, ParaAlign, TabKind};

/// Largest paragraph indent or tab stop, in drawing units.
const MAX_INDENT: f64 = 1e6;

/// First placeholder character of the opaque codes (Unicode private use area).
pub const ATOM_BASE: u32 = 0xE000;
/// Most atoms one text keeps; further codes are dropped.
const MAX_ATOMS: usize = 1000;
/// Longest text the editor takes (characters).
pub const MAX_CHARS: usize = 100_000;
/// Most paragraphs.
const MAX_PARAS: usize = 20_000;

/// Formatting of one character.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharFmt {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub overline: bool,
    /// Font family set inline (`\f`); `None`: the text style's.
    pub font: Option<String>,
    /// Absolute character height set inline (`\H`); `None`: the text's.
    pub height: Option<f64>,
    /// The inline height was set relative to the text's own (`\H2x;`): this multiplier, written
    /// back as it was so the part keeps scaling with the text's height.
    pub height_rel: Option<f64>,
    /// Colour set inline (`\C`, `\c`); `None`: the entity's (ByLayer/ByBlock).
    pub color: Option<MTextColor>,
}

/// A character format switch of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Bold,
    Italic,
    Underline,
    Overline,
}

impl CharFmt {
    fn flag(&self, f: Flag) -> bool {
        match f {
            Flag::Bold => self.bold,
            Flag::Italic => self.italic,
            Flag::Underline => self.underline,
            Flag::Overline => self.overline,
        }
    }

    fn set_flag(&mut self, f: Flag, on: bool) {
        match f {
            Flag::Bold => self.bold = on,
            Flag::Italic => self.italic = on,
            Flag::Underline => self.underline = on,
            Flag::Overline => self.overline = on,
        }
    }
}

/// MTEXT contents as editable text.
#[derive(Clone, Debug, PartialEq)]
pub struct Formatted {
    /// The text, paragraphs separated by `\n`; atoms are placeholders.
    text: String,
    /// One format per character of `text`.
    fmt: Vec<CharFmt>,
    /// One per paragraph (`\n` count + 1).
    paras: Vec<ParaProps>,
    /// The original code of each atom.
    atoms: Vec<String>,
    /// The font family bold and italic runs are written with when no font was set inline
    /// (`\fFamily|b1;`): the text style's.
    pub base_font: String,
}

impl Default for Formatted {
    fn default() -> Self {
        Formatted { text: String::new(), fmt: Vec::new(), paras: vec![ParaProps::default()], atoms: Vec::new(), base_font: "Arial".into() }
    }
}

fn arg_end(chars: &[char], from: usize) -> usize {
    let mut j = from;
    while chars.get(j).is_some_and(|c| *c != ';') {
        j += 1;
    }
    j
}

impl Formatted {
    /// Parse MTEXT contents. Never fails: what isn't understood is kept as atoms or dropped.
    pub fn from_contents(contents: &str) -> Formatted {
        Self::from_contents_with_height(contents, None)
    }

    /// [`Self::from_contents`] for a text `height` high: a relative height code (`\H2x;`) with no
    /// inline height before it scales that one instead of being dropped.
    pub fn from_contents_with_height(contents: &str, height: Option<f64>) -> Formatted {
        Self::parse(contents, height).0
    }

    /// Whether the editor holds all of `contents`: past [`MAX_CHARS`] characters, [`MAX_PARAS`]
    /// paragraphs or [`MAX_ATOMS`] kept codes the rest would be dropped, and saving would lose it.
    pub fn fits(contents: &str) -> bool {
        Self::parse(contents, None).1
    }

    /// Whether `edited`, what the editor gives back for `original` (a text `height` high), is the
    /// text as it was: the same, or what opening it and pressing OK without an edit gives (a
    /// non-canonical `{\fArial|b1;first}` comes back written another way).
    pub fn leaves_unchanged(original: &str, height: Option<f64>, edited: &str) -> bool {
        edited == original || edited == Self::from_contents_with_height(original, height).to_contents()
    }

    /// The parse, and whether it took in all of `contents`.
    fn parse(contents: &str, height: Option<f64>) -> (Formatted, bool) {
        let mut f = Formatted::default();
        let chars: Vec<char> = contents.chars().collect();
        let mut stack: Vec<CharFmt> = Vec::new();
        let mut cur = CharFmt::default();
        let mut props = ParaProps::default();
        f.paras = vec![props.clone()];
        // Cleared when a paragraph, a kept code or a nesting level doesn't fit.
        let mut whole = true;
        // Groups opened past the 64 levels kept: their closing braces pop nothing.
        let mut unkept = 0usize;
        let mut i = 0;
        while let Some(&c) = chars.get(i) {
            // Braces after the last character the editor holds add no text.
            if f.fmt.len() >= MAX_CHARS && !matches!(c, '{' | '}' | '\r') {
                return (f, false);
            }
            match c {
                '{' => {
                    if stack.len() < 64 {
                        stack.push(cur.clone());
                    } else {
                        unkept = unkept.saturating_add(1);
                        whole = false;
                    }
                    i += 1;
                }
                '}' => {
                    if unkept > 0 {
                        unkept -= 1;
                    } else if let Some(p) = stack.pop() {
                        cur = p;
                    }
                    i += 1;
                }
                '\r' => i += 1,
                '\n' => {
                    if f.paras.len() < MAX_PARAS {
                        f.push_char('\n', &cur);
                        f.paras.push(props.clone());
                    } else {
                        whole = false;
                    }
                    i += 1;
                }
                '\\' => {
                    let code = chars.get(i + 1).copied();
                    i += 2;
                    match code {
                        None => {}
                        Some('P') if f.paras.len() < MAX_PARAS => {
                            f.push_char('\n', &cur);
                            f.paras.push(props.clone());
                        }
                        Some('P') => whole = false,
                        Some(c @ ('\\' | '{' | '}')) => f.push_char(c, &cur),
                        Some('L') => cur.underline = true,
                        Some('l') => cur.underline = false,
                        Some('O') => cur.overline = true,
                        Some('o') => cur.overline = false,
                        Some(k @ ('f' | 'F' | 'H' | 'C' | 'c' | 'p')) => {
                            let end = arg_end(&chars, i);
                            let a: String = chars.get(i..end).unwrap_or_default().iter().collect();
                            i = end + 1;
                            match k {
                                'f' | 'F' => apply_font(&mut cur, &a),
                                'H' => apply_height(&mut cur, &a, height),
                                'C' => {
                                    cur.color = a.trim().parse::<u16>().ok().and_then(|v| (v > 0 && v < 256).then_some(MTextColor::Aci(v)));
                                }
                                'c' => {
                                    if let Ok(v) = a.trim().parse::<u32>() {
                                        cur.color = Some(MTextColor::Rgb(v & 0xFF_FFFF));
                                    }
                                }
                                _ => {
                                    props.apply(&a);
                                    if let Some(p) = f.paras.last_mut() {
                                        *p = props.clone();
                                    }
                                }
                            }
                        }
                        Some(k) => {
                            // Any other code is kept verbatim: the ones with an argument up to
                            // their `;`, the others alone.
                            let mut code = format!("\\{k}");
                            if !matches!(k, '~' | 'K' | 'k' | 'N') {
                                let end = arg_end(&chars, i);
                                code.extend(chars.get(i..=end.min(chars.len().saturating_sub(1))).unwrap_or_default().iter());
                                i = end + 1;
                            }
                            whole &= f.atoms.len() < MAX_ATOMS;
                            f.push_atom(code, &cur);
                        }
                    }
                }
                _ => {
                    f.push_char(c, &cur);
                    i += 1;
                }
            }
        }
        (f, whole)
    }

    fn push_char(&mut self, c: char, fmt: &CharFmt) {
        self.text.push(c);
        self.fmt.push(fmt.clone());
    }

    fn push_atom(&mut self, code: String, fmt: &CharFmt) {
        if self.atoms.len() >= MAX_ATOMS {
            return;
        }
        let ch = char::from_u32(ATOM_BASE + self.atoms.len() as u32).unwrap_or('\u{FFFD}');
        self.atoms.push(code);
        self.push_char(ch, fmt);
    }

    /// The text as the editor shows it.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Number of characters.
    pub fn len(&self) -> usize {
        self.fmt.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fmt.is_empty()
    }

    /// Number of paragraphs.
    pub fn paragraph_count(&self) -> usize {
        self.paras.len()
    }

    /// Format of character `i` (the last one past the end, the default for no text).
    pub fn fmt_at(&self, i: usize) -> CharFmt {
        self.fmt.get(i).or(self.fmt.last()).cloned().unwrap_or_default()
    }

    /// The paragraph character `i` is in.
    pub fn paragraph_of(&self, i: usize) -> usize {
        self.text.chars().take(i).filter(|c| *c == '\n').count().min(self.paras.len().saturating_sub(1))
    }

    /// Properties of paragraph `p`.
    pub fn para(&self, p: usize) -> ParaProps {
        self.paras.get(p).or(self.paras.last()).cloned().unwrap_or_default()
    }

    /// The edited text replaced by `new` (what a text box hands back after a keystroke): the
    /// characters that stay keep their format, new ones take `typing`, and paragraphs follow
    /// the line breaks added and removed. Text beyond [`MAX_CHARS`] is refused (`false`).
    pub fn set_text(&mut self, new: &str, typing: &CharFmt) -> bool {
        if new == self.text {
            return true;
        }
        let old: Vec<char> = self.text.chars().collect();
        let new_c: Vec<char> = new.chars().collect();
        if new_c.len() > MAX_CHARS || new_c.iter().filter(|c| **c == '\n').count() >= MAX_PARAS {
            return false;
        }
        let pre = old.iter().zip(&new_c).take_while(|(a, b)| a == b).count();
        let suf = old.iter().rev().zip(new_c.iter().rev()).take(old.len().min(new_c.len()) - pre).take_while(|(a, b)| a == b).count();
        let removed = old.get(pre..old.len() - suf).unwrap_or_default();
        let inserted = new_c.get(pre..new_c.len() - suf).unwrap_or_default();
        // Typing after a character takes its format unless the toolbar changed it.
        let first_para = old.iter().take(pre).filter(|c| **c == '\n').count();
        let gone = removed.iter().filter(|c| **c == '\n').count();
        let added = inserted.iter().filter(|c| **c == '\n').count();
        let end = (first_para + 1 + gone).min(self.paras.len());
        self.paras.drain((first_para + 1).min(end)..end);
        let template = self.para(first_para);
        for _ in 0..added {
            self.paras.insert((first_para + 1).min(self.paras.len()), template.clone());
        }
        let ins: Vec<CharFmt> = inserted.iter().map(|_| typing.clone()).collect();
        self.fmt.splice(pre..old.len() - suf, ins);
        self.text = new.to_string();
        if self.paras.is_empty() {
            self.paras.push(ParaProps::default());
        }
        true
    }

    fn clamp(&self, r: std::ops::Range<usize>) -> std::ops::Range<usize> {
        r.start.min(self.fmt.len())..r.end.min(self.fmt.len())
    }

    /// Apply `f` to the format of the characters in `range`.
    pub fn edit(&mut self, range: std::ops::Range<usize>, f: impl Fn(&mut CharFmt)) {
        let r = self.clamp(range);
        if let Some(s) = self.fmt.get_mut(r) {
            s.iter_mut().for_each(f);
        }
    }

    /// Whether every character of `range` has `flag`.
    pub fn all_have(&self, range: std::ops::Range<usize>, flag: Flag) -> bool {
        let r = self.clamp(range);
        !r.is_empty() && self.fmt.get(r).is_some_and(|s| s.iter().all(|c| c.flag(flag)))
    }

    /// Toggle `flag` on `range`: set unless every character has it already.
    pub fn toggle(&mut self, range: std::ops::Range<usize>, flag: Flag) {
        let on = !self.all_have(range.clone(), flag);
        self.edit(range, |c| c.set_flag(flag, on));
    }

    /// The paragraphs `range` touches (a caret touches the one it is in).
    fn paras_of(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let a = self.paragraph_of(range.start);
        let b = self.paragraph_of(range.end.max(range.start));
        a..b + 1
    }

    /// Change the properties of the paragraphs `range` touches.
    pub fn edit_paras(&mut self, range: std::ops::Range<usize>, f: impl Fn(&mut ParaProps)) {
        let ps = self.paras_of(range);
        if let Some(s) = self.paras.get_mut(ps) {
            s.iter_mut().for_each(f);
        }
    }

    /// Set the indents (in drawing units) of the paragraphs `range` touches: `first` is relative to
    /// `left`.
    pub fn set_indents(&mut self, range: std::ops::Range<usize>, first: f64, left: f64) {
        self.set_indents_for_height(range, first, left, 1.0);
    }

    /// Set the indents (in drawing units) of the paragraphs `range` touches for an entity `height`
    /// high: `first` is relative to `left`. Each paragraph stores the values in its own units
    /// (drawing units, or text heights when its `\p` code carries the `x` flag).
    pub fn set_indents_for_height(&mut self, range: std::ops::Range<usize>, first: f64, left: f64, height: f64) {
        if !first.is_finite() || !left.is_finite() || !height.is_finite() || height <= 0.0 {
            return;
        }
        let left_du = left.clamp(0.0, MAX_INDENT);
        let first_du = first.clamp(-left_du, MAX_INDENT);
        self.edit_paras(range, |p| {
            let fallback_rel = p.prefers_relative();
            let left_rel = if p.left != 0.0 { p.left_relative } else { fallback_rel };
            let first_rel = if p.first != 0.0 { p.first_relative } else { left_rel };
            let left_val = if left_rel { left_du / height } else { left_du };
            let first_val = if first_rel { first_du / height } else { first_du };
            if !left_val.is_finite() || !first_val.is_finite() {
                return;
            }
            p.left = left_val.clamp(0.0, MAX_INDENT);
            p.left_relative = left_rel && p.left != 0.0;
            let min_first = if first_rel == left_rel { -p.left } else { -MAX_INDENT };
            p.first = first_val.clamp(min_first, MAX_INDENT);
            p.first_relative = first_rel && p.first != 0.0;
        });
    }

    /// Add a tab stop at `pos` drawing units to the paragraphs `range` touches.
    pub fn add_tab(&mut self, range: std::ops::Range<usize>, pos: f64, kind: TabKind) {
        self.add_tab_for_height(range, pos, kind, 1.0);
    }

    /// Add a tab stop at `pos` drawing units for an entity `height` high to the paragraphs `range`
    /// touches, storing it in each paragraph's own tab units.
    pub fn add_tab_for_height(&mut self, range: std::ops::Range<usize>, pos: f64, kind: TabKind, height: f64) {
        if !pos.is_finite() || pos < 0.0 || !height.is_finite() || height <= 0.0 {
            return;
        }
        self.edit_paras(range, |p| {
            let rel = if p.tabs.iter().any(|(t, _)| *t > 0.0) { p.tabs_relative } else { p.prefers_relative() };
            let val = if rel { pos / height } else { pos };
            if !val.is_finite() || !(0.0..=MAX_INDENT).contains(&val) {
                return;
            }
            if p.tabs.len() < 64 && !p.tabs.iter().any(|(t, _)| (t - val).abs() < 1e-6) {
                let at = p.tabs.partition_point(|(t, _)| *t < val);
                p.tabs.insert(at, (val, kind));
                if val > 0.0 {
                    p.tabs_relative = rel;
                }
            }
        });
    }

    /// Remove the tab stop nearest `pos` (within `tolerance`) from the paragraphs `range` touches.
    pub fn remove_tab(&mut self, range: std::ops::Range<usize>, pos: f64, tolerance: f64) {
        self.remove_tab_for_height(range, pos, tolerance, 1.0);
    }

    /// Remove the tab stop nearest `pos` drawing units (within `tolerance` drawing units) for an
    /// entity `height` high from the paragraphs `range` touches, comparing in each paragraph's own
    /// tab units.
    pub fn remove_tab_for_height(&mut self, range: std::ops::Range<usize>, pos: f64, tolerance: f64, height: f64) {
        if !pos.is_finite() || !tolerance.is_finite() || tolerance < 0.0 || !height.is_finite() || height <= 0.0 {
            return;
        }
        self.edit_paras(range, |p| {
            let (val, tol) = if p.tabs_relative { (pos / height, tolerance / height) } else { (pos, tolerance) };
            if !val.is_finite() || !tol.is_finite() {
                return;
            }
            if let Some(i) = p.tabs.iter().position(|(t, _)| (t - val).abs() <= tol) {
                p.tabs.remove(i);
                if !p.tabs.iter().any(|(t, _)| *t > 0.0) {
                    p.tabs_relative = false;
                }
            }
        });
    }

    /// Make the paragraphs `range` touches a list: a hanging indent of `indent` drawing units
    /// with a tab stop there, and each paragraph a label and a tab.
    pub fn make_list(&mut self, range: std::ops::Range<usize>, style: ListStyle, indent: f64) {
        let indent = if indent.is_finite() && indent > 0.0 { indent.min(MAX_INDENT) } else { 3.0 };
        let ps = self.paras_of(range);
        let lines: Vec<&str> = self.text.split('\n').collect();
        let mut out = String::new();
        let mut fmts: Vec<CharFmt> = Vec::new();
        let mut at = 0usize;
        for (k, line) in lines.iter().enumerate() {
            let n = line.chars().count();
            if k > 0 {
                out.push('\n');
                fmts.push(self.fmt.get(at).cloned().unwrap_or_default());
                at += 1;
            }
            if ps.contains(&k) {
                let label = format!("{}\t", style.label(k - ps.start));
                let f = self.fmt.get(at).cloned().unwrap_or_else(|| self.fmt_at(at));
                label.chars().for_each(|_| fmts.push(f.clone()));
                out.push_str(&label);
            }
            out.push_str(line);
            fmts.extend(self.fmt.get(at..at + n).unwrap_or_default().iter().cloned());
            at += n;
        }
        if fmts.len() > MAX_CHARS {
            return;
        }
        self.text = out;
        self.fmt = fmts;
        let props = ParaProps { first: -indent, left: indent, tabs: vec![(indent, TabKind::Left)], ..ParaProps::default() };
        for p in ps {
            if let Some(q) = self.paras.get_mut(p) {
                *q = props.clone();
            }
        }
    }

    /// The MTEXT contents.
    pub fn to_contents(&self) -> String {
        let mut out = String::new();
        let mut emitted = ParaProps::default();
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = 0;
        for (pi, props) in self.paras.iter().enumerate() {
            if pi > 0 {
                out.push_str("\\P");
            }
            if *props != emitted {
                out.push_str(&props.code_after(&emitted));
                emitted = props.clone();
            }
            let end = chars.iter().skip(i).position(|c| *c == '\n').map_or(chars.len(), |n| i + n);
            while i < end {
                let f = self.fmt.get(i).cloned().unwrap_or_default();
                let mut j = i + 1;
                while j < end && self.fmt.get(j) == Some(&f) {
                    j += 1;
                }
                let run: String = chars.get(i..j).unwrap_or_default().iter().map(|c| self.escape(*c)).collect();
                if f == CharFmt::default() {
                    out.push_str(&run);
                } else {
                    out.push('{');
                    out.push_str(&self.codes(&f));
                    out.push_str(&run);
                    out.push('}');
                }
                i = j;
            }
            i = end + 1;
        }
        out
    }

    fn escape(&self, c: char) -> String {
        match c {
            '\\' | '{' | '}' => format!("\\{c}"),
            c if (c as u32) >= ATOM_BASE && (c as u32) < ATOM_BASE + MAX_ATOMS as u32 => {
                self.atoms.get((c as u32 - ATOM_BASE) as usize).cloned().unwrap_or_default()
            }
            c => c.to_string(),
        }
    }

    fn codes(&self, f: &CharFmt) -> String {
        let mut s = String::new();
        if f.underline {
            s.push_str("\\L");
        }
        if f.overline {
            s.push_str("\\O");
        }
        if f.bold || f.italic || f.font.is_some() {
            let fam = f.font.clone().unwrap_or_else(|| self.base_font.clone());
            let fam: String = fam.chars().filter(|c| !matches!(c, ';' | '|' | '{' | '}' | '\\')).collect();
            s.push_str(&format!("\\f{fam}|b{}|i{};", u8::from(f.bold), u8::from(f.italic)));
        }
        if let Some(m) = f.height_rel {
            s.push_str(&format!("\\H{}x;", trim(m)));
        } else if let Some(h) = f.height {
            s.push_str(&format!("\\H{};", trim(h)));
        }
        match f.color {
            Some(MTextColor::Aci(v)) => s.push_str(&format!("\\C{v};")),
            Some(MTextColor::Rgb(v)) => s.push_str(&format!("\\c{v};")),
            None => {}
        }
        s
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A `\H` code on `cur`, for a text `base` high. A relative height over the text's own (no
/// inline height before it, or a relative one) stays relative; over an inline absolute height it
/// becomes absolute.
fn apply_height(cur: &mut CharFmt, a: &str, base: Option<f64>) {
    let valid = |h: f64| (h.is_finite() && h > 0.0 && h < 1e6).then_some(h);
    let a = a.trim();
    let Some(r) = a.strip_suffix(['x', 'X']) else {
        if let Some(h) = a.parse::<f64>().ok().and_then(valid) {
            cur.height = Some(h);
            cur.height_rel = None;
        }
        return;
    };
    let Some(m) = r.trim().parse::<f64>().ok().and_then(valid) else { return };
    match (cur.height, cur.height_rel) {
        (_, Some(r0)) => {
            if let Some(m) = valid(r0 * m) {
                cur.height_rel = Some(m);
                cur.height = base.and_then(|b| valid(b * m));
            }
        }
        (None, None) => {
            cur.height_rel = Some(m);
            cur.height = base.and_then(|b| valid(b * m));
        }
        (Some(h), None) => cur.height = valid(h * m).or(cur.height),
    }
}

fn apply_font(cur: &mut CharFmt, a: &str) {
    let mut parts = a.split('|');
    let name = parts.next().unwrap_or("").trim();
    if name.is_empty() {
        return;
    }
    cur.font = Some(name.to_string());
    cur.bold = false;
    cur.italic = false;
    for p in parts {
        match p.as_bytes() {
            [b'b', v] => cur.bold = *v == b'1',
            [b'i', v] => cur.italic = *v == b'1',
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_height_is_written_back_relative() {
        let f = Formatted::from_contents_with_height("{\\H2x;big} small {\\H3;abs}", Some(5.0));
        assert_eq!(f.fmt_at(0).height, Some(10.0), "shown at twice the text's height");
        let out = f.to_contents();
        assert!(out.contains("\\H2x;big"), "{out}");
        assert!(out.contains("\\H3;abs"), "an absolute height stays absolute: {out}");
        // Opened again for a taller text, the part scales with it.
        assert_eq!(Formatted::from_contents_with_height(&out, Some(8.0)).fmt_at(0).height, Some(16.0));
        // Relative over relative multiplies; over an absolute one it is absolute.
        let n = Formatted::from_contents_with_height("{\\H2x;a{\\H1.5x;b}}{\\H4;c{\\H2x;d}}", Some(1.0)).to_contents();
        assert!(n.contains("\\H3x;b") && n.contains("\\H8;d"), "{n}");
        // With no height known it is still kept.
        assert!(Formatted::from_contents("{\\H2x;x}").to_contents().contains("\\H2x;x"));
    }

    #[test]
    fn round_trips_formats_and_atoms() {
        for src in [
            "plain",
            "a\\Pb",
            "{\\fArial|b1|i0;bold} and {\\Lunder}",
            "x \\S1/2; y",
            "{\\H2;big}{\\C1;red}{\\c16711680;rgb}",
            "\\pxi-3,l3,t3;1.\tone\\P2.\ttwo",
            "\\pxi-3,l3;one\\P\\pqc;two",
            "\\pxi-3,l3,t4;one\\P\\pi2;two",
            "esc \\{ \\} \\\\",
        ] {
            let f = Formatted::from_contents(src);
            let again = Formatted::from_contents(&f.to_contents());
            assert_eq!(f, again, "{src}");
        }
        assert_eq!(Formatted::from_contents("plain").to_contents(), "plain");
        assert!(Formatted::from_contents("x \\S1/2; y").to_contents().contains("\\S1/2;"));
    }

    #[test]
    fn toggles_and_typing_keep_formats() {
        let mut f = Formatted::from_contents("hello world");
        f.toggle(0..5, Flag::Bold);
        assert_eq!(f.to_contents(), "{\\fArial|b1|i0;hello} world");
        assert!(f.all_have(0..5, Flag::Bold));
        // Typing inside the bold run takes the typing format; paragraphs follow line breaks.
        let typing = f.fmt_at(2);
        assert!(f.set_text("hello big world", &CharFmt::default()));
        assert!(f.fmt_at(6) == CharFmt::default() && typing.bold);
        assert!(f.set_text("hello big\nworld", &CharFmt::default()));
        assert_eq!(f.paragraph_count(), 2);
        assert_eq!(f.to_contents(), "{\\fArial|b1|i0;hello} big\\Pworld");
        f.toggle(0..5, Flag::Bold);
        assert_eq!(f.to_contents(), "hello big\\Pworld");
    }

    #[test]
    fn ruler_and_lists() {
        let mut f = Formatted::from_contents("one\ntwo");
        f.set_indents(0..0, -2.0, 4.0);
        f.add_tab(0..3, 4.0, TabKind::Left);
        let c = f.to_contents();
        assert!(c.starts_with("\\pi-2,l4,t4;one"), "{c}");
        f.make_list(0..f.len(), ListStyle::Number, 3.0);
        assert_eq!(f.text(), "1.\tone\n2.\ttwo");
        assert_eq!(f.to_contents(), "\\pi-3,l3,t3;1.\tone\\P2.\ttwo");
        f.remove_tab(0..f.len(), 3.0, 0.1);
        assert!(!f.to_contents().contains("t3"));
    }

    #[test]
    fn ruler_edits_convert_per_paragraph_across_mixed_units() {
        // Para 0 uses `\px` (text heights), para 1 uses `\p` (drawing units) at height 10.
        let mut f = Formatted::from_contents("\\pxi-2,l3;one\\P\\pi-10,l10;two");
        let all = 0..f.len();

        // Adding a tab at 30 drawing units (= 3 text heights) stores 3 in para 0 and 30 in para 1.
        f.add_tab_for_height(all.clone(), 30.0, TabKind::Left, 10.0);
        assert_eq!(f.para(0).tabs, vec![(3.0, TabKind::Left)]);
        assert!(f.para(0).tabs_relative);
        assert_eq!(f.para(1).tabs, vec![(30.0, TabKind::Left)]);
        assert!(!f.para(1).tabs_relative);
        assert_eq!(f.para(0).scaled(10.0).tabs, f.para(1).scaled(10.0).tabs);

        // Removing with 0.6 text-height (= 6 drawing-unit) tolerance misses at 38 and hits at 32 in both.
        f.remove_tab_for_height(all.clone(), 38.0, 6.0, 10.0);
        assert_eq!(f.para(0).tabs.len(), 1);
        assert_eq!(f.para(1).tabs.len(), 1);
        f.remove_tab_for_height(all.clone(), 32.0, 6.0, 10.0);
        assert!(f.para(0).tabs.is_empty());
        assert!(f.para(1).tabs.is_empty());

        // Setting indents to first = -15, left = 40 drawing units stores -1.5/4 in para 0 and -15/40 in para 1.
        f.set_indents_for_height(all, -15.0, 40.0, 10.0);
        assert_eq!((f.para(0).first, f.para(0).left), (-1.5, 4.0));
        assert!(f.para(0).first_relative && f.para(0).left_relative);
        assert_eq!((f.para(1).first, f.para(1).left), (-15.0, 40.0));
        assert!(!f.para(1).first_relative && !f.para(1).left_relative);
        assert_eq!(f.para(0).scaled(10.0), f.para(1).scaled(10.0));

        // Homogeneous relative selection keeps relative units and tolerance.
        let mut rel = Formatted::from_contents("\\pxi-2,l3,t5;one\\Ptwo");
        let len = rel.len();
        rel.add_tab_for_height(0..len, 80.0, TabKind::Left, 10.0);
        assert_eq!(rel.para(0).tabs, vec![(5.0, TabKind::Left), (8.0, TabKind::Left)]);
        assert_eq!(rel.para(1).tabs, vec![(5.0, TabKind::Left), (8.0, TabKind::Left)]);
        rel.remove_tab_for_height(0..len, 52.0, 6.0, 10.0);
        assert_eq!(rel.para(0).tabs, vec![(8.0, TabKind::Left)]);
        assert_eq!(rel.para(1).tabs, vec![(8.0, TabKind::Left)]);

        // A paragraph with relative indents and only a zero tab stop (`t0`) still stores a newly
        // added tab stop in text heights so it scales with the indents.
        let mut zero_tab = Formatted::from_contents("\\pxi-3,l3,t0;one");
        zero_tab.add_tab_for_height(0..3, 30.0, TabKind::Left, 10.0);
        assert_eq!(zero_tab.para(0).tabs, vec![(0.0, TabKind::Left), (3.0, TabKind::Left)]);
        assert!(zero_tab.para(0).tabs_relative);
        assert_eq!(zero_tab.to_contents(), "\\pxi-3,l3,t0,3;one");
    }

    #[test]
    fn hostile_input_never_panics() {
        for src in
            ["\\", "{{{{", "}}}}", "\\f", "\\fArial|b", "\\H;\\H2x;\\Hnan;", "\\S", "\\p;\\pq;\\pt,,,;", "\\C999999999999;", "\u{E000}\u{E001}"]
        {
            let f = Formatted::from_contents(src);
            let _ = f.to_contents();
        }
        let mut f = Formatted::from_contents("ab");
        let (a, b) = (5, 1);
        f.edit(a..b, |c| c.bold = true);
        f.toggle(9..9, Flag::Italic);
        f.set_indents(7..9, f64::NAN, 1.0);
        f.add_tab(0..99, f64::INFINITY, TabKind::Left);
        f.make_list(50..60, ListStyle::Bullet, f64::NAN);
        assert!(!f.set_text(&"x".repeat(MAX_CHARS + 1), &CharFmt::default()));
        let _ = f.paragraph_of(usize::MAX);
        let _ = f.fmt_at(usize::MAX);
        let _ = Formatted::from_contents(&"{".repeat(100_000));
    }

    /// A text with more paragraphs or kept codes than the editor holds doesn't fit, so TEXTEDIT
    /// leaves it to the command line instead of dropping the rest on save.
    #[test]
    fn too_many_paragraphs_or_codes_do_not_fit() {
        assert!(Formatted::fits("one\\Ptwo\\A1;three"));
        assert!(!Formatted::fits(&"a\\P".repeat(MAX_PARAS)));
        assert!(!Formatted::fits(&"a\n".repeat(MAX_PARAS)));
        assert!(!Formatted::fits(&"\\A1;".repeat(MAX_ATOMS + 1)));
        assert!(Formatted::fits(&"\\A1;".repeat(MAX_ATOMS)));
        // A full formatted run's closing brace adds no text: it still fits.
        assert!(Formatted::fits(&format!("{{\\L{}}}", "x".repeat(MAX_CHARS))));
        assert!(!Formatted::fits(&format!("{{\\L{}}}y", "x".repeat(MAX_CHARS))));
        // OK without an edit leaves a text alone, also one the editor writes another way.
        let odd = "{\\fArial|b1;first}";
        assert!(Formatted::leaves_unchanged(odd, Some(2.5), &Formatted::from_contents_with_height(odd, Some(2.5)).to_contents()));
        assert!(Formatted::leaves_unchanged(odd, Some(2.5), odd));
        assert!(!Formatted::leaves_unchanged(odd, Some(2.5), "second"));
        // Nesting past the 64 levels the editor keeps doesn't fit.
        assert!(Formatted::fits(&format!("{}a{}", "{".repeat(64), "}".repeat(64))));
        assert!(!Formatted::fits(&format!("{}a{}", "{".repeat(65), "}".repeat(65))));
    }

    #[test]
    fn mixed_paragraph_line_spacing_reset_survives_textedit_roundtrip() {
        let mut s = crate::Session::new();
        let res = s
            .execute(
                "mtext",
                &serde_json::json!({
                    "at": [0.0, 0.0],
                    "height": 0.2,
                    "text": "\\pxsm1.5;First\\P\\pxs*;Second\\PThird",
                }),
            )
            .unwrap();
        let handle = res["handle"].as_str().unwrap().to_string();
        let doc_handle = cadcraft_doc::Handle::parse_hex(&handle).unwrap();
        let orig_contents = match &s.doc().unwrap().entity(doc_handle).unwrap().kind {
            cadcraft_doc::EntityKind::MText(m) => m.contents.clone(),
            _ => panic!("expected MText"),
        };

        let mut f = Formatted::from_contents_with_height(&orig_contents, Some(0.2));
        assert!(f.set_text("First\nSecond edited\nThird", &CharFmt::default()));
        let edited = f.to_contents();
        s.execute("textedit", &serde_json::json!({"handle": handle, "text": edited})).unwrap();

        let saved_contents = match &s.doc().unwrap().entity(doc_handle).unwrap().kind {
            cadcraft_doc::EntityKind::MText(m) => m.contents.clone(),
            _ => panic!("expected MText"),
        };
        let reopened = Formatted::from_contents_with_height(&saved_contents, Some(0.2));
        assert_eq!(reopened.para(0).line_spacing, Some(cadcraft_fonts::ParaLineSpacing::Multiple(1.5)), "{saved_contents}");
        assert_eq!(reopened.para(1).line_spacing, None, "{saved_contents}");
        assert_eq!(reopened.para(2).line_spacing, None, "{saved_contents}");

        let p_08 = cadcraft_fonts::MTextParams {
            line_spacing: 0.8,
            line_spacing_exact: false,
            ..cadcraft_fonts::MTextParams::new(cadcraft_geom::Vec2::ZERO, 0.2)
        };
        let saved_layout = cadcraft_fonts::layout_mtext_with(&saved_contents, &p_08);
        let all_15 = cadcraft_fonts::layout_mtext_with("\\pxsm1.5;First\\PSecond edited\\PThird", &p_08);
        assert!(
            saved_layout.bounds.height() < all_15.bounds.height() - 0.05,
            "saved={:?} vs all_15={:?} ({saved_contents})",
            saved_layout.bounds.height(),
            all_15.bounds.height()
        );
    }
}
