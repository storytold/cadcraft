//! TCOUNT: number the selected texts.

use cadcraft_doc::{Drawing, EntityKind, Handle, mtext_literal};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::{LeftOut, Markup, Piece, Scan, Slot, attmode_of, attributes, commit, report, result, tagged};
use crate::cmd::curves::KW;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("tcount", "Number Text", run)
        .menu(&["Tools", "Additional Tools", "Number Text"])
        .params(
            "{handles? (default the selection; TEXT, MTEXT, multileader text, attribute definitions' default values and one attribute of each \
             block reference), tag? (the attribute to number; needed when a reference has several), \
             sort?: \"select\" (default, the order of `handles`) | \"x\" (left to right) | \"y\" (top to bottom), along the UCS, \
             start?: 1 (a number, or a string to keep its zeros: \"01\"), increment?: 1, \
             place?: \"prefix\" (default) | \"suffix\" | \"overwrite\" | \"find\", find? (the text the number takes the place of, for \"find\"; \
             a text without it is passed over and takes no number), separator?: \" \" (between the number and the text, for prefix and suffix)} \
             → {changed, ignored, locked, numbers: [{handle, number}]}",
        )
        .interactive(|_| Ok(Box::new(CountM::default())))
}

// ---------------- the numbers ----------------

/// Most digits a number takes before and after its decimal point.
const MAX_DIGITS: (usize, usize) = (15, 10);

/// A decimal number as typed: its value in units of its last place, how many decimals it has, and
/// the digits to fill with zeros when it is written with zeros in front.
fn decimal(t: &str) -> Option<(i128, usize, usize)> {
    let t = t.trim();
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let all = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !all(whole) || !all(part) || (whole.is_empty() && part.is_empty()) || whole.len() > MAX_DIGITS.0 || part.len() > MAX_DIGITS.1 {
        return None;
    }
    let n: i128 = format!("{whole}{part}").parse().ok()?;
    let width = if whole.len() > 1 && whole.starts_with('0') { whole.len() } else { 0 };
    Some((if t.starts_with('-') { -n } else { n }, part.len(), width))
}

/// The numbers to give out: counted in whole units of the last decimal, so that 0.1 ten times is 1.
#[derive(Clone, Debug, PartialEq)]
struct Series {
    start: i128,
    step: i128,
    decimals: usize,
    width: usize,
}

impl Series {
    fn new(start: &str, step: &str) -> Option<Series> {
        let ((a, da, width), (b, db, _)) = (decimal(start)?, decimal(step)?);
        let decimals = da.max(db);
        let scaled = |n: i128, d: usize| u32::try_from(decimals - d).ok().and_then(|p| 10i128.checked_pow(p)).and_then(|k| n.checked_mul(k));
        Some(Series { start: scaled(a, da)?, step: scaled(b, db)?, decimals, width })
    }

    /// What the prompt takes: a start and an increment after a comma, or a start alone.
    fn parse(t: &str) -> Option<Series> {
        let (a, b) = t.split_once(',').unwrap_or((t, "1"));
        Series::new(a, b)
    }

    fn number(&self, i: usize) -> String {
        let n = i128::try_from(i).unwrap_or(i128::MAX).saturating_mul(self.step).saturating_add(self.start);
        let digits = format!("{:0>w$}", n.unsigned_abs(), w = self.decimals + 1);
        let (whole, part) = digits.split_at(digits.len() - self.decimals);
        let sign = if n < 0 { "-" } else { "" };
        let point = if part.is_empty() { "" } else { "." };
        format!("{sign}{whole:0>w$}{point}{part}", w = self.width)
    }
}

// ---------------- the number in the text ----------------

/// Where the number goes.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    Overwrite,
    /// Before the text, with this between them.
    Prefix(String),
    Suffix(String),
    /// In place of this, wherever the text shows it.
    Find(String),
}

