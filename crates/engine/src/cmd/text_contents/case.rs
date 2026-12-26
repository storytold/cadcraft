//! TCASE: change the case of the letters of the selected texts.

use cadcraft_doc::{Drawing, EntityKind, Handle};
use serde_json::Value;

use super::{LeftOut, Markup, Piece, Scan, Shown, Slot, attmode_of, attributes, commit, report, result, style_draws_symbols};
use crate::cmd::curves::KW;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("tcase", "Change Text Case", run)
        .menu(&["Tools", "Additional Tools", "Change Text Case"])
        .params(
            "{handles? (default the selection; TEXT, MTEXT, attribute definitions' default values, the attributes of block references, \
             the text of dimensions and multileaders, and table cells), \
             case: \"sentence\" | \"lower\" | \"upper\" | \"title\" | \"toggle\"} \
             → {changed, ignored, locked}. Formatting codes, the letters of a symbol font (gdt), \
             constant and hidden attributes and formula cells stay as they are",
        )
        .interactive(|_| Ok(Box::new(CaseM::default())))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Sentence,
    Lower,
    Upper,
    Title,
    Toggle,
}

impl Case {
    fn parse(t: &str) -> Option<Case> {
        Some(match t.trim().to_ascii_lowercase().as_str() {
            "sentence" => Case::Sentence,
            "lower" => Case::Lower,
            "upper" => Case::Upper,
            "title" => Case::Title,
            "toggle" => Case::Toggle,
            _ => return None,
        })
    }
}

fn cased(c: char) -> bool {
    c.is_lowercase() || c.is_uppercase()
}

/// Whether the first of `pieces` that counts is a letter with a case. Marks inside a word (an
/// apostrophe, an accent) don't count: `str::to_lowercase` looks for the end of a word past them.
fn meets_letter<'a>(pieces: impl Iterator<Item = &'a Shown>) -> bool {
    let passed_over = |c: char| !cased(c) && format!("aΣ{c}a").to_lowercase().contains('σ');
    pieces.take_while(|p| !matches!(p.piece, Piece::Break | Piece::Edge)).find(|p| !passed_over(p.c)).is_some_and(|p| cased(p.c))
}

/// The letter at `i` in lower case. A capital sigma that ends a word has a form of its own.
fn lower(shown: &[Shown], i: usize) -> String {
    let Some(p) = shown.get(i) else { return String::new() };
    if p.c == 'Σ' {
        let (before, after) = (shown.get(..i).unwrap_or_default(), shown.get(i + 1..).unwrap_or_default());
        let ends_word = meets_letter(before.iter().rev()) && !meets_letter(after.iter());
        return if ends_word { "ς" } else { "σ" }.to_string();
    }
    p.c.to_lowercase().collect()
}

/// `s` with its letters in the case asked for; `symbols`: its style has a font that draws symbols
/// for them, which stay.
fn change(s: &str, markup: Markup, symbols: bool, case: Case) -> String {
    let scan = Scan::in_font(s, markup, symbols);
    let mut new: Vec<Option<String>> = Vec::with_capacity(scan.shown.len());
    // In a word; at the start of a sentence; after the mark that ends one.
    let (mut word, mut start, mut ended) = (false, true, false);
    for (i, p) in scan.shown.iter().enumerate() {
        let up = match case {
            Case::Upper => true,
            Case::Lower => false,
            Case::Title => !word,
            Case::Sentence => start,
            Case::Toggle => p.c.is_lowercase(),
        };
        let letter = p.piece == Piece::Char && cased(p.c);
        let to = if up { p.c.to_uppercase().collect() } else { lower(&scan.shown, i) };
        new.push((letter && !p.c.to_string().eq(&to)).then_some(to));
        match (p.piece, p.c) {
            (Piece::Break, _) => (word, start, ended) = (false, true, false),
            (Piece::Edge, _) => word = false,
            (_, c) if c.is_alphanumeric() => (word, start, ended) = (true, false, false),
            // Marks that sit on a letter, and the apostrophe of "don't", are inside the word.
            (_, '\'' | '’' | '\u{300}'..='\u{36f}') => {}
            (_, '.' | '!' | '?' | '…') => (word, ended) = (false, true),
            (_, '。' | '！' | '？') => (word, start) = (false, true),
            (_, c) if c.is_whitespace() => (word, start, ended) = (false, start || ended, false),
            // Closed after the sentence: `(See plan.) Next`.
            (_, ')' | ']' | '"' | '”' | '»') => word = false,
            _ => (word, ended) = (false, false),
        }
    }
    scan.rewrite(s, |i| new.get(i).cloned().flatten())
}