/// `s` with `number` in it; none when the text to find is not there, or when the number makes a
/// code of what the text shows as typed (`%%` and `1`, `\U+D80` and `0`), which would change the
/// characters the text shows.
fn numbered(s: &str, markup: Markup, place: &Place, number: &str) -> Option<String> {
    // A symbol is found by its letter, as any other character: the font makes no difference here.
    let scan = Scan::new(s, markup, false);
    let (before, _) = s.split_at_checked(scan.lead)?;
    let end = |at: usize| if scan.unended && at == s.len() { ";" } else { "" };
    // The number alone, with the format the text starts with.
    let alone = || format!("{before}{}{number}{}", end(scan.lead), "}".repeat(scan.open));
    let literal = |t: &str| if markup == Markup::MText { mtext_literal(t) } else { t.to_string() };
    // What the new text must show: its own characters in order, none made a code with what is put
    // next to it; the number alone when it takes the place of them all; for a string to find, the
    // text with the number in its place.
    let mut shows: Vec<char> = scan.shown.iter().map(|p| p.c).collect();
    let mut exact = false;
    let new = match place {
        Place::Overwrite => {
            shows = number.chars().collect();
            alone()
        }
        Place::Prefix(_) | Place::Suffix(_) if scan.blank() => {
            shows = number.chars().collect();
            alone()
        }
        Place::Prefix(sep) => format!("{before}{number}{}{}", literal(sep), s.get(scan.lead..)?),
        Place::Suffix(sep) => format!("{}{}{}{number}{}", s.get(..scan.tail)?, end(scan.tail), literal(sep), s.get(scan.tail..)?),
        Place::Find(find) => {
            let find: Vec<char> = find.chars().collect();
            let mut new: Vec<Option<String>> = vec![None; scan.shown.len()];
            let mut i = 0;
            let mut found = false;
            while let Some(run) = scan.shown.get(i..i + find.len()).filter(|r| !r.is_empty()) {
                if run.iter().zip(&find).all(|(p, c)| p.c == *c && matches!(p.piece, Piece::Char | Piece::Code | Piece::Symbol)) {
                    found = true;
                    for (k, n) in new.iter_mut().skip(i).take(find.len()).enumerate() {
                        *n = Some(if k == 0 { number.to_string() } else { String::new() });
                    }
                    i += find.len();
                } else {
                    i += 1;
                }
            }
            if !found {
                return None;
            }
            shows = scan.shown.iter().zip(&new).flat_map(|(p, n)| n.as_deref().map_or_else(|| vec![p.c], |n| n.chars().collect())).collect();
            exact = true;
            scan.rewrite(s, |i| new.get(i).cloned().flatten())
        }
    };
    let now = Scan::new(&new, markup, false).shown.into_iter().map(|p| p.c);
    // Elsewhere the text may take in what is put next to a code left open (`\Sa\` reads on to the
    // end), so only its own characters are looked for.
    let keeps = if exact { now.eq(shows.iter().copied()) } else { is_subsequence(&shows, now) };
    keeps.then_some(new)
}

/// Whether `rest` has all of `chars` in it, in order.
fn is_subsequence(chars: &[char], rest: impl Iterator<Item = char>) -> bool {
    let mut rest = rest;
    chars.iter().all(|c| rest.any(|r| r == *c))
}

// ---------------- the objects ----------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Sort {
    #[default]
    Select,
    X,
    Y,
}

/// The text of an object the number goes in: of a block reference, its attribute `tag`, or its
/// only one.
fn numbered_slot<'a>(kind: &'a mut EntityKind, tag: Option<&str>, attmode: i64) -> Option<Slot<'a>> {
    let ins = match kind {
        EntityKind::Text(t) => return Some(Slot::Single(t, None)),
        EntityKind::MText(m) => return Some(Slot::Multi(m)),
        EntityKind::ArcText(t) => return Some(Slot::Arc(t)),
        EntityKind::AttDef(a) => return Some(Slot::Single(&mut a.text, a.multiline.as_mut())),
        EntityKind::MLeader(m) => match (&mut m.text, &mut m.block) {
            (Some(t), _) => return Some(Slot::Multi(t)),
            (None, Some(b)) => b,
            (None, None) => return None,
        },
        EntityKind::Insert(ins) => ins,
        _ => return None,
    };
    if let Some(tag) = tag {
        return tagged(ins, tag, attmode);
    }
    let mut all = attributes(ins, attmode).map(|(_, slot)| slot);
    all.next().filter(|_| all.next().is_none())
}

/// The tag to offer when a block reference among `hs` has several attributes: its first.
fn tag_to_ask(d: &Drawing, hs: &[Handle]) -> Option<String> {
    let attmode = attmode_of(d);
    hs.iter().find_map(|h| {
        let mut kind = d.entity(*h)?.kind.clone();
        let ins = match &mut kind {
            EntityKind::Insert(ins) => ins,
            EntityKind::MLeader(m) if m.text.is_none() => m.block.as_mut()?,
            _ => return None,
        };
        let mut tags = attributes(ins, attmode).map(|(t, _)| t.to_string());
        let first = tags.next()?;
        tags.next().map(|_| first)
    })
}

/// Put `items` in rows from the top down, each from left to right (`Sort::Y`), or in columns from
/// left to right, each from the top down (`Sort::X`). Texts less than half their height apart are
/// in one row or column: those drawn in line by eye are never exactly so.
fn sort<T>(items: &mut Vec<(T, Vec2, f64)>, by: Sort) {
    let (major, minor): (fn(Vec2) -> f64, fn(Vec2) -> f64) = match by {
        Sort::Select => return,
        Sort::X => (|p| p.x, |p| -p.y),
        Sort::Y => (|p| -p.y, |p| p.x),
    };
    items.sort_by(|a, b| major(a.1).total_cmp(&major(b.1)));
    let mut rest = items.as_mut_slice();
    while let Some((_, p, height)) = rest.first() {
        let end = major(*p) + height.abs() / 2.0;
        let n = rest.iter().take_while(|(_, q, _)| major(*q) <= end).count().max(1);
        let (row, after) = rest.split_at_mut(n.min(rest.len()));
        row.sort_by(|a, b| minor(a.1).total_cmp(&minor(b.1)));
        rest = after;
    }
}

#[derive(Clone, Debug)]
struct Count {
    sort: Sort,
    series: Series,
    place: Place,
    tag: Option<String>,
}

impl Count {
    fn apply(&self, s: &mut Session, hs: Vec<Handle>) -> Result<Value> {
        let (free, left_out) = LeftOut::split(s, hs)?;
        let frame = s.input_ucs();
        let d = s.doc()?;
        let attmode = attmode_of(d);
        let tag = self.tag.as_deref();
        let mut items = Vec::new();
        for h in &free {
            let Some(e) = d.entity(*h) else { continue };
            let mut kind = e.kind.clone();
            if let Some((at, height)) = numbered_slot(&mut kind, tag, attmode).and_then(|slot| slot.place()) {
                items.push(((*h, kind), frame.to_ucs(at), height));
            }
        }
        sort(&mut items, self.sort);
        let mut edits = Vec::new();
        let mut numbers = Vec::new();
        let mut given = 0;
        for ((h, mut kind), ..) in items {
            let number = self.series.number(given);
            let mut holds = false;
            let changed = numbered_slot(&mut kind, tag, attmode).is_some_and(|slot| {
                slot.edit(|t, markup| {
                    let new = numbered(t, markup, &self.place, &number);
                    holds = new.is_some();
                    new
                })
            });
            // A text that already reads as numbered keeps its number, and the next takes the next.
            if holds {
                given += 1;
                numbers.push(json!({ "handle": h.hex(), "number": number }));
            }
            if changed {
                edits.push((h, kind));
            }
        }
        let several = tag.is_none() && tag_to_ask(d, &free).is_some();
        let (changed, ignored) = (edits.len(), free.len() - given);
        commit(s, edits)?;
        let mut r = result(changed, ignored, &left_out);
        r["numbers"] = json!(numbers);
        if several {
            let note = "A block reference with several attributes needs `tag`: the attribute to number.";
            let said = r["message"].as_str().map(|m| format!("{m} "));
            r["message"] = json!(format!("{}{note}", said.unwrap_or_default()));
        }
        Ok(r)
    }
}