/// Make every change of `edits`, and say whether there was one (`any` would stop at the first).
fn any_changed(edits: impl Iterator<Item = bool>) -> bool {
    edits.filter(|changed| *changed).count() > 0
}

/// Change the texts of an object of `d`; whether any changed.
fn change_kind(d: &Drawing, kind: &mut EntityKind, attmode: i64, case: Case) -> bool {
    let edit = |slot: Slot<'_>| {
        let symbols = style_draws_symbols(d, slot.style());
        slot.edit(|t, m| Some(change(t, m, symbols, case)))
    };
    match kind {
        EntityKind::Text(t) => edit(Slot::Single(t, None)),
        EntityKind::MText(m) => edit(Slot::Multi(m)),
        EntityKind::AttDef(a) => edit(Slot::Single(&mut a.text, a.multiline.as_mut())),
        EntityKind::Insert(ins) => any_changed(attributes(ins, attmode).map(|(_, slot)| edit(slot))),
        EntityKind::MLeader(m) => {
            let text = m.text.as_mut().is_some_and(|t| edit(Slot::Multi(t)));
            m.block.as_mut().is_some_and(|b| any_changed(attributes(b, attmode).map(|(_, slot)| edit(slot)))) || text
        }
        EntityKind::Dimension(dm) => {
            let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides).text_style;
            let changed = edit(Slot::Raw(&mut dm.text, style));
            if changed {
                // The picture of the old text.
                dm.block = None;
            }
            changed
        }
        EntityKind::Table(t) => {
            let look = cadcraft_render::table_style_of(d, t);
            let mut changed = false;
            for row in 0..t.cells.len() {
                for col in 0..t.cells.get(row).map_or(0, Vec::len) {
                    let style = look.cell_style(t.cell_style_name(row, col)).text_style;
                    let cell = t.cells.get_mut(row).and_then(|r| r.get_mut(col)).filter(|c| c.formula.is_none());
                    changed |= cell.is_some_and(|c| edit(Slot::Raw(&mut c.text, style)));
                }
            }
            changed
        }
        _ => false,
    }
}

fn apply(s: &mut Session, hs: Vec<Handle>, case: Case) -> Result<Value> {
    let (free, left_out) = LeftOut::split(s, hs)?;
    let d = s.doc()?;
    let attmode = attmode_of(d);
    let mut edits = Vec::new();
    for h in &free {
        let Some(e) = d.entity(*h) else { continue };
        let mut kind = e.kind.clone();
        if change_kind(d, &mut kind, attmode, case) {
            edits.push((*h, kind));
        }
    }
    let changed = edits.len();
    commit(s, edits)?;
    Ok(result(changed, free.len() - changed, &left_out))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "case").ok_or_else(|| bad("tcase", "`case` is required (sentence, lower, upper, title or toggle)"))?;
    let case = Case::parse(name).ok_or_else(|| bad("tcase", format!("unknown case \"{name}\" (sentence, lower, upper, title or toggle)")))?;
    let hs = targets(s, p)?;
    apply(s, hs, case)
}

#[derive(Default)]
struct CaseM {
    sel: SelectPhase,
    picked: Option<Vec<Handle>>,
}