/// Longest separator and text to find.
const MAX_TEXT: usize = 255;

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let sort = match str_param(p, "sort").map(str::to_ascii_lowercase).as_deref() {
        None | Some("select") => Sort::Select,
        Some("x") => Sort::X,
        Some("y") => Sort::Y,
        Some(o) => return Err(bad("tcount", format!("unknown sort \"{o}\" (select, x or y)"))),
    };
    let number = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok("1".to_string()),
        Some(Value::String(t)) => Ok(t.clone()),
        Some(v) => v.as_f64().map(|n| n.to_string()).ok_or_else(|| bad("tcount", format!("`{k}` must be a number"))),
    };
    let (start, increment) = (number("start")?, number("increment")?);
    let series = Series::new(&start, &increment).ok_or_else(|| {
        let (whole, part) = MAX_DIGITS;
        bad("tcount", format!("`start` and `increment` must be plain numbers, at most {whole} digits before the point and {part} after it"))
    })?;
    let text = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.chars().count() <= MAX_TEXT && !t.contains(char::is_control) => Ok(Some(t.clone())),
        Some(_) => Err(bad("tcount", format!("`{k}` must be text on one line, at most {MAX_TEXT} characters"))),
    };
    let separator = text("separator")?.unwrap_or_else(|| " ".to_string());
    let find = text("find")?.filter(|f| !f.is_empty());
    let place = match str_param(p, "place").map(str::to_ascii_lowercase).as_deref() {
        None | Some("prefix") => Place::Prefix(separator),
        Some("suffix") => Place::Suffix(separator),
        Some("overwrite") => Place::Overwrite,
        Some("find") => Place::Find(find.ok_or_else(|| bad("tcount", "`find` (the text the number takes the place of) is required"))?),
        Some(o) => return Err(bad("tcount", format!("unknown place \"{o}\" (prefix, suffix, overwrite or find)"))),
    };
    let tag = text("tag")?.filter(|t| !t.is_empty());
    let hs = targets(s, p)?;
    Count { sort, series, place, tag }.apply(s, hs)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ask {
    #[default]
    Select,
    Tag,
    Sort,
    Numbers,
    Place,
    Find,
}

#[derive(Default)]
struct CountM {
    sel: SelectPhase,
    ask: Ask,
    picked: Vec<Handle>,
    /// The tag offered, then the one chosen.
    tag: Option<String>,
    sort: Sort,
    series: Option<Series>,
}

impl CountM {
    fn selected(&mut self, s: &Session, hs: Vec<Handle>) -> Result<Step> {
        // Objects that can't be changed have no say in it.
        let (free, _) = LeftOut::split(s, hs.clone())?;
        self.tag = tag_to_ask(s.doc()?, &free);
        self.ask = if self.tag.is_some() { Ask::Tag } else { Ask::Sort };
        self.picked = hs;
        Ok(Step::Continue)
    }

    fn finish(&mut self, s: &mut Session, place: Place) -> Result<Step> {
        let Some(series) = self.series.clone() else { return Ok(Step::Done) };
        let r = Count { sort: self.sort, series, place, tag: self.tag.clone() }.apply(s, self.picked.clone())?;
        report(s, "TCOUNT", &r);
        // Without the tag, without the text to find, a number that would make a code of what the text
        // shows as typed, or not a text at all.
        match r["ignored"].as_u64() {
            Some(1) => s.echo("1 object passed over: nothing to number in it."),
            Some(n) if n > 0 => s.echo(format!("{n} objects passed over: nothing to number in them.")),
            _ => {}
        }
        Ok(Step::Done)
    }
}