impl Interactive for CaseM {
    fn name(&self) -> &'static str {
        "TCASE"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        self.picked = self.sel.done.then(|| self.sel.picked.clone());
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.picked.is_some() {
            Prompt::new("Enter the new case", KW).kw(&["Sentence", "Lower", "Upper", "Title", "tOggle"]).default("Upper")
        } else {
            self.sel.prompt()
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(hs) = &self.picked else {
            match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => self.picked = Some(hs),
            }
            return Ok(Step::Continue);
        };
        let case = match &i {
            Input::Enter => Case::Upper,
            Input::Cancel => return Ok(Step::Cancel),
            Input::Keyword(k) | Input::Text(k) => match Case::parse(k) {
                Some(c) => c,
                None => {
                    s.echo("Invalid option keyword.");
                    return Ok(Step::Continue);
                }
            },
            _ => return Ok(Step::Continue),
        };
        let r = apply(s, hs.clone(), case)?;
        report(s, "TCASE", &r);
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str, case: Case) -> String {
        change(s, Markup::MText, false, case)
    }

    #[test]
    fn codes_keep_their_case_and_letters_change() {
        for (from, upper) in [
            (r"{\fArial|b0|i0;\H2x;room} \C1;no\Pnext", r"{\fArial|b0|i0;\H2x;ROOM} \C1;NO\PNEXT"),
            (r"\pxqc;a\~b \Sab/cd; \lx", r"\pxqc;A\~B \SAB/CD; \lX"),
            // `\a` shown as typed must not become the code `\A`.
            (r"\ab;c \\n \{x\}", r"\aB;C \\N \{X\}"),
            (r"%%c25 %%uabc%%u %%d", r"%%c25 %%uABC%%u %%d"),
            (r"\M+5bcfe a \H2", r"\M+5bcfe A \H2"),
        ] {
            assert_eq!(m(from, Case::Upper), upper);
        }
        // A letter written as its number changes too.
        assert_eq!(change(r"\U+0430\U+00B0", Markup::Text, false, Case::Upper), "А\\U+00B0");
        assert_eq!(change("%%065%%066 %%176", Markup::Text, false, Case::Lower), "ab %%176");
        assert_eq!(change(r"a\pb", Markup::Text, false, Case::Upper), r"A\PB", "a TEXT has no MTEXT codes");
    }

    /// A letter in a symbol font is the code of a symbol, and with the other case it is another one.
    #[test]
    fn the_letters_of_a_symbol_font_stay() {
        for (from, upper) in [
            (r"{\Fgdt;n}<> typ", r"{\Fgdt;n}<> TYP"),
            (r"{\H2x;\fAIGDT|b0|i0;n\S1a/b;%%110\U+006E}a", r"{\H2x;\fAIGDT|b0|i0;n\S1a/b;%%110\U+006E}A"),
            (r"\FC:\\fonts\\gdt.shx,big;n\F;n\Ftxt;n", r"\FC:\\fonts\\gdt.shx,big;n\F;n\Ftxt;N"),
            (r"{\fWingdings 2|b0;a{\fArial;b}c}d", r"{\fWingdings 2|b0;a{\fArial;B}c}D"),
        ] {
            assert_eq!(m(from, Case::Upper), upper);
        }
        assert_eq!(m(r"{\Fgdt;n}hole one", Case::Title), r"{\Fgdt;n}Hole One", "the symbol is no part of the word");
        assert_eq!(change("nm", Markup::Text, true, Case::Upper), "nm");
        assert_eq!(change(r"n\fArial;m", Markup::MText, true, Case::Upper), r"n\fArial;M");
    }

    #[test]
    fn words_and_sentences_are_read_across_codes_and_lines() {
        assert_eq!(m(r"{\H2x;f}IRST floor's 2ND-storey", Case::Title), r"{\H2x;F}irst Floor's 2nd-Storey");
        assert_eq!(m(r"SEE PLAN. 1.5 MM (TYP.) NEW\PWALLS", Case::Sentence), r"See plan. 1.5 mm (typ.) New\PWalls");
        assert_eq!(m("Wall Type é", Case::Toggle), "wALL tYPE É");
        assert_eq!(m(r"\S\%%uab/%\%\Ucd;", Case::Title), r"\S\%%uAb/%\%\UCd;", "a `%%u` in a fraction is not a letter");
        for (from, lower) in [("ΟΔΟΣ ΣΑΣ", "οδος σας"), ("ΑΣ'Β", "ασ'β"), ("ΑΣ' Β", "ας' β"), ("1Σ", "1σ"), ("ΑΣ平", "ας平"), (r"ΑΣ\PΒ", r"ας\Pβ")]
        {
            assert_eq!(m(from, Case::Lower), lower);
        }
        assert_eq!(m("straße 平面圖", Case::Upper), "STRASSE 平面圖");
    }
}