impl Interactive for CountM {
    fn name(&self) -> &'static str {
        "TCOUNT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done { self.selected(s, self.sel.picked.clone()) } else { Ok(Step::Continue) }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            Ask::Select => self.sel.prompt(),
            Ask::Tag => Prompt::new("Enter the tag of the attribute to number", Accept::TEXT).default(self.tag.as_deref().unwrap_or_default()),
            Ask::Sort => Prompt::new("Enter how to sort the text", KW).kw(&["X", "Y", "Select-order"]).default("Select-order"),
            Ask::Numbers => Prompt::new("Enter the starting number,increment", Accept::TEXT).default("1,1"),
            Ask::Place => Prompt::new("Enter where to place the number", KW).kw(&["Overwrite", "Prefix", "Suffix", "Find&replace"]).default("Prefix"),
            Ask::Find => Prompt::new("Enter the text the number replaces", Accept::TEXT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        if self.ask == Ask::Select {
            return match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => self.selected(s, hs),
            };
        }
        // What was typed; nothing for Enter, which takes the default.
        let typed = match &i {
            Input::Enter => None,
            Input::Keyword(t) | Input::Text(t) => Some(t.as_str()).filter(|t| !t.is_empty()),
            _ => return Ok(Step::Continue),
        };
        let word = typed.map(|t| t.trim().to_ascii_lowercase());
        match self.ask {
            Ask::Select => {}
            Ask::Tag => {
                if let Some(t) = typed {
                    self.tag = Some(t.trim().to_string());
                }
                self.ask = Ask::Sort;
            }
            Ask::Sort => {
                self.sort = match word.as_deref() {
                    None | Some("select-order") => Sort::Select,
                    Some("x") => Sort::X,
                    Some("y") => Sort::Y,
                    Some(_) => {
                        s.echo("Invalid option keyword.");
                        return Ok(Step::Continue);
                    }
                };
                self.ask = Ask::Numbers;
            }
            Ask::Numbers => match Series::parse(typed.unwrap_or("1,1")) {
                Some(n) => {
                    self.series = Some(n);
                    self.ask = Ask::Place;
                }
                None => s.echo("Requires one or two numbers, as in 1,1."),
            },
            Ask::Place => match word.as_deref() {
                None | Some("prefix") => return self.finish(s, Place::Prefix(" ".into())),
                Some("suffix") => return self.finish(s, Place::Suffix(" ".into())),
                Some("overwrite") => return self.finish(s, Place::Overwrite),
                Some("find&replace") => self.ask = Ask::Find,
                Some(_) => s.echo("Invalid option keyword."),
            },
            Ask::Find => match typed {
                Some(t) => return self.finish(s, Place::Find(t.to_string())),
                None => s.echo("Requires the text to replace."),
            },
        }
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_zeros_and_do_not_drift() {
        let give = |t: &str, i: usize| Series::parse(t).map(|s| s.number(i));
        for (t, i, want) in [
            ("1,1", 9, "10"),
            ("5", 2, "7"),
            ("008,1", 2, "010"),
            ("0,0.1", 30, "3.0"),
            ("1.50,.25", 1, "1.75"),
            ("1,-1", 3, "-2"),
            ("-01,1", 0, "-01"),
            ("-0.5,0.25", 1, "-0.25"),
        ] {
            assert_eq!(give(t, i).as_deref(), Some(want), "{t} at {i}");
        }
        for t in ["", "a", "1,", "1,2,3", "1e5", ".", "--1", "1234567890123456"] {
            assert_eq!(Series::parse(t), None, "{t:?}");
        }
        // The largest a series can reach is still a number, not a panic.
        assert!(give("999999999999999,999999999999999.0000000001", usize::MAX).is_some());
    }

    #[test]
    fn the_number_goes_inside_the_codes() {
        let sp = || " ".to_string();
        for (from, place, want) in [
            (r"{\H2x;Room}", Place::Prefix(sp()), r"{\H2x;7 Room}"),
            (r"{\H2x;Room}\P", Place::Suffix(sp()), r"{\H2x;Room 7}\P"),
            (r"\pxqc;{\C1;Room\Ptwo} x", Place::Overwrite, r"\pxqc;{\C1;7}"),
            (r"\S1/2", Place::Suffix(sp()), r"\S1/2; 7"),
            (r"{\H2x;}", Place::Prefix(sp()), r"{\H2x;7}"),
            (r"\H2x", Place::Overwrite, r"\H2x;7"),
            (r"Room\H2x", Place::Suffix(sp()), r"Room 7\H2x"),
            ("", Place::Suffix(sp()), "7"),
            (r"C{\H2x;#}-#", Place::Find("#".into()), r"C{\H2x;7}-7"),
            (r"N{\H2x;o}. x", Place::Find("No.".into()), r"7{\H2x;} x"),
            ("Room", Place::Prefix("{".into()), r"7\{Room"),
            // The `#` that stacks a fraction is not shown; one written with a backslash is.
            (r"\S1\#2#3;", Place::Find("#".into()), r"\S172#3;"),
            // It can be written as its number too.
            (r"\S1\U+0023 2#3;", Place::Find("#".into()), r"\S1\U+0023 273;"),
            (r"\S\%%uA/1;", Place::Find("A".into()), r"\S\%%u7/1;"),
            // A double-byte character is the one it shows.
            (r"\M+1889F", Place::Find("亜".into()), "7"),
            // An unknown code is shown with its backslash.
            (r"\ab;", Place::Find("a".into()), r"\7b;"),
            (r"\ab;", Place::Find(r"\a".into()), r"7b;"),
        ] {
            assert_eq!(numbered(from, Markup::MText, &place, "7").as_deref(), Some(want), "{from} {place:?}");
        }
        assert_eq!(numbered("%%uRoom%%u", Markup::Text, &Place::Prefix(sp()), "7").as_deref(), Some("%%u7 Room%%u"));
        // The letters of a code are not text.
        assert_eq!(numbered(r"\H2x;y", Markup::MText, &Place::Find("H".into()), "7"), None);
        assert_eq!(numbered(r"\S1#2;", Markup::MText, &Place::Find("#".into()), "7"), None);
        assert_eq!(numbered(r"\M+1889F", Markup::MText, &Place::Find("一".into()), "7"), None);
        // A number that makes a code of what is shown as typed would change the text.
        assert_eq!(numbered(r"\U+D800", Markup::Text, &Place::Find("D".into()), "7"), None, "no character: shown as typed");
        assert_eq!(numbered(r"\U+D800", Markup::Text, &Place::Find("U".into()), "7").as_deref(), Some(r"\7+D800"));
        assert_eq!(numbered(r"\U+002", Markup::Text, &Place::Suffix(String::new()), "3"), None);
        assert_eq!(numbered("%%", Markup::Text, &Place::Suffix(String::new()), "1"), None);
        assert_eq!(numbered("%%", Markup::Text, &Place::Suffix(" ".into()), "1").as_deref(), Some("%% 1"));
        assert_eq!(numbered(r"\S1\U+0023 2;", Markup::MText, &Place::Find("#".into()), "7"), None);
        assert_eq!(numbered(r"\S\%%uA/1;", Markup::MText, &Place::Find("u".into()), "7"), None, "it draws a line under the A");
        assert_eq!(numbered(r"a\Pb", Markup::MText, &Place::Find("ab".into()), "7"), None);
    }
}
