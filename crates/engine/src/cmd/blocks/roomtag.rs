//! ROOMTAG: a reference of the user's own block whose area attribute follows a closed outline.
//!
//! The link is xdata on the reference. [`refresh`] works every area out again from its outline and
//! keeps no state; an area it cannot vouch for shows `####` with the reason. A link holds only
//! while the handle it names for its own label is the label's: a copy has another, so its link is
//! dead until [`relink`] finds the outline among the objects copied with it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use cadcraft_doc::{Attrib, Block, Drawing, Entity, EntityKind, EntityStore, Handle, Insert, RawTag, Space, TagKey, set_xdata_app, xdata_of};
use cadcraft_geom::{Bounds2, Polyline, Segment, Vec2, intersect_segments};
use serde_json::{Value, json};

use super::{Grid, attedit, attribs, bedit, new_reference, scale_param};
use crate::cmd::curves::handle_param;
use crate::cmd::inquiry::shapes::first_crossing_with;
use crate::cmd::{CommandSpec, bad, f64_or, has_doc, point_value, str_param};
use crate::{Result, Session};

mod prompts;

const STARTER: &str = "Starter";
const STARTER_UNIT: &str = "CADCRAFT_ROOMTAG_UNIT";
const DRAWING_UNIT: &str = "square drawing units";

#[derive(Default)]
pub(crate) struct Defaults {
    block: String,
    scale: Option<Vec2>,
    by_block: HashMap<String, BlockDefaults>,
}

struct BlockDefaults {
    field: String,
    unit: Option<Unit>,
}

const APP: &str = "CADCRAFT_ROOMTAG";
const UNKNOWN: &str = "####";

/// What a label, or why it has none.
type Found<T> = std::result::Result<T, Trouble>;

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("roomtag", "Room Label...", run)
        .menu(&["Draw", "Block", "Room Label..."])
        .interactive(|_| Ok(Box::new(prompts::RoomTagM::default())))
        .params("{block (existing block name or Starter), height? (when creating Starter; defaults to TEXTSIZE), outline: handle of a closed polyline in the current space, at?: [x,y] (default the middle of the outline), attribs?: {TAG: value}, areaTag? (the attribute that takes the area; default AREA), unit?: \"m2\" | \"ft2\" (for a label that names both), scale?: number | [x, y], rotation? (degrees)} → {handle, area, unknownTags?}. Place a room label linked to a closed polyline. At the command line choose its block (or Starter), the area attribute and unit when asked, the outline, the insertion point and the remaining attributes. Starter updates m² and ft² automatically from drawing units. To keep a fixed unit, edit its unit text to SQM or SQ.FT.")
        .enabled(|s| {
            has_doc(s)?;
            if s.doc().is_ok_and(|d| d.refedit.is_some()) {
                return Err("a block reference is being edited in place; finish with REFCLOSE first".into());
            }
            Ok(())
        })
}

// ---------------- units ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Unit {
    M2,
    Ft2,
}

impl Unit {
    fn label(self) -> &'static str {
        match self {
            Unit::M2 => "m²",
            Unit::Ft2 => "ft²",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum UnitHint {
    Supported(Unit),
    Unsupported,
}

impl UnitHint {
    /// The area unit that one or two lower-case words spell.
    fn spelled(words: &[String]) -> Option<Self> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let unit = match words.as_slice() {
            ["m²" | "m2" | "m^2" | "sqm" | "sqmt" | "sqmtr" | "sqmts" | "م²"]
            | ["sq" | "square", "m" | "mt" | "mtr" | "mts" | "metre" | "metres" | "meter" | "meters"] => Unit::M2,
            ["ft²" | "ft2" | "ft^2" | "sqft" | "sft" | "sf"] | ["sq" | "square", "ft" | "foot" | "feet"] => Unit::Ft2,
            [
                "mm²" | "mm2" | "mm^2" | "cm²" | "cm2" | "cm^2" | "in²" | "in2" | "in^2" | "yd²" | "yd2" | "yd^2" | "sqmm" | "sqcm" | "sqin" | "sqyd"
                | "ha" | "hectare" | "hectares",
            ]
            | ["sq" | "square", "mm" | "cm" | "in" | "inch" | "inches" | "yd" | "yard" | "yards"] => return Some(Self::Unsupported),
            _ => return None,
        };
        Some(Self::Supported(unit))
    }

    fn supported(self) -> Option<Unit> {
        match self {
            Self::Supported(unit) => Some(unit),
            Self::Unsupported => None,
        }
    }
}

/// Text as it is drawn: control codes decoded.
fn decoded(text: &str) -> String {
    cadcraft_fonts::decode_controls(text).into_iter().map(|(c, ..)| c).collect()
}

/// The lower-case words of `text`, with its dots left out (`sq.ft`, `S.F.`) and with them as
/// spaces (`AREA....SF`).
fn readings(text: &str) -> [Vec<String>; 2] {
    [true, false].map(|join_dots| words(text, join_dots).into_iter().map(|(_, word)| word).collect())
}

fn words(text: &str, join_dots: bool) -> Vec<(Range<usize>, String)> {
    let mut words = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), '\0'))) {
        let after_dot = i.checked_sub(1).and_then(|previous| text.as_bytes().get(previous)) == Some(&b'.');
        let leader_dot = c == '.' && (after_dot || text.as_bytes().get(i + 1) == Some(&b'.'));
        if c.is_alphanumeric() || c == '^' || (join_dots && c == '.' && !leader_dot) {
            start.get_or_insert(i);
        } else if let Some(start) = start.take()
            && let Some(word) = text.get(start..i)
        {
            let normalized = word.to_lowercase().replace('.', "");
            if !normalized.is_empty() {
                words.push((start..i, normalized));
            }
        }
    }
    words
}

/// The units named in the text and the byte ranges that spell them, including compact dotted units.
fn unit_mentions(text: &str) -> impl Iterator<Item = (UnitHint, Range<usize>)> + '_ {
    [true, false].into_iter().flat_map(move |join_dots| {
        let tokens = words(text, join_dots);
        let normalized: Vec<_> = tokens.iter().map(|(_, w)| w.trim_start_matches(|c: char| c.is_ascii_digit()).to_string()).collect();
        let mut mentions = Vec::new();
        for n in 1..=2 {
            for (word, tokens) in normalized.windows(n).zip(tokens.windows(n)) {
                if let (Some(unit), Some((first, _)), Some((last, _))) = (UnitHint::spelled(word), tokens.first(), tokens.last()) {
                    mentions.push((unit, first.start..last.end));
                }
            }
        }
        mentions
    })
}

/// The units named anywhere in `text`, also right after a number (`0.00m²`).
fn units_in(text: &str) -> BTreeSet<Unit> {
    unit_mentions(text).filter_map(|(unit, _)| unit.supported()).collect()
}

/// A sample that can settle the AREA field without asking. A heading like ZONE 0 does not.
fn plain_area_sample(text: &str) -> bool {
    let text = text.trim();
    text.is_empty()
        || text.eq_ignore_ascii_case("AREA")
        || text.bytes().all(|c| c == b'0')
        || has_placeholder(text)
        || (has_zeros(text) && (has_decimal(text) || !units_in(text).is_empty()))
        || whole_unit_hint(text).is_some()
}

/// Whether `value` is an area: one number with a unit or nothing around it, or with the words of
/// the label's own `sample` (`NIA: 0.00 m²`). Digits in a name (`Zone 2B`, `A1`) make none.
fn area_value(value: &str, sample: Option<&Sample>) -> bool {
    let chars: Vec<char> = value.trim().chars().collect();
    let Ok([number]) = <[_; 1]>::try_from(numbers(&chars)) else { return false };
    let text = |part: &[char]| part.iter().collect::<String>().trim().to_string();
    let (before, after) = (text(&chars[..number.start]), text(&chars[number.end..]));
    let (own_before, own_after) =
        sample.and_then(|s| Some((text(s.text.get(..s.number.as_ref()?.start)?), text(s.text.get(s.number.as_ref()?.end..)?)))).unwrap_or_default();
    let unit = after.is_empty() || whole_unit_hint(&after).is_some();
    (before == own_before || before.is_empty()) && (unit || after == own_after)
}

/// Whether a label with `sample` could have written `value`, an area: its number in the sample's format.
fn written_from(sample: &str, value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let Ok([number]) = <[_; 1]>::try_from(numbers(&chars)) else { return false };
    let Ok(n) = chars[number].iter().map(|c| if *c == ',' { '.' } else { *c }).collect::<String>().parse::<f64>() else { return false };
    [None, Some(Unit::M2), Some(Unit::Ft2)]
        .into_iter()
        .any(|unit| Sample::new(sample).is_ok_and(|s| decoded(&s.written(n, unit)).trim() == value.trim()))
}

/// The unit that is all `text` says.
fn whole_unit(text: &str) -> Option<Unit> {
    whole_unit_hint(text).and_then(UnitHint::supported)
}

fn whole_unit_hint(text: &str) -> Option<UnitHint> {
    readings(text).iter().find_map(|words| UnitHint::spelled(words))
}

/// An independent number next to the unit, on the same line as the start or end of the unit.
/// Unit spellings such as FT2 and m^2 contain digits of their own, which `numbers` excludes.
fn measurement_beside(text: &str, unit: Range<usize>) -> bool {
    let separator = |c: char| !c.is_alphanumeric();
    let before = text[..unit.start].rsplit('\n').next().unwrap_or_default().trim_end_matches(separator);
    let digit = |c: char| c.is_ascii_digit();
    let number_char = |c: char| digit(c) || SEPARATORS.contains(&c);
    let start = before.trim_end_matches(number_char).len();
    let number = before[start..].trim_start_matches(SEPARATORS);
    let prefix = &before[..before.len() - number.len()];
    let left_number = before.ends_with(digit) && !prefix.ends_with(|c: char| c.is_alphabetic() || c == '^');
    let suffix = text[unit.end..].split('\n').next().unwrap_or_default().trim_start_matches(separator);
    let after_number = suffix.trim_start_matches(number_char);
    let right_number =
        suffix.starts_with(digit) && (!after_number.starts_with(char::is_alphabetic) || unit_mentions(after_number).any(|(_, span)| span.start == 0));
    left_number || text[unit.start..].starts_with(digit) || right_number
}

/// The units fixed text prints. A short code (`SF`, `M2`) given as a finish, floor, level or room
/// (`FLOOR FINISH: FT2`, `LEVEL = SF`) is no unit.
fn printed_units(text: &str) -> impl Iterator<Item = UnitHint> + '_ {
    unit_mentions(text).filter_map(|(hint, span)| {
        let shown = match hint {
            UnitHint::Unsupported => whole_unit_hint(text) == Some(hint),
            _ => !unit_code(&text[span.clone()]) || !code_value(text, span.start),
        };
        (!measurement_beside(text, span) && (shown || heading_units(text).contains(&hint))).then_some(hint)
    })
}

/// Whether what starts at `at` follows a finish, floor, level or room heading and `:` or `=` on its line.
fn code_value(text: &str, at: usize) -> bool {
    let line = text[..at].rsplit('\n').next().unwrap_or_default().trim_end();
    line.strip_suffix([':', '=']).is_some_and(|heading| {
        let words = words(heading, false);
        let says = |names: &[&str]| words.iter().any(|(_, w)| names.contains(&w.as_str()));
        says(&["finish", "floor", "level", "room"]) && !says(&["area", "net", "gross"])
    })
}

/// The units a heading gives in brackets, beside AREA, or after AREA IN.
fn heading_units(text: &str) -> BTreeSet<UnitHint> {
    let bracketed = text.match_indices(['(', '[']).filter_map(|(i, mark)| {
        let (inside, _) = text.get(i + mark.len()..)?.split_once([')', ']'])?;
        let unit = whole_unit_hint(inside)?;
        let heading = text[..i].rsplit('\n').next().unwrap_or_default();
        let area_heading = || words(heading, false).iter().any(|(_, word)| matches!(word.as_str(), "area" | "net" | "gross"));
        (!measurement_beside(text, i..i + mark.len() + inside.len() + 1) && (unit != UnitHint::Unsupported || area_heading())).then_some(unit)
    });
    let mut out: BTreeSet<UnitHint> = bracketed.collect();
    for join_dots in [true, false] {
        let tokens = words(text, join_dots);
        let area = |i: Option<usize>| i.and_then(|i| tokens.get(i)).is_some_and(|(_, w)| w == "area");
        for n in 1..=2 {
            for (i, unit) in tokens.windows(n).enumerate() {
                let after_area_in = area(i.checked_sub(2)) && tokens[i - 1].1 == "in";
                if (area(i.checked_sub(1)) || after_area_in || area(i.checked_add(n)))
                    && let (Some((first, _)), Some((last, _))) = (unit.first(), unit.last())
                    && !measurement_beside(text, first.start..last.end)
                {
                    out.extend(whole_unit_hint(&text[first.start..last.end]));
                }
            }
        }
    }
    out
}

/// Short spellings can be room, floor or finish codes rather than units.
fn unit_code(text: &str) -> bool {
    readings(text).iter().any(|w| matches!(w.as_slice(), [w] if matches!(w.as_str(), "m2" | "sf" | "ft2" | "mm2" | "cm2" | "in2" | "yd2" | "ha")))
}

/// The unit another visible attribute of the label prints for the area.
fn units_beside(tag: &str, default: &str, value: &str) -> BTreeSet<UnitHint> {
    if is_area_sample(tag, default) {
        return BTreeSet::new(); // an area of its own, with its own unit
    }
    let mut out = heading_units(value);
    out.extend(whole_unit_hint(value).filter(|_| {
        !unit_code(value)
            || ["UNIT", "UNITS", "UOM", "AREA_UNIT", "AREA_UNITS", "AREA_UOM"].iter().any(|t| tag.eq_ignore_ascii_case(t))
            || whole_unit_hint(default).is_some_and(|hint| hint != UnitHint::Unsupported || !unit_code(default))
    }));
    out
}

// ---------------- the sample ----------------

const SEPARATORS: [char; 2] = ['.', ','];

/// The numbers in `text`: digits with separators between them. Digits after a letter (`A1`, `m2`)
/// or a caret are part of a name.
fn numbers(text: &[char]) -> Vec<Range<usize>> {
    let digit = |i: usize| text.get(i).is_some_and(char::is_ascii_digit);
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let start = i;
        while digit(i) || (text.get(i).is_some_and(|c| SEPARATORS.contains(c)) && digit(i + 1)) {
            i += 1;
        }
        let name = start.checked_sub(1).and_then(|b| text.get(b)).is_some_and(|c| c.is_alphabetic() || *c == '^');
        if !name {
            out.push(start..i);
        }
    }
    out
}

/// Whether `text` has zeros for a number.
fn has_zeros(text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let found = numbers(&text);
    !found.is_empty() && found.into_iter().all(|r| text.get(r).is_some_and(|n| n.iter().all(|c| *c == '0' || SEPARATORS.contains(c))))
}

/// Whether a default shows where an area goes. NUMBER can use an integer zero as a room number.
fn is_area_sample(tag: &str, text: &str) -> bool {
    let text = text.trim();
    has_placeholder(text) || (has_zeros(text) && (!tag.eq_ignore_ascii_case("NUMBER") || has_decimal(text) || !units_in(text).is_empty()))
}

/// An integer after ':' or '=' is a possible secondary measurement. In the retained field,
/// require a zero placeholder or other measurement evidence when the integer has a heading.
fn measurement_default(tag: &str, text: &str, allow_labeled_integer: bool) -> bool {
    if has_placeholder(text) {
        return true;
    }
    let chars: Vec<_> = text.trim().chars().collect();
    sample_number(&chars).is_ok_and(|n| {
        n.is_some_and(|n| {
            let prefix = chars.get(..n.start).unwrap_or_default();
            let suffix = chars.get(n.end..).unwrap_or_default();
            let number = chars.get(n).unwrap_or_default();
            let labeled = matches!(prefix.iter().rev().find(|c| !c.is_whitespace()), Some(':' | '='));
            !units_in(text).is_empty()
                || number.iter().any(|c| SEPARATORS.contains(c))
                || (!tag.eq_ignore_ascii_case("NUMBER")
                    && suffix.iter().all(|c| !c.is_alphanumeric())
                    && (prefix.iter().all(|c| !c.is_alphanumeric()) || (labeled && allow_labeled_integer) || number.iter().all(|c| *c == '0')))
        })
    })
}

/// A default that is a measurement of its own, its unit beside the number (`18.35 m²`).
fn explicit_measurement(tag: &str, text: &str) -> bool {
    unit_mentions(text).any(|(_, span)| measurement_beside(text, span)) && measurement_default(tag, text, true)
}

/// When another measurement appears, a zero or decimal pattern alone cannot tell
/// an area heading from a descriptive code. Leave ambiguous replacements untouched.
fn retains_measurement(tag: &str, text: &str) -> bool {
    let normalized;
    let text = if has_placeholder(text) {
        let Ok(sample) = Sample::new(text) else { return false };
        normalized = sample.text.iter().collect::<String>();
        normalized.as_str()
    } else {
        text
    };
    if !measurement_default(tag, text, false) {
        return false;
    }
    !units_in(text).is_empty()
        || words(text, false).iter().all(|(_, word)| word.bytes().all(|c| c.is_ascii_digit()) || matches!(word.as_str(), "area" | "net" | "gross"))
}

fn has_decimal(text: &str) -> bool {
    let chars: Vec<_> = text.chars().collect();
    numbers(&chars).into_iter().any(|n| chars.get(n).is_some_and(|n| n.iter().any(|c| SEPARATORS.contains(c))))
}

fn is_x(c: &char) -> bool {
    matches!(c, 'X' | 'x')
}

/// Find decimal placeholder candidates, including mixed digits to reject in a selected sample.
fn placeholders(text: &[char]) -> impl Iterator<Item = Range<usize>> + '_ {
    let digit_or_x = |c: &&char| c.is_ascii_digit() || is_x(c);
    text.iter().enumerate().filter(|(_, c)| SEPARATORS.contains(c)).filter_map(move |(i, _)| {
        let start = i - text[..i].iter().rev().take_while(digit_or_x).count();
        let end = i + 1 + text[i + 1..].iter().take_while(digit_or_x).count();
        (start < i && end > i + 1 && text[start..end].iter().any(is_x)).then_some(start..end)
    })
}

/// Only decimal runs of Xs separated from preceding words count as measurement evidence.
fn has_placeholder(text: &str) -> bool {
    let chars: Vec<_> = text.chars().collect();
    placeholders(&chars).any(|span| {
        let follows_word = span.start.checked_sub(1).is_some_and(|i| chars[i].is_alphabetic() || chars[i] == '^');
        !follows_word && !chars[span].iter().any(char::is_ascii_digit)
    })
}

fn sample_number(text: &[char]) -> Found<Option<Range<usize>>> {
    let found = numbers(text);
    let [number] = found.as_slice() else {
        return if found.is_empty() { Ok(None) } else { Err(Trouble::Sample) };
    };
    let digits = text.get(number.clone()).unwrap_or_default();
    let mut parts = digits.split(|c| SEPARATORS.contains(c));
    let (whole, decimals, more) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
    let thousands = decimals.is_some_and(|d| d.len() == 3) && whole.iter().any(|c| *c != '0');
    // `.00`, but not the dots that lead to a number (`AREA....0.00`).
    let before = |n: usize| number.start.checked_sub(n).and_then(|i| text.get(i));
    let no_whole = matches!(before(1), Some(',')) || (matches!(before(1), Some('.')) && !matches!(before(2), Some('.')));
    // A hyphen can separate a heading from its number, as in NET-0.00.
    let negative = before(1) == Some(&'\u{2212}') || (before(1) == Some(&'-') && before(2).is_none_or(|c| !c.is_alphanumeric()));
    if more.is_some() || thousands || no_whole || negative {
        return Err(Trouble::Sample);
    }
    Ok(Some(number.clone()))
}

struct Sample {
    controls: Vec<(char, bool, bool)>,
    text: Vec<char>,
    number: Option<Range<usize>>,
    units: BTreeSet<Unit>,
}

impl Sample {
    /// Normalize one placeholder and check the pattern before resolving units or choosing an outline.
    fn new(raw: &str) -> Found<Self> {
        let mut controls = cadcraft_fonts::decode_controls(raw);
        let mut text: Vec<_> = controls.iter().map(|(c, ..)| *c).collect();
        let mark = placeholders(&text).next();
        if let Some(span) = &mark {
            if text[span.clone()].iter().any(char::is_ascii_digit) || !numbers(&text).is_empty() {
                return Err(Trouble::Sample);
            }
            for i in span.clone() {
                if is_x(&text[i]) {
                    text[i] = '0';
                    controls[i].0 = '0';
                }
            }
            if placeholders(&text).next().is_some() {
                return Err(Trouble::Sample);
            }
        }
        let number = sample_number(&text)?;
        if mark.is_some() && number.is_none() {
            return Err(Trouble::Sample);
        }
        let shown: String = text.iter().collect();
        let mut units = BTreeSet::new();
        for (hint, span) in unit_mentions(&shown) {
            match hint {
                UnitHint::Supported(unit) => {
                    units.insert(unit);
                }
                UnitHint::Unsupported
                    if measurement_beside(&shown, span) || whole_unit_hint(&shown) == Some(hint) || heading_units(&shown).contains(&hint) =>
                {
                    return Err(Trouble::UnsupportedUnit);
                }
                UnitHint::Unsupported => {}
            }
        }
        if number.is_some() && units.len() > 1 {
            return Err(Trouble::SampleUnits);
        }
        Ok(Self { controls, text, number, units })
    }

    /// Write the measurement with the sample's number format and unit spelling.
    fn written(self, area: f64, unit: Option<Unit>) -> String {
        let Some(number) = self.number else {
            let number = rounded(area, 2);
            let text: String = self.text.into_iter().collect();
            return match unit_mentions(&text).find(|(hint, _)| hint.supported().is_some_and(|u| Some(u) == unit)) {
                Some((_, span)) => format!("{number} {}", &text[span]),
                None => number,
            };
        };
        let digits = self.text.get(number.clone()).unwrap_or_default();
        let fraction = digits.split(|c| SEPARATORS.contains(c)).nth(1);
        let mut shown = rounded(area, fraction.map_or(0, <[char]>::len));
        if digits.contains(&',') {
            shown = shown.replace('.', ",");
        }
        let mut out = String::new();
        let (mut under, mut over) = (false, false);
        for (i, (c, u, o)) in self.controls.into_iter().enumerate() {
            if u != under {
                out.push_str("%%u");
            }
            if o != over {
                out.push_str("%%o");
            }
            (under, over) = (u, o);
            if number.contains(&i) {
                // Align at the right so fractional digits keep their original decoration.
                if i == number.start {
                    out.push_str(&shown[..shown.len().saturating_sub(number.len())]);
                }
                if let Some(index) = shown.len().checked_sub(number.end - i) {
                    out.push(char::from(shown.as_bytes()[index]));
                }
                continue;
            }
            match c {
                '%' => out.push_str("%%%"),
                c => out.push(c),
            }
        }
        out
    }
}

/// `v` with `decimals` places, a half rounded up as on paper, also where binary holds it a hair low.
fn rounded(v: f64, decimals: usize) -> String {
    let places = decimals.min(12);
    let power = 10f64.powi(i32::try_from(places).unwrap_or(0));
    format!("{:.places$}", (v * power * (1.0 + 1e-12)).round() / power)
}

// ---------------- the outline ----------------

/// Why a label shows no area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    Gone,
    NotPolyline,
    Open,
    Crosses,
    Unchecked,
    NoArea,
    Copied,
    InBlock,
    NoField,
    ExternalBlock,
    PendingSync,
    Sample,
    SampleUnits,
    UnsupportedUnit,
    NoUnits,
    BothUnits,
    Ambiguous,
    Repurposed,
}

impl Trouble {
    fn text(self) -> &'static str {
        match self {
            Trouble::Gone => "the outline is gone; if it was drawn again, run ROOMTAG again",
            Trouble::NotPolyline => "the outline must be a closed polyline",
            Trouble::Open => "the outline is not closed",
            Trouble::Crosses => "the outline crosses itself",
            Trouble::Unchecked => "the outline has more than 4,000 edges, too many to check",
            Trouble::NoArea => "the outline has no area",
            Trouble::Copied => "copied without its outline; run ROOMTAG again",
            Trouble::InBlock => "inside a block, where an area does not follow its outline",
            Trouble::NoField => "the block no longer has the area attribute; run ROOMTAG again",
            Trouble::ExternalBlock => "a room label needs a local block; bind the xref first",
            Trouble::PendingSync => "the area attribute was renamed; run ATTSYNC to show its area",
            Trouble::Sample => "the area attribute's default needs one plain number; use 0 or 0.00",
            Trouble::SampleUnits => "the area attribute's default names both m² and ft²; use one unit in the sample",
            Trouble::UnsupportedUnit => "the label names an unsupported area unit; use m² or ft²",
            Trouble::NoUnits => "the label names a unit but the drawing has none; set the drawing units first (UNITS)",
            Trouble::BothUnits => "the label names both m² and ft²",
            Trouble::Ambiguous => "its block has more than one attribute with the area tag; rename one, then run ROOMTAG again",
            Trouble::Repurposed => "its area attribute holds text that is no area; run ROOMTAG again to choose the attribute",
        }
    }
    /// Whether the link ends with it. An outline that is only missing may come back (Undo, OOPS).
    fn ends_link(self) -> bool {
        matches!(self, Trouble::Copied | Trouble::InBlock | Trouble::NoField | Trouble::ExternalBlock | Trouble::Ambiguous | Trouble::Repurposed)
    }
}

/// The closed polyline `e` draws, if its area can be trusted. `checked`: it is known not to cross
/// itself, which takes long to find out for thousands of edges.
fn outline(e: &Entity, checked: bool) -> Found<Polyline> {
    let EntityKind::LwPolyline(pl) = &e.kind else { return Err(Trouble::NotPolyline) };
    if pl.vertices.iter().any(|v| !v.p.is_finite() || !v.bulge.is_finite()) {
        return Err(Trouble::NoArea);
    }
    let size = Bounds2::from_points(pl.vertices.iter().map(|v| v.p));
    let same = |a: Vec2, b: Vec2| a.dist(b) <= 1e-9 * size.min.dist(size.max);
    let ends_meet = pl.vertices.len() > 1 && pl.vertices.first().zip(pl.vertices.last()).is_some_and(|(a, z)| same(a.p, z.p));
    if !pl.closed && !ends_meet {
        return Err(Trouble::Open);
    }
    // A corner repeated by the next one (the last by the first) draws nothing.
    let next = pl.vertices.iter().cycle().skip(1);
    let vertices: Vec<_> = pl.vertices.iter().zip(next).filter(|(v, n)| !same(v.p, n.p)).map(|(v, _)| *v).collect();
    let g = Polyline { vertices, closed: true };
    let around = g.len();
    // Corners on one line enclose nothing, though walls that run back along it meet themselves.
    let start = g.vertices.first().map_or(Vec2::ZERO, |v| v.p);
    let far = g.vertices.iter().map(|v| v.p).fold(start, |f, p| if start.dist(p) > start.dist(f) { p } else { f });
    if g.vertices.iter().all(|v| v.bulge == 0.0 && (v.p - start).cross((far - start).normalized()).abs() <= 1e-9 * around) {
        return Err(Trouble::NoArea);
    }
    if !checked {
        let origin = g.vertices.first().map_or(Vec2::ZERO, |v| v.p);
        let local = Polyline { vertices: g.vertices.iter().map(|v| cadcraft_geom::PolyVertex { p: v.p - origin, ..*v }).collect(), closed: true };
        let coordinate_error = 16.0 * f64::EPSILON * size.min.len().max(size.max.len());
        let segments = local.segments();
        match first_crossing_with(&segments, |a, b| boundary_contact(a, b, &[], coordinate_error)) {
            (_, true) => return Err(Trouble::Unchecked),
            (Some(_), _) => return Err(Trouble::Crosses),
            _ if neighbours_cross(&segments, coordinate_error) => return Err(Trouble::Crosses),
            _ => {}
        }
    }
    if g.area().abs() <= 1e-9 * around * around { Err(Trouble::NoArea) } else { Ok(g) }
}

/// Allow one computed intersection per shared corner. A second root by the same corner is a crossing.
fn neighbours_cross(segs: &[Segment], coordinate_error: f64) -> bool {
    segs.iter().zip(segs.iter().cycle().skip(1)).any(|(a, b)| {
        let edge_scale = a.len().max(b.len());
        // A wall that turns straight back runs along the one before it, where crossing points find none.
        if let (Segment::Line(p), Segment::Line(q)) = (a, b) {
            let back = q.b - q.a;
            if back.cross(p.dir()).abs() <= 1e-6 * edge_scale + coordinate_error && back.dot(p.dir()) < 0.0 {
                return true;
            }
        }
        let line_arc = match (a, b) {
            (Segment::Line(line), Segment::Arc { arc, .. }) => Some((line, arc, line.b, -line.dir())),
            (Segment::Arc { arc, .. }, Segment::Line(line)) => Some((line, arc, line.a, line.dir())),
            _ => None,
        };
        if let Some((line, arc, corner, ray)) = line_arc {
            // The corner is a known root. Factor it out so rounding at a tangent cannot
            // split that contact into two apparent intersections.
            let distance = 2.0 * (arc.center - corner).dot(ray);
            let tolerance = coordinate_error + 16.0 * f64::EPSILON * edge_scale;
            let length = line.len();
            return distance > tolerance
                && distance <= length + tolerance
                && (segs.len() != 2 || (distance - length).abs() > tolerance)
                && arc.contains_angle(arc.center.angle_to(corner + ray * distance));
        }
        // Two arcs that make a round room share both corners.
        let corners = [a.end(), a.start()];
        let shared = if segs.len() == 2 { &corners[..] } else { &corners[..1] };
        boundary_contact(a, b, shared, coordinate_error).is_some()
    })
}

fn boundary_contact(a: &Segment, b: &Segment, shared: &[Vec2], coordinate_error: f64) -> Option<Vec2> {
    if let (Segment::Arc { arc: arc_a, .. }, Segment::Arc { arc: arc_b, .. }) = (a, b) {
        let roundoff = coordinate_error + 16.0 * f64::EPSILON * arc_a.radius.max(arc_b.radius);
        if arc_a.center.dist(arc_b.center) <= roundoff && (arc_a.radius - arc_b.radius).abs() <= roundoff {
            // The centres of arcs cut from one circle can differ by a few ulps after rotation.
            // Test the sweeps for overlap instead of intersecting those nearly identical circles.
            // Midpoints catch identical sweeps whose endpoints are both shared.
            return [(a, arc_b), (b, arc_a)]
                .into_iter()
                .flat_map(|(segment, other)| [segment.start(), segment.mid(), segment.end()].map(|p| (p, other)))
                .find(|(p, other)| shared.iter().all(|corner| p.dist(*corner) > roundoff) && other.contains_angle(other.center.angle_to(*p)))
                .map(|(p, _)| p);
        }
    }
    let mut intersections = intersect_segments(a, b);
    for corner in shared {
        let tol = 1e-6 * a.len().max(b.len()) + coordinate_error;
        if let Some(i) = intersections.iter().position(|p| p.dist(*corner) <= tol) {
            intersections.swap_remove(i);
        }
    }
    intersections.first().copied()
}

// ---------------- the link ----------------

#[derive(Clone)]
struct Link {
    outline: Handle,
    /// The label the link was made for.
    own: Handle,
    /// How many times it was copied or taken to another drawing without being linked again: a `-`
    /// before the handle for each, so a number that repeats there never brings it to life.
    cuts: usize,
    field: String,
    /// The answer for a label that names both units.
    unit: Option<Unit>,
    /// The old attribute still on the reference until ATTSYNC.
    pending: Option<String>,
    /// Other displayed attribute tags and their current definition tags until ATTSYNC.
    renamed: Vec<(String, String)>,
}

const PENDING_FIELD: &str = "pending:";
const RENAMED_ATTRIBUTE: &str = "att-rename:";

impl Link {
    /// The link of an object, if it has one. One that cannot be read is dead.
    fn of(e: &Entity) -> Option<Link> {
        if e.common.xdata.is_empty() {
            return None;
        }
        let groups = xdata_of(&e.common.xdata, APP)?;
        let mut texts = groups.iter().filter(|t| t.code == 1000).map(|t| t.value.trim());
        let outline = groups.iter().find(|t| t.code == 1005).and_then(|t| Handle::parse_hex(&t.value));
        let own = texts.next().unwrap_or_default();
        let hex = own.trim_start_matches('-');
        let field = texts.next().filter(|tag| !tag.is_empty());
        let mut unit = None;
        let mut pending = None;
        let mut renamed = Vec::new();
        while let Some(text) = texts.next() {
            if let Some(old) = text.strip_prefix(PENDING_FIELD).filter(|old| !old.is_empty()) {
                pending = Some(old.to_string());
            } else if let Some(old) = text.strip_prefix(RENAMED_ATTRIBUTE).filter(|old| !old.is_empty()) {
                if let Some(new) = texts.next() {
                    renamed.push((old.to_string(), new.to_string()));
                }
            } else if unit.is_none() {
                unit = whole_unit(text);
            }
        }
        // Two cuts: nothing revives an invalid link.
        let (outline, own, cuts) = outline
            .filter(|_| field.is_some())
            .zip(Handle::parse_hex(hex).filter(|h| *h != Handle(0)))
            .map_or((Handle(0), Handle(0), 2), |(outline, handle)| (outline, handle, own.len().saturating_sub(hex.len())));
        let field = field.unwrap_or("AREA").to_string();
        Some(Link { outline, own, cuts, field, unit, pending, renamed })
    }

    fn write(&self, e: &mut Entity) {
        let group = |code: i32, value: String| RawTag { code, value };
        let own = format!("{}{}", "-".repeat(self.cuts), self.own.hex());
        let mut groups = vec![group(1005, self.outline.hex()), group(1000, own), group(1000, self.field.clone())];
        groups.extend(self.unit.map(|u| group(1000, if u == Unit::M2 { "m2" } else { "ft2" }.into())));
        groups.extend(self.pending.as_ref().map(|old| group(1000, format!("{PENDING_FIELD}{old}"))));
        for (old, new) in &self.renamed {
            groups.extend([group(1000, format!("{RENAMED_ATTRIBUTE}{old}")), group(1000, new.clone())]);
        }
        set_xdata_app(&mut e.common.xdata, APP, Some(&groups));
    }

    fn belongs_to(&self, label: Handle) -> bool {
        (self.cuts, self.own) == (0, label)
    }

    fn displayed_field(&self) -> &str {
        self.pending.as_deref().unwrap_or(&self.field)
    }

    fn definition_tag<'a>(&'a self, shown: &'a str) -> &'a str {
        if self.displayed_field().eq_ignore_ascii_case(shown) {
            &self.field
        } else {
            self.renamed.iter().find(|(old, _)| old.eq_ignore_ascii_case(shown)).map_or(shown, |(_, new)| new)
        }
    }

    fn rename(&mut self, ins: &Insert, old: &str, new: &str) -> Option<bool> {
        let area = self.field.eq_ignore_ascii_case(old);
        if area {
            self.pending.get_or_insert_with(|| old.to_string());
            self.field = new.to_string();
        } else if let Some((_, target)) = self.renamed.iter_mut().find(|(_, target)| target.eq_ignore_ascii_case(old)) {
            *target = new.to_string();
        } else {
            let a = ins.attribs.iter().find(|a| self.definition_tag(&a.tag).eq_ignore_ascii_case(old))?;
            self.renamed.push((a.tag.clone(), new.to_string()));
        }
        Some(area)
    }
}

pub(crate) fn is_label(e: &Entity) -> bool {
    Link::of(e).is_some()
}

/// The link of `e`, a copy or an object taken out of another drawing, is dead until [`relink`]
/// revives it.
pub(crate) fn cut(e: &mut Entity) {
    if let Some(mut link) = Link::of(e) {
        link.cuts = (link.cuts + 1).min(2);
        link.write(e);
    }
}

/// Link `e`, which was [`cut`] once, to the copy of its outline when that is in `copies` (old
/// handle to new). A link that was dead before stays dead.
fn revive(e: &mut Entity, copied: impl Fn(Handle) -> Option<Handle>) {
    if let Some(mut link) = Link::of(e).filter(|l| l.cuts == 1)
        && copied(link.own) == Some(e.handle)
        && let Some(outline) = copied(link.outline)
    {
        (link.cuts, link.own, link.outline) = (0, e.handle, outline);
        link.write(e);
    }
}

/// Labels among the copies (old and new handle of each object) follow the copies of their
/// outlines. Every copy was [`cut`].
pub(crate) fn relink(d: &mut Drawing, copies: &[(Handle, Handle)]) {
    let labels: Vec<Handle> = copies.iter().map(|(_, new)| *new).filter(|h| d.entity(*h).is_some_and(|e| Link::of(e).is_some())).collect();
    if labels.is_empty() {
        return;
    }
    let map: HashMap<Handle, Handle> = copies.iter().copied().collect();
    for h in labels {
        let _ = d.modify_entity(h, |e| revive(e, |h| map.get(&h).copied()));
    }
}

/// [`relink`] for copies that are not in a space of the drawing.
pub(super) fn relink_objects(ents: &mut [Entity], copies: &BTreeMap<Handle, Handle>) {
    ents.iter_mut().for_each(|e| revive(e, |h| copies.get(&h).copied()));
}

/// Follow a known BATTMAN rename. Until ATTSYNC creates the new attribute, the old one
/// still shows on the reference, so clear its measurement immediately.
pub(super) fn rename_attribute(e: &mut Entity, old: &str, new: &str) -> Option<bool> {
    let mut link = Link::of(e)?;
    if let EntityKind::Insert(ins) = &e.kind
        && let Some(area) = link.rename(ins, old, new)
    {
        link.write(e);
        return Some(area);
    }
    Some(false)
}

/// Match stale tags to their new definitions when syncing, carrying the label's entered values.
pub(super) fn prepare_field_sync(e: &mut Entity) {
    if let Some(link) = Link::of(e)
        && let EntityKind::Insert(ins) = &mut e.kind
    {
        for a in &mut ins.attribs {
            let tag = link.definition_tag(&a.tag);
            if tag != a.tag {
                a.tag = tag.to_string();
            }
        }
    }
}

/// After ATTSYNC installs the new field, seed it with an unknown area. Only a live link can
/// replace it with a measurement in the refresh pass.
pub(super) fn complete_field_sync(e: &mut Entity) {
    if let Some(mut link) = Link::of(e) {
        if link.pending.take().is_some() {
            show(e, &link.field, UNKNOWN);
        } else if link.renamed.is_empty() {
            return;
        }
        link.renamed.clear();
        link.write(e);
    }
}

fn protected_references(d: &Drawing) -> impl Iterator<Item = (Link, &Insert)> {
    let spaces = std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.iter().filter(|(name, b)| !name.contains('|') && b.xref_path.is_none()).map(|(_, b)| &b.entities));
    spaces.flat_map(|store| store.iter()).filter_map(|e| {
        let EntityKind::Insert(ins) = &e.kind else { return None };
        Some((Link::of(e)?, ins))
    })
}

/// A room-label field that must remain editable, including disconnected and pending labels.
fn protected_field<T>(d: &Drawing, block: &str, check: impl Fn(Link, &Insert) -> Option<T>) -> Option<T> {
    let target = d.block(block)?;
    protected_references(d).find_map(|(link, ins)| {
        let same_block =
            d.block(&ins.block).is_some_and(|b| Arc::ptr_eq(b, target)) || definition(d, &ins.block).is_some_and(|b| Arc::ptr_eq(b, target));
        same_block.then(|| check(link, ins)).flatten()
    })
}

pub(super) fn protects_field(d: &Drawing, block: &str, field: &str) -> bool {
    protected_field(d, block, |link, _| link.field.eq_ignore_ascii_case(field).then_some(())).is_some()
}

pub(super) fn has_protected_labels(d: &Drawing, block: &str) -> bool {
    protected_field(d, block, |_, _| Some(())).is_some()
}

fn pending_removal(link: &Link, block: &str) -> Option<String> {
    // Removing the area definition ends the link, which also stores deferred attribute renames.
    (!link.renamed.is_empty()).then(|| {
        format!("close the Block Editor if open, then run ATTSYNC on block \"{block}\" to keep renamed values before removing {}", link.field)
    })
}

pub(super) fn check_removal(d: &Drawing, block: &str, tag: &str, sync: bool) -> Result<()> {
    protected_field(d, block, |link, ins| {
        if !link.field.eq_ignore_ascii_case(tag) {
            return None;
        }
        // A dynamic label reads the default from its parent, so its link would outlive the attribute.
        let own = d.block(&ins.block).zip(d.block(block)).is_some_and(|(shown, target)| Arc::ptr_eq(shown, target));
        if let Some(parent) = definition(d, &ins.block).filter(|parent| own && !d.block(block).is_some_and(|b| Arc::ptr_eq(b, parent))) {
            return Some(format!(
                "Cannot remove {tag} from block \"{block}\": a dynamic room label made from block \"{}\" shows its area there.",
                parent.name
            ));
        }
        (!sync).then(|| pending_removal(&link, block)).flatten()
    })
    .map_or(Ok(()), |why| Err(bad("battman", why)))
}

pub(super) fn check_unit_change(d: &Drawing, proposed: &Block, rename: Option<(&str, &str)>, sync: bool, cmd: &str) -> Result<()> {
    let Some(original) = d.block(&proposed.name) else { return Ok(()) };
    let already_defined = std::ptr::eq(original.as_ref(), proposed);
    let before: Vec<_> = area_definitions(original.entities.iter().map(AsRef::as_ref)).collect();
    let proposed_defs: Vec<_> = area_definitions(proposed.entities.iter().map(AsRef::as_ref)).collect();
    let proposed_editable = attribs::attdefs(proposed);
    protected_field(d, &proposed.name, |link, ins| {
        let shown = d.block(&ins.block);
        let effective = definition(d, &ins.block)?;
        let direct = shown.is_some_and(|b| Arc::ptr_eq(b, original));
        if already_defined && (!direct || link.renamed.is_empty()) {
            return None;
        }
        let parent;
        let changes_defaults = Arc::ptr_eq(effective, original);
        let (before, after) = if changes_defaults {
            (before.as_slice(), proposed_defs.as_slice())
        } else {
            // Sync uses the anonymous block's tags, but the reading uses its parent's defaults.
            parent = area_definitions(effective.entities.iter().map(AsRef::as_ref)).collect::<Vec<_>>();
            (parent.as_slice(), parent.as_slice())
        };
        let reference_rename = rename.filter(|_| direct);
        let reference_defs = (direct && !changes_defaults).then_some(proposed_defs.as_slice());
        lost_attribute_unit(ins, &link, before, after, reference_rename, sync && direct, reference_defs).filter(|_| {
            let Some(shown) = shown else { return true };
            let before = Look::of_block(d, shown, effective);
            let after = Look::of_block(d, if direct { proposed } else { shown }, if changes_defaults { proposed } else { effective });
            !fixed_unit_preserved(&before, &after, ins, link, reference_rename, direct.then_some(&proposed_editable), sync && direct)
        })
    })
    .map_or(Ok(()), |why| Err(bad(cmd, why)))
}

/// An unchanged fixed unit can cover a redundant hint if it is the label's sole unit throughout the
/// rename, now and once ATTSYNC gives the reference the attributes `sync_defs` define.
fn fixed_unit_preserved(
    before: &Look,
    after: &Look,
    ins: &Insert,
    mut link: Link,
    rename: Option<(&str, &str)>,
    sync_defs: Option<&[&Attrib]>,
    sync: bool,
) -> bool {
    let fixed = before.printed_by(ins);
    if fixed.len() != 1 || fixed.contains(&UnitHint::Unsupported) {
        return false;
    }
    let only_fixed = |look: &Look, ins: &Insert, shown: &str, link: &Link| {
        look.default(&link.field)
            .and_then(|(_, stored)| Sample::new(stored).ok())
            .is_some_and(|sample| look.printed_by(ins) == fixed && named_units(&sample, look, ins, shown, Some(link)) == fixed)
    };
    if !only_fixed(before, ins, link.displayed_field(), &link) {
        return false;
    }
    if let Some((old, new)) = rename {
        link.rename(ins, old, new);
    }
    if after.printed_by(ins) != fixed || (!sync && !only_fixed(after, ins, link.displayed_field(), &link)) {
        return false;
    }
    // A deferred direct rename also has to survive ATTSYNC, as does an attribute it adds over a
    // constant. Syncing the parent never installs its attributes on a reference to the anonymous block.
    let Some(defs) = sync_defs else { return true };
    let mut synced = ins.clone();
    for a in &mut synced.attribs {
        a.tag = link.definition_tag(&a.tag).to_string();
    }
    // Where the attributes go does not matter to the reading: any base point will do.
    synced.attribs = attribs::synced(&Block::new(""), defs, &synced);
    link.pending = None;
    link.renamed.clear();
    only_fixed(after, &synced, &link.field, &link)
}

/// What a reference draws of a definition being replaced.
#[derive(Clone, Copy)]
enum Drawn<'a> {
    /// The definition itself, and after the next ATTSYNC its attributes.
    Itself,
    /// A dynamic block of its own, which the replacement leaves as it is.
    Own(&'a [&'a Entity]),
    /// Something its fixed text cannot be told from.
    Unknown,
}

impl Drawn<'_> {
    fn of(reference: &str, definition: &str) -> Self {
        if reference.eq_ignore_ascii_case(definition) { Drawn::Itself } else { Drawn::Unknown }
    }
}

/// A whole definition `before` replaced by `after` without a rename.
fn lost_unit_on_redefinition(d: &Drawing, ins: &Insert, link: &Link, drawn: Drawn, before: &[&Entity], after: &[&Entity]) -> Option<String> {
    fn defs<'a>(ents: &[&'a Entity]) -> Vec<(&'a Attrib, bool)> {
        area_definitions(ents.iter().copied()).collect()
    }
    fn editable<'a>(ents: &[&'a Entity]) -> Vec<&'a Attrib> {
        defs(ents).into_iter().filter(|(a, _)| !a.constant).map(|(a, _)| a).collect()
    }
    lost_attribute_unit(ins, link, &defs(before), &defs(after), None, false, None).filter(|_| {
        let (was, now, sync) = match drawn {
            Drawn::Itself => (before, after, true),
            Drawn::Own(shown) => (shown, shown, false),
            Drawn::Unknown => return true,
        };
        let (old, new) = (editable(before), editable(after));
        let (was, now) = (Look::of_parts(d, was.iter().copied(), &old), Look::of_parts(d, now.iter().copied(), &new));
        !fixed_unit_preserved(&was, &now, ins, link.clone(), None, sync.then_some(new.as_slice()), false)
    })
}

fn compatible_field(defs: &[(&Attrib, bool)], block: &str, link: &Link, required: bool) -> std::result::Result<(), String> {
    check_unique_tags(block, defs.iter().filter(|(a, _)| !a.constant).map(|(a, _)| a.tag.as_str()))?;
    if eligible_field(defs, block, &link.field)?.is_none() {
        let reuses_pending = link.pending.as_ref().is_some_and(|shown| defs.iter().any(|(a, _)| a.tag.eq_ignore_ascii_case(shown)));
        if required || reuses_pending {
            return Err(format!("block \"{block}\" has no area attribute {} for the room label; copy or place the label again", link.field));
        }
    }
    Ok(())
}

fn check_unique_tags<'a>(block: &str, tags: impl Iterator<Item = &'a str>) -> std::result::Result<(), String> {
    let mut seen = BTreeSet::new();
    for tag in tags {
        if !seen.insert(TagKey(tag)) {
            return Err(format!(
                "attribute {tag} must be the only editable attribute of room label block \"{block}\" with that tag; rename one of the attributes"
            ));
        }
    }
    Ok(())
}

fn check_reference_tags(ins: &Insert, link: &Link) -> std::result::Result<(), String> {
    check_unique_tags(&ins.block, ins.attribs.iter().map(|a| link.definition_tag(&a.tag)))
}

pub(super) fn check_sync_tags(d: &Drawing, block: &str, defs: &[&Attrib], rename: Option<(&str, &str)>, cmd: &str) -> Result<()> {
    let invalid_defs = check_unique_tags(block, defs.iter().map(|a| a.tag.as_str())).err();
    protected_field(d, block, |mut link, ins| {
        let indirect = !ins.block.eq_ignore_ascii_case(block);
        if let Some((old, _)) = rename
            && link.field.eq_ignore_ascii_case(old)
            && (indirect || bedit::dynamic_definition(d, &ins.block).is_some())
        {
            // A rename in one definition cannot keep the linked field in both.
            return Some(format!("Cannot rename {} while a dynamic room label uses it for the area.", link.field));
        }
        if indirect {
            let (old, _) = rename?;
            let mut look = Look::of(d, &ins.block);
            let sample = Sample::new(look.default(&link.field)?.1).ok()?;
            // Compare the label's unit hints even when INSUNITS prevents conversion.
            let units = |look: &Look| named_units(&sample, look, ins, &link.field, Some(&link));
            let before = units(&look);
            look.fields = Look::fields(defs);
            return (before != units(&look))
                .then(|| format!("Cannot rename {old} because it changes the hints used to select the area unit on a dynamic room label."));
        }
        if let Some((old, new)) = rename {
            link.rename(ins, old, new);
        }
        invalid_defs.clone().or_else(|| check_reference_tags(ins, &link).err())
    })
    .map_or(Ok(()), |why| Err(bad(cmd, why)))
}

/// Removing an area definition ends its link. Retaining it must preserve the user's values.
pub(crate) fn invalid_redefinition<'a>(d: &Drawing, name: &str, replacement: impl Iterator<Item = &'a Entity>) -> Option<String> {
    let original = d.block(name)?;
    let before: Vec<_> = original.entities.iter().map(AsRef::as_ref).collect();
    let after: Vec<_> = replacement.collect();
    protected_field(d, name, |link, ins| invalid_reference_redefinition(d, ins, &link, name, &before, &after))
}

/// Host labels can resolve to a different table key after an editor rename. BATTMAN can check
/// its proposed replacement before inserting it into the editor's table.
pub(crate) fn invalid_host_redefinition(host: &Drawing, edited: &Drawing, proposed: Option<&Block>) -> Option<String> {
    protected_references(host).find_map(|(link, ins)| {
        let name = &ins.block;
        [(host.block(name), edited.block(name)), (definition(host, name), definition(edited, name))].into_iter().find_map(|(before, after)| {
            let before = before?.as_ref();
            let after = match proposed {
                Some(b) => after.filter(|current| current.name == b.name).map(|_| b)?,
                None => match after {
                    Some(b) => b.as_ref(),
                    None => return Some(format!("room label block \"{name}\" is missing")),
                },
            };
            if std::ptr::eq(before, after) {
                return None;
            }
            let before: Vec<_> = before.entities.iter().map(AsRef::as_ref).collect();
            let defs: Vec<_> = after.entities.iter().map(AsRef::as_ref).collect();
            invalid_reference_redefinition(host, ins, &link, &after.name, &before, &defs)
        })
    })
}

fn invalid_reference_redefinition(d: &Drawing, ins: &Insert, link: &Link, name: &str, before: &[&Entity], after: &[&Entity]) -> Option<String> {
    let defs: Vec<_> = area_definitions(after.iter().copied()).collect();
    let retains_area = defs.iter().any(|(a, _)| a.tag.eq_ignore_ascii_case(&link.field));
    if !retains_area && let Some(why) = pending_removal(link, name) {
        return Some(why);
    }
    check_reference_tags(ins, link)
        .and_then(|()| compatible_field(&defs, name, link, false))
        .err()
        .or_else(|| retains_area.then(|| changed_fields(d, ins, link, Drawn::of(&ins.block, name), before, after, false)).flatten())
}

/// Validate against the block that actually renders the label in the destination drawing.
pub(crate) fn check_transfer<'a>(d: &Drawing, cmd: &str, entities: impl IntoIterator<Item = &'a Entity>) -> Result<()> {
    for e in entities {
        let EntityKind::Insert(ins) = &e.kind else { continue };
        let Some(link) = Link::of(e).filter(|l| l.own != Handle(0)) else { continue };
        check_reference_tags(ins, &link).map_err(|why| bad(cmd, why))?;
        let b = definition(d, &ins.block).ok_or_else(|| bad(cmd, format!("room label block \"{}\" is missing", ins.block)))?;
        let defs: Vec<_> = area_definitions(b.entities.iter().map(AsRef::as_ref)).collect();
        compatible_field(&defs, &b.name, &link, true).map_err(|why| bad(cmd, why))?;
        if let Some(shown) = d.block(&ins.block).filter(|shown| !Arc::ptr_eq(b, shown)) {
            let defs: Vec<_> = area_definitions(shown.entities.iter().map(AsRef::as_ref)).collect();
            compatible_field(&defs, &shown.name, &link, false).map_err(|why| bad(cmd, why))?;
        }
    }
    Ok(())
}

/// A dynamic label reads its defaults from the block it came from, which a copy on the clipboard or
/// in another drawing leaves behind: the copy reads those of its own block. Refuse a copy that would
/// read another sample or unit.
pub(crate) fn check_copy<'a>(d: &Drawing, cmd: &str, entities: impl IntoIterator<Item = &'a Entity>) -> Result<()> {
    for e in entities {
        let (EntityKind::Insert(ins), Some(link)) = (&e.kind, Link::of(e).filter(|l| l.belongs_to(e.handle))) else { continue };
        let (Some(own), Some(parent)) = (d.block(&ins.block), definition(d, &ins.block)) else { continue };
        if Arc::ptr_eq(own, parent) {
            continue;
        }
        let reads = |look: &Look| {
            let (_, sample) = look.default(&link.field)?;
            Some((sample.to_string(), Sample::new(sample).ok().map(|s| named_units(&s, look, ins, link.displayed_field(), Some(&link)))))
        };
        if reads(&Look::of_block(d, own, parent)) != reads(&Look::of_block(d, own, own)) {
            return Err(bad(
                cmd,
                format!(
                    "a copy of the room label drawn with block \"{}\" would read its area with that block's attribute defaults, not those of block \"{}\"; make them match first",
                    ins.block, parent.name
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_transferred_blocks(d: &Drawing, cmd: &str, names: impl IntoIterator<Item = impl AsRef<str>>) -> Result<()> {
    let entities = names.into_iter().filter_map(|name| d.block(name.as_ref())).flat_map(|b| b.entities.iter().map(AsRef::as_ref));
    check_transfer(d, cmd, entities)
}

/// The definition to remember while a label is outside the drawing.
pub(crate) fn saved_definition(d: &Drawing, e: &Entity) -> Option<Arc<Block>> {
    let EntityKind::Insert(ins) = &e.kind else { return None };
    Link::of(e).filter(|l| l.own != Handle(0))?;
    definition(d, &ins.block).cloned()
}

/// A named block collision can reuse a tag for a different field. Across drawings the ATTDEF
/// handles have no shared identity. Check for lost fields as well as exchanged samples.
pub(crate) fn check_reused_definitions<'a>(
    d: &Drawing,
    src: &'a Drawing,
    cmd: &str,
    model: impl Iterator<Item = &'a Entity>,
    copies: &crate::cmd::merge::Renames,
) -> Result<()> {
    let nested = copies.exact.keys().filter_map(|name| src.block(name)).flat_map(|b| b.entities.iter().map(AsRef::as_ref));
    for e in model.chain(nested) {
        let EntityKind::Insert(ins) = &e.kind else { continue };
        if copies.copied_definition(src, &ins.block) {
            continue;
        }
        let (Some(saved), Some(current)) = (definition(src, &ins.block), definition(d, &ins.block)) else { continue };
        check_reused_definition(d, e, saved, current).map_err(|why| bad(cmd, why))?;
    }
    Ok(())
}

pub(crate) fn check_reused_definition(d: &Drawing, e: &Entity, saved: &Block, current: &Block) -> std::result::Result<(), String> {
    let (EntityKind::Insert(ins), Some(link)) = (&e.kind, Link::of(e).filter(|l| l.own != Handle(0))) else { return Ok(()) };
    if std::ptr::eq(saved, current) {
        return Ok(());
    }
    check_reference_tags(ins, &link)?;
    let before: Vec<_> = saved.entities.iter().map(AsRef::as_ref).collect();
    let after: Vec<_> = current.entities.iter().map(AsRef::as_ref).collect();
    // XREF Bind renames the block the reference draws (`plan|TAG`) to the one it is checked against.
    changed_fields(d, ins, &link, Drawn::of(&ins.block, &saved.name), &before, &after, true).map_or(Ok(()), Err)
}

fn changed_fields(
    d: &Drawing,
    ins: &Insert,
    link: &Link,
    drawn: Drawn,
    before: &[&Entity],
    after: &[&Entity],
    keep_defaults: bool,
) -> Option<String> {
    if let Some(why) = lost_unit_on_redefinition(d, ins, link, drawn, before, after) {
        return Some(why);
    }
    let before: Vec<_> = area_definitions(before.iter().copied()).collect();
    let after: Vec<_> = area_definitions(after.iter().copied()).collect();
    for a in &ins.attribs {
        let tag = link.definition_tag(&a.tag);
        let has_destination = after.iter().any(|(dest, _)| !dest.constant && dest.tag.eq_ignore_ascii_case(tag));
        // An explicit redefinition can remove fields still showing their original default.
        let unchanged = || {
            before.iter().find(|(old, _)| !old.constant && old.tag.eq_ignore_ascii_case(tag)).is_some_and(|(old, _)| old.text.value == a.text.value)
        };
        if !has_destination && (keep_defaults || !unchanged()) {
            return Some(format!("room label block \"{}\" cannot keep attribute {tag} when syncing {}", ins.block, link.field));
        }
    }
    let sample = |a: &Attrib| decoded(&a.text.value);
    let old_field = eligible_field(&before, &ins.block, &link.field).ok().flatten()?;
    let new_field = eligible_field(&after, &ins.block, &link.field).ok().flatten()?;
    let (old_sample, new_sample) = (sample(old_field), sample(new_field));
    let other = |a: &Attrib| !a.tag.eq_ignore_ascii_case(&link.field);
    let secondary = |&(a, visible): &(&Attrib, bool)| other(a) && visible && !a.constant && !a.invisible;
    let swapped = old_sample != new_sample
        && after.iter().any(|(a, _)| other(a) && sample(a) == old_sample)
        && before.iter().any(|(a, _)| other(a) && sample(a) == new_sample);
    let reassigned = old_sample != new_sample
        && !new_sample.trim().is_empty()
        && !new_sample.trim().eq_ignore_ascii_case("AREA")
        && whole_unit(&new_sample).is_none()
        && !retains_measurement(&new_field.tag, &new_sample)
        && after.iter().any(|def| {
            if !secondary(def) {
                return false;
            }
            let tag = &def.0.tag;
            let next = sample(def.0);
            (is_area_sample(tag, &next) || measurement_default(tag, &next, true))
                && !before.iter().any(|old| {
                    if !secondary(old) || !old.0.tag.eq_ignore_ascii_case(tag) {
                        return false;
                    }
                    let previous = sample(old.0);
                    previous == next || retains_measurement(tag, &previous)
                })
        });
    (swapped || reassigned).then(|| format!("room label block \"{}\" changed attribute {}; copy or place the label again", ins.block, link.field))
}

/// A retained attribute can print the same short code after its default stops identifying it as a unit.
fn lost_attribute_unit(
    ins: &Insert,
    link: &Link,
    before: &[(&Attrib, bool)],
    after: &[(&Attrib, bool)],
    rename: Option<(&str, &str)>,
    sync: bool,
    reference_defs: Option<&[(&Attrib, bool)]>,
) -> Option<String> {
    eligible_field(before, &ins.block, &link.field).ok().flatten()?;
    let area = rename.filter(|(old, _)| link.field.eq_ignore_ascii_case(old)).map_or(link.field.as_str(), |(_, new)| new);
    let new_area = eligible_field(after, &ins.block, area).ok().flatten()?;
    if Sample::new(&new_area.text.value).is_ok_and(|sample| !sample.units.is_empty()) {
        return None;
    }
    ins.attribs.iter().filter(|a| a.shown() && !a.tag.eq_ignore_ascii_case(link.displayed_field())).find_map(|a| {
        let old = link.definition_tag(&a.tag);
        let renamed = rename.filter(|(from, _)| old.eq_ignore_ascii_case(from));
        let new = renamed.map_or(old, |(_, to)| to);
        let previous = before.iter().find(|(def, _)| !def.constant && def.tag.eq_ignore_ascii_case(old));
        let proposed = after.iter().find(|(def, _)| !def.constant && def.tag.eq_ignore_ascii_case(new));
        let previous = previous.map(|(a, _)| a.text.value.as_str()).unwrap_or_default();
        let proposed = proposed.map(|(a, _)| a.text.value.as_str()).unwrap_or_default();
        if previous == proposed && new.eq_ignore_ascii_case(&a.tag) {
            return None;
        }
        let value = decoded(&a.text.value);
        let old_units = units_beside(&a.tag, &decoded(previous), &value);
        let proposed = decoded(proposed);
        let loses_unit = |tag| !old_units.is_subset(&units_beside(tag, &proposed, &value));
        let loses_now = !sync && loses_unit(&a.tag);
        let loses_on_sync = (sync || renamed.is_some())
            && loses_unit(new)
            && reference_defs.unwrap_or(after).iter().any(|(def, _)| !def.constant && def.tag.eq_ignore_ascii_case(new) && def.shown());
        (loses_now || loses_on_sync)
            .then(|| format!("room label block \"{}\" would change the area unit shown by attribute {}; keep its unit definition", ins.block, a.tag))
    })
}

/// The same drawing can reuse a tag after a rename. Check the original ATTDEF handles as well
/// as eligibility when restoring a label from the clipboard or OOPS.
pub(crate) fn check_restoration(d: &Drawing, cmd: &str, e: &Entity, saved: Option<&Block>) -> Result<()> {
    check_transfer(d, cmd, [e])?;
    let (Some(saved), Some(current), EntityKind::Insert(ins), Some(link)) = (saved, saved_definition(d, e), &e.kind, Link::of(e)) else {
        return Ok(());
    };
    if std::ptr::eq(saved, current.as_ref()) {
        return Ok(());
    }
    let before: Vec<_> = saved.entities.iter().map(AsRef::as_ref).collect();
    let after: Vec<_> = current.entities.iter().map(AsRef::as_ref).collect();
    // A dynamic label draws its own block. It is as it was when the definition it came from still
    // draws the same fixed objects: only attribute definitions changed.
    fn fixed(b: &Block) -> Vec<(&EntityKind, bool)> {
        b.entities.iter().filter(|e| !matches!(&e.kind, EntityKind::AttDef(a) if !a.constant)).map(|e| (&e.kind, e.common.visible)).collect()
    }
    let shown: Option<Vec<&Entity>> =
        d.block(&ins.block).filter(|_| fixed(saved) == fixed(&current)).map(|b| b.entities.iter().map(AsRef::as_ref).collect());
    let drawn = match (Drawn::of(&ins.block, &current.name), &shown) {
        (Drawn::Unknown, Some(shown)) => Drawn::Own(shown.as_slice()),
        (drawn, _) => drawn,
    };
    if let Some(why) = lost_unit_on_redefinition(d, ins, &link, drawn, &before, &after) {
        return Err(bad(cmd, why));
    }
    for tag in std::iter::once(link.field.as_str()).chain(ins.attribs.iter().map(|a| link.definition_tag(&a.tag))) {
        let owns_tag = |e: &Entity| matches!(&e.kind, EntityKind::AttDef(a) if !a.constant && a.tag.eq_ignore_ascii_case(tag));
        let had = saved.entities.iter().find(|e| owns_tag(e));
        if had.is_some_and(|old| !current.entities.get(old.handle).is_some_and(|new| owns_tag(new))) {
            return Err(bad(cmd, format!("room label block \"{}\" changed attribute {tag}; copy or place the label again", ins.block)));
        }
    }
    Ok(())
}

// ---------------- reading a label ----------------

/// The block that defines the attributes of references to `block`: a dynamic reference shows a
/// block of its own, made from the one it came from.
fn definition<'a>(d: &'a Drawing, block: &str) -> Option<&'a Arc<Block>> {
    d.block(bedit::dynamic_definition(d, block).as_deref().unwrap_or(block))
}

fn local_block(b: &Block) -> bool {
    b.xref_path.is_none() && !cadcraft_doc::foreign::xref_dependent(&b.name)
}

/// What a block says about the labels made of it.
struct Look {
    /// The attributes its references carry: tag, and default as drawn and as stored.
    fields: Vec<(String, String, String)>,
    /// The units its fixed text names.
    printed: BTreeSet<UnitHint>,
    /// The units its constant attributes name, by tag: a reference carrying that tag draws its
    /// own attribute instead.
    constants: Vec<(String, BTreeSet<UnitHint>)>,
}

impl Look {
    fn of(d: &Drawing, block: &str) -> Look {
        match d.block(block) {
            Some(b) => Self::of_block(d, b, definition(d, block).map_or(b.as_ref(), Arc::as_ref)),
            None => Look { fields: Vec::new(), printed: BTreeSet::new(), constants: Vec::new() },
        }
    }

    fn of_block(d: &Drawing, block: &Block, definition: &Block) -> Look {
        Self::of_parts(d, block.entities.iter().map(AsRef::as_ref), &attribs::attdefs(definition))
    }

    /// The look of the objects `shown`, with the editable attribute definitions `defs`.
    fn of_parts<'a>(d: &Drawing, shown: impl Iterator<Item = &'a Entity>, defs: &[&Attrib]) -> Look {
        let mut printed = BTreeSet::new();
        let mut constants = Vec::new();
        for e in shown.filter(|e| e.common.visible) {
            match &e.kind {
                EntityKind::Text(_) if is_starter_unit(e) => printed.extend(drawing_units(d).1.map(UnitHint::Supported)),
                EntityKind::Text(t) => printed.extend(printed_units(&decoded(&t.value))),
                EntityKind::MText(t) => printed.extend(printed_units(&decoded(&cadcraft_fonts::plain_mtext(&t.contents)))),
                EntityKind::AttDef(a) if a.constant && !a.invisible => {
                    let value = decoded(&a.text.value);
                    if !is_area_sample(&a.tag, &value) {
                        let hints = printed_units(&value).filter(|hint| {
                            *hint != UnitHint::Unsupported || !unit_code(&value) || units_beside(&a.tag, &value, &value).contains(hint)
                        });
                        constants.push((a.tag.clone(), hints.collect()));
                    }
                }
                _ => {}
            }
        }
        Look { fields: Self::fields(defs), printed, constants }
    }

    /// The units reference `ins` draws from the block's fixed text, as the renderer masks constants.
    fn printed_by(&self, ins: &Insert) -> BTreeSet<UnitHint> {
        // Tags match as attributes match their definitions (`TagKey`): ASCII case aside.
        let constants = self.constants.iter().filter(|(tag, _)| !ins.attribs.iter().any(|a| a.tag.eq_ignore_ascii_case(tag)));
        self.printed.iter().copied().chain(constants.flat_map(|(_, hints)| hints.iter().copied())).collect()
    }

    fn fields(defs: &[&Attrib]) -> Vec<(String, String, String)> {
        defs.iter().map(|a| (a.tag.clone(), decoded(&a.text.value), a.text.value.clone())).collect()
    }

    /// The default of attribute `tag`, as drawn and as stored.
    fn default(&self, tag: &str) -> Option<(&str, &str)> {
        self.fields.iter().find(|(t, ..)| t.eq_ignore_ascii_case(tag)).map(|(_, drawn, stored)| (drawn.as_str(), stored.as_str()))
    }
}

/// An area as a label shows it, in its unit (`None`: square drawing units), and whether the label
/// names both units.
struct Reading {
    text: String,
    unit: Option<Unit>,
    both: bool,
}

impl Reading {
    fn unit_label(&self) -> &'static str {
        self.unit.map_or(DRAWING_UNIT, Unit::label)
    }
}

fn drawing_units(d: &Drawing) -> (Option<i64>, Option<Unit>) {
    let insunits = Some(d.header.i64("INSUNITS", 0)).filter(|u| (1..=24).contains(u));
    let unit = insunits.map(|u| if matches!(u, 1 | 2 | 3 | 8 | 9 | 10 | 21..=24) { Unit::Ft2 } else { Unit::M2 });
    (insunits, unit)
}

fn preview_area(d: &Drawing, b: &Block, look: &Look, field: &str, asked: Option<Unit>, area: f64, ignore: impl Fn(&str) -> bool) -> Found<Reading> {
    let mut ins = new_reference(b, Vec2::ZERO, cadcraft_geom::Vec3::new(1.0, 1.0, 1.0), 0.0, None, &|_, _| None, Grid::ONE);
    // Blank rather than drop them: a carried tag still masks a constant of the same tag.
    ins.attribs.iter_mut().filter(|a| ignore(&a.tag)).for_each(|a| a.text.value.clear());
    reading(d, look, &ins, field, asked, area, None)
}

fn named_units(sample: &Sample, look: &Look, ins: &Insert, field: &str, link: Option<&Link>) -> BTreeSet<UnitHint> {
    let mut named = look.printed_by(ins);
    for a in ins.attribs.iter().filter(|a| a.shown() && !a.tag.eq_ignore_ascii_case(field)) {
        let definition = link.map_or(a.tag.as_str(), |link| link.definition_tag(&a.tag));
        named.extend(units_beside(&a.tag, look.default(definition).unwrap_or_default().0, &decoded(&a.text.value)));
    }
    if !sample.units.is_empty() {
        named.retain(|hint| *hint == UnitHint::Unsupported);
        named.extend(sample.units.iter().copied().map(UnitHint::Supported));
    }
    named
}

/// `area` (in square drawing units) as the label `ins` shows it in its attribute `field`.
fn reading(d: &Drawing, look: &Look, ins: &Insert, field: &str, asked: Option<Unit>, area: f64, link: Option<&Link>) -> Found<Reading> {
    let (_, sample) = look.default(field).ok_or(Trouble::NoField)?;
    let sample = Sample::new(sample)?;
    let named = named_units(&sample, look, ins, field, link);
    if named.contains(&UnitHint::Unsupported) {
        return Err(Trouble::UnsupportedUnit);
    }
    let both = named.len() > 1;
    let (insunits, own) = drawing_units(d);
    let unit = if both { Some(asked.ok_or(Trouble::BothUnits)?) } else { named.first().and_then(|hint| hint.supported()).or(own) };
    let shown = match unit {
        None => area,
        Some(_) if insunits.is_none() => return Err(Trouble::NoUnits),
        Some(unit) => {
            let mm = 1.0 / crate::cmd::exchange::units_per_mm(d);
            area * mm * mm / if unit == Unit::M2 { 1e6 } else { 304.8 * 304.8 }
        }
    };
    if !shown.is_finite() {
        return Err(Trouble::NoArea);
    }
    Ok(Reading { text: sample.written(shown, unit), unit, both })
}

/// Show `text` in attribute `field` of label `e`.
fn show(e: &mut Entity, field: &str, text: &str) {
    if let EntityKind::Insert(ins) = &mut e.kind {
        for a in ins.attribs.iter_mut().filter(|a| a.tag.eq_ignore_ascii_case(field)) {
            attedit::set_value(&mut a.text, text.to_string());
        }
    }
}

// ---------------- keeping the areas current ----------------

/// What [`refresh`] changed.
#[derive(Default)]
pub(crate) struct Refreshed {
    /// Labels that show another area now.
    corrected: usize,
    /// Labels that lost their area or their link, by the reason.
    troubles: BTreeMap<Trouble, usize>,
    /// Labels whose link ended with nothing written to them, by the reason.
    ended: BTreeMap<Trouble, usize>,
}

impl Refreshed {
    /// What to tell the user after a command: the labels that lost their area or their link, and why.
    pub(crate) fn notes(&self) -> Vec<String> {
        let line = |(t, n): (&Trouble, &usize)| {
            let labels = if *n == 1 { "room label shows" } else { "room labels show" };
            format!("{n} {labels} {UNKNOWN}: {}.", t.text())
        };
        let ended = |(t, n): (&Trouble, &usize)| {
            let labels = if *n == 1 {
                "room label no longer follows its outline and keeps what it shows"
            } else {
                "room labels no longer follow their outlines and keep what they show"
            };
            format!("{n} {labels}: {}.", t.text())
        };
        self.troubles.iter().map(line).chain(self.ended.iter().map(ended)).collect()
    }
    /// [`Refreshed::notes`] for a drawing just opened: the areas that were out of date too.
    pub(crate) fn opening_notes(&self) -> Vec<String> {
        let corrected = (self.corrected > 0).then(|| format!("Areas out of date in the file, now corrected: {} room label(s).", self.corrected));
        corrected.into_iter().chain(self.notes()).collect()
    }
}

/// Where labels are.
#[derive(Clone)]
enum Place {
    Space(Space),
    Block(String),
}

struct Edit {
    place: Place,
    label: Handle,
    link: Link,
    /// What to show in the area attribute, if anything.
    text: Option<String>,
    unlink: bool,
    seal: bool,
    /// What it shows now would read as text typed elsewhere ([`repurposed`]).
    misread: bool,
}

/// The labels a pass looks at.
enum Scope {
    All,
    /// Those of model space: the part of an xref source an edit in place of the whole xref replaces.
    Model,
    /// Those a block holds or draws.
    Block(Arc<Block>),
}

impl Scope {
    /// The part of an xref source an edit in place replaced: nested block `block`, else model
    /// space. `None`: that block is gone.
    fn of_source(d: &Drawing, block: Option<&str>) -> Option<Scope> {
        match block {
            None => Some(Scope::Model),
            Some(name) => d.block(name).cloned().map(Scope::Block),
        }
    }
}

/// Bring the area of every room label up to date with its outline. The drawing is copied only when
/// something changes.
pub(crate) fn refresh(doc: &mut Arc<Drawing>) -> Refreshed {
    refresh_since(doc, None, &Scope::All)
}

/// [`refresh`] of a drawing read from a file, which another program may have changed: its labels
/// are [`receive`]d first.
pub(crate) fn refresh_opened(doc: &mut Arc<Drawing>) -> Refreshed {
    let (edits, received) = out_of_date(doc, None, &Scope::All, true);
    if !edits.is_empty() {
        apply(Arc::make_mut(doc), edits);
    }
    let mut done = refresh(doc);
    for (t, n) in received.ended {
        *done.ended.entry(t).or_default() += n;
    }
    done
}

/// For a drawing whose blocks hold changes BSAVE refuses (a recovery copy): the labels [`refresh`]
/// would change keep what they show, which no longer follows from their block, and their links are
/// [`cut`], so they show [`UNKNOWN`] once the copy is recovered. One whose text would then read as
/// typed elsewhere, and be kept (a heading changed with the unit), shows it now.
pub(crate) fn hold(doc: &mut Arc<Drawing>) {
    let (edits, _) = out_of_date(doc, None, &Scope::All, false);
    if edits.is_empty() {
        return;
    }
    let cut = edits.into_iter().map(|mut e| {
        e.link.cuts = (e.link.cuts + 1).min(2);
        Edit { text: e.misread.then(|| UNKNOWN.to_string()), unlink: false, seal: true, ..e }
    });
    apply(Arc::make_mut(doc), cut);
}

/// [`refresh`] of an xref source that took an edit, its labels [`receive_source`]d as read: only
/// those of the part the edit replaced ([`Scope::of_source`]), the rest stays as it was. An error
/// when that would change the unit a Starter block prints beside labels the rest keeps as they are.
pub(crate) fn refresh_source(doc: &mut Arc<Drawing>, block: Option<&str>) -> std::result::Result<(), String> {
    let Some(scope) = Scope::of_source(doc, block) else { return Ok(()) };
    if matches!(scope, Scope::Model) {
        let local = doc.blocks.iter().filter(|(name, b)| !name.contains('|') && b.xref_path.is_none()).map(|(_, b)| &b.entities);
        let elsewhere = drawn(doc, doc.layouts.iter().map(|l| &l.entities).chain(local));
        let unit = drawing_units(doc).1.map_or(DRAWING_UNIT, Unit::label);
        let shared =
            stale_units(doc, &scope, unit).into_iter().find(|(name, _)| doc.blocks.get(name).is_some_and(|b| elsewhere.contains(&Arc::as_ptr(b))));
        if let Some((name, _)) = shared {
            return Err(format!(
                "room label block \"{name}\" prints its unit beside labels outside model space too, which an edit of the whole xref leaves as they are: its unit text would no longer match them (open and save that drawing to bring them all up to date)"
            ));
        }
    }
    refresh_since(doc, None, &scope);
    Ok(())
}

/// The blocks the references in `stores` draw.
fn drawn<'a>(d: &Drawing, stores: impl Iterator<Item = &'a EntityStore>) -> HashSet<*const Block> {
    let inserts = stores.flat_map(|store| store.iter()).filter_map(|e| match &e.kind {
        EntityKind::Insert(i) => d.block(&i.block).map(Arc::as_ptr),
        _ => None,
    });
    inserts.collect()
}

/// The Starter unit texts in the blocks of `scope` that do not say `unit`. They are fixed text for
/// exchange, and follow INSUNITS in this drawing.
fn stale_units(doc: &Drawing, scope: &Scope, unit: &str) -> Vec<(String, Handle)> {
    // Model space: the blocks its labels draw, which can come from another drawing with the edit.
    let model = match scope {
        Scope::Model => drawn(doc, std::iter::once(&doc.model)),
        _ => HashSet::new(),
    };
    let in_scope = |b: &Arc<Block>| match scope {
        Scope::All => true,
        Scope::Model => model.contains(&Arc::as_ptr(b)),
        Scope::Block(s) => Arc::ptr_eq(s, b),
    };
    doc.blocks
        .iter()
        .filter(|(name, b)| !name.contains('|') && b.xref_path.is_none() && in_scope(b))
        .flat_map(|(name, b)| {
            let stale = b.entities.iter().filter(|e| is_starter_unit(e) && matches!(&e.kind, EntityKind::Text(t) if t.value != unit));
            stale.map(|e| (name.clone(), e.handle))
        })
        .collect()
}

/// Labels just read from a file, which another program may have written: one whose area attribute
/// holds what this program cannot have written there keeps what it shows, and its link ends.
pub(crate) fn receive(d: &mut Drawing) -> Refreshed {
    receive_in(d, &Scope::All)
}

/// [`receive`] for an xref source an edit in place writes back: only the labels of the part it
/// replaces ([`Scope::of_source`]).
pub(crate) fn receive_source(d: &mut Drawing, block: Option<&str>) -> Refreshed {
    Scope::of_source(d, block).map(|scope| receive_in(d, &scope)).unwrap_or_default()
}

fn receive_in(d: &mut Drawing, scope: &Scope) -> Refreshed {
    let (edits, done) = out_of_date(d, None, scope, true);
    apply(d, edits);
    done
}

/// [`refresh`] after a command that started from `before`, which was up to date, of the labels in
/// `scope`.
fn refresh_since(doc: &mut Arc<Drawing>, before: Option<&Drawing>, scope: &Scope) -> Refreshed {
    // The working copies of an edit in place were passed over.
    let (edits, done) = out_of_date(doc, before.filter(|b| b.refedit.is_none()), scope, false);
    let unit = drawing_units(doc).1.map_or(DRAWING_UNIT, Unit::label);
    let unit_edits = stale_units(doc, scope, unit);
    if edits.is_empty() && unit_edits.is_empty() {
        return done;
    }
    let d = Arc::make_mut(doc);
    for (name, h) in unit_edits {
        if let Some(b) = d.blocks.get_mut(&name) {
            Arc::make_mut(b).entities.modify(h, |e| {
                if let EntityKind::Text(t) = &mut e.kind {
                    t.value = unit.into();
                }
            });
        }
    }
    apply(d, edits);
    done
}

/// Make the changes [`out_of_date`] found.
fn apply(d: &mut Drawing, edits: impl IntoIterator<Item = Edit>) {
    for edit in edits {
        let store = match &edit.place {
            Place::Space(space) => d.space_mut(space),
            Place::Block(name) => d.blocks.get_mut(name).map(|b| &mut Arc::make_mut(b).entities),
        };
        let Some(store) = store else { continue };
        store.modify(edit.label, |e| {
            if let Some(text) = &edit.text {
                show(e, edit.link.displayed_field(), text);
            }
            if edit.unlink {
                set_xdata_app(&mut e.common.xdata, APP, None);
            } else if edit.seal {
                edit.link.write(e);
            }
        });
    }
}

/// Another program may have reassigned the linked tag to a different field.
fn repurposed(look: &Look, ins: &Insert, link: &Link, field: &Attrib) -> bool {
    let value = decoded(&field.text.value);
    if value.trim() == UNKNOWN || plain_area_sample(&value) {
        return false;
    }
    let default = look.default(&link.field);
    let sample = default.and_then(|(_, stored)| Sample::new(stored).ok());
    if !area_value(&value, sample.as_ref()) {
        return true;
    }
    // A number in a descriptive field can be a zone code when another field holds the area.
    let Some((drawn, stored)) = default else { return false };
    // A heading with a zero (`Zone 0`) is no sample of an area here, unlike `0.00` or `NIA: 0.00 m²`.
    if plain_area_sample(drawn) || written_from(stored, &value) {
        return false;
    }
    ins.attribs.iter().any(|a| {
        let value = decoded(&a.text.value);
        !a.tag.eq_ignore_ascii_case(link.displayed_field())
            && !plain_area_sample(&value)
            && look.default(link.definition_tag(&a.tag)).is_some_and(|(drawn, stored)| {
                (is_area_sample(&a.tag, drawn) || explicit_measurement(&a.tag, drawn)) && area_value(&value, Sample::new(stored).ok().as_ref())
            })
    })
}

/// The labels of `d` to change. With `received`, only those of a file just read that keep what they show.
fn out_of_date(d: &Drawing, before: Option<&Drawing>, scope: &Scope, received: bool) -> (Vec<Edit>, Refreshed) {
    let mut done = Refreshed::default();
    let mut edits = Vec::new();
    let mut looks: HashMap<&str, Look> = HashMap::new();
    let model = std::iter::once((Place::Space(Space::Model), &d.model));
    let layouts = d.layouts.iter().map(|l| (Place::Space(Space::Paper(l.name.clone())), &l.entities));
    // An attached drawing shows what its own file says.
    let blocks = d.blocks.iter().filter(|(name, b)| b.xref_path.is_none() && !name.contains('|'));
    let blocks = blocks.map(|(name, b)| (Place::Block(name.clone()), &b.entities));
    let scoped = |b: Option<&Arc<Block>>| matches!(scope, Scope::Block(s) if b.is_some_and(|b| Arc::ptr_eq(s, b)));
    for (place, store) in model.chain(layouts).chain(blocks) {
        let was = if let Place::Space(space) = &place { before.and_then(|b| b.space(space)) } else { None };
        let whole_store = match scope {
            Scope::All => true,
            Scope::Model => matches!(place, Place::Space(Space::Model)),
            Scope::Block(_) => matches!(&place, Place::Block(name) if scoped(d.blocks.get(name))),
        };
        if matches!(scope, Scope::Model) && !whole_store {
            continue;
        }
        for e in store.iter() {
            let EntityKind::Insert(ins) = &e.kind else { continue };
            let Some(mut link) = Link::of(e) else { continue };
            if !whole_store && !scoped(d.block(&ins.block)) && !scoped(definition(d, &ins.block)) {
                continue;
            }
            // The working copies of an edit in place are sorted out when it ends.
            if d.refedit.as_ref().is_some_and(|r| r.owns(e.handle)) {
                continue;
            }
            let fields: Vec<&Attrib> = ins.attribs.iter().filter(|a| a.tag.eq_ignore_ascii_case(link.displayed_field())).collect();
            let look = looks.entry(&ins.block).or_insert_with(|| Look::of(d, &ins.block));
            // Another program can add a second attribute with the tag, or give the tag to another field.
            // Which one holds the area is not known then, so what they show stays as it is.
            let ambiguous = fields.len() > 1 || look.fields.iter().filter(|(tag, ..)| tag.eq_ignore_ascii_case(&link.field)).count() > 1;
            // A local edit can change the sample while the reference still shows the old format.
            // Only labels read from a file can carry text entered elsewhere under a reused tag.
            let protect = if ambiguous {
                Some(Trouble::Ambiguous)
            } else if received && fields.iter().any(|a| repurposed(look, ins, &link, a)) {
                Some(Trouble::Repurposed)
            } else {
                None
            };
            // What the others show is for the drawing the file goes to.
            if received && protect.is_none() {
                continue;
            }
            let shown = if let Some(t) = protect {
                Err(t)
            } else if matches!(place, Place::Block(_)) {
                Err(Trouble::InBlock)
            } else if !link.belongs_to(e.handle) {
                Err(Trouble::Copied)
            } else if cadcraft_doc::foreign::xref_dependent(&ins.block) || d.block(&ins.block).is_some_and(|b| !local_block(b)) {
                Err(Trouble::ExternalBlock)
            } else {
                // An attribute that is gone ends the link, whatever the outline is like.
                let area = if look.default(&link.field).is_none() {
                    Err(Trouble::NoField)
                } else if link.pending.is_some() {
                    Err(Trouble::PendingSync)
                } else {
                    area_of(store, was, e, &link)
                };
                area.and_then(|a| reading(d, look, ins, &link.field, link.unit, a, Some(&link))).map(|r| r.text)
            };
            let trouble = shown.as_ref().err().copied();
            let text = shown.unwrap_or_else(|_| UNKNOWN.to_string());
            // A disconnected room label still has a field to protect through edits and ATTSYNC.
            // Seal its marker so a later copy cannot restore the outline association.
            let keep = link.own != Handle(0) && matches!(trouble, Some(Trouble::InBlock | Trouble::Copied));
            let seal = keep && link.cuts < 2;
            if seal {
                link.cuts = 2;
            }
            let unlink = !keep && trouble.is_some_and(Trouble::ends_link);
            let stale = protect.is_none() && fields.iter().any(|a| a.text.value != text);
            if !stale && !unlink && !seal {
                continue;
            }
            match trouble {
                // Nothing shows ####: no attribute takes it, or it keeps what it shows.
                Some(t) if protect.is_some() || fields.is_empty() => *done.ended.entry(t).or_default() += 1,
                Some(t) => *done.troubles.entry(t).or_default() += 1,
                None => done.corrected += 1,
            }
            let text = protect.is_none().then_some(text);
            let misread = protect.is_none() && fields.iter().any(|a| repurposed(look, ins, &link, a));
            edits.push(Edit { place: place.clone(), label: e.handle, link, text, unlink, seal, misread });
        }
    }
    (edits, done)
}

/// The area of the outline of `label`, in square drawing units. `was` is the store before the
/// command: an outline whose area the same label showed there, and that is the same still, was
/// checked then.
fn area_of(store: &EntityStore, was: Option<&EntityStore>, label: &Arc<Entity>, link: &Link) -> Found<f64> {
    let e = store.get(link.outline).ok_or(Trouble::Gone)?;
    let same = |now: &Arc<Entity>| was.and_then(|w| w.get(now.handle)).is_some_and(|then| Arc::ptr_eq(then, now));
    let measured = |a: &Attrib| a.tag.eq_ignore_ascii_case(&link.field) && a.text.value != UNKNOWN;
    let shown = matches!(&label.kind, EntityKind::Insert(ins) if ins.attribs.iter().any(measured));
    outline(e, shown && same(e) && same(label)).map(|g| g.area().abs())
}

/// The post-command pass ([`Session::after_command`]).
pub(crate) fn after_command(s: &mut Session, before: Option<&Arc<Drawing>>, uid: Option<u64>) {
    let Some(before) = before else { return };
    // A nested command can start after entmod changed the outline, before it was validated.
    let validated = (!s.lisp_groups_undo()).then_some(before.as_ref());
    let mut notes = Vec::new();
    if let Ok(st) = s.state_mut()
        && uid.is_none_or(|u| u == st.uid)
        && (validated.is_none() || !Arc::ptr_eq(before, &st.doc))
    {
        notes = refresh_since(&mut st.doc, validated, &Scope::All).notes();
    }
    notes.into_iter().for_each(|n| s.echo(n));
}

// ---------------- the command ----------------

/// The attribute of `block` that takes the area: `asked`, or AREA when nothing speaks against it.
fn area_definitions<'a>(entities: impl Iterator<Item = &'a Entity>) -> impl Iterator<Item = (&'a Attrib, bool)> {
    entities.filter_map(|e| match &e.kind {
        EntityKind::AttDef(a) => Some((a, e.common.visible)),
        _ => None,
    })
}

fn check_placement_tags(block: &Block, definition: &Block) -> std::result::Result<(), String> {
    for b in std::iter::once(block).chain((!std::ptr::eq(block, definition)).then_some(definition)) {
        check_unique_tags(&b.name, attribs::attdefs(b).into_iter().map(|a| a.tag.as_str()))?;
    }
    Ok(())
}

fn eligible_field<'a>(defs: &[(&'a Attrib, bool)], block: &str, tag: &str) -> std::result::Result<Option<&'a Attrib>, String> {
    let mut matches = defs.iter().filter(|(a, _)| a.tag.eq_ignore_ascii_case(tag));
    let Some(&(a, visible)) = matches.next() else { return Ok(None) };
    if matches.next().is_some() {
        return Err(format!("{tag} must be the only attribute of block \"{block}\" with that tag"));
    }
    if a.constant || a.invisible || !visible {
        return Err(format!("attribute {tag} must be visible and not constant to show the area"));
    }
    Ok(Some(a))
}

fn area_field(look: &Look, block: &Block, definition: &Block, asked: Option<&str>) -> std::result::Result<String, String> {
    let defs: Vec<_> = area_definitions(definition.entities.iter().map(AsRef::as_ref)).collect();
    let name = &definition.name;
    if defs.is_empty() {
        return Err(format!("block \"{name}\" has no attribute to show the area in"));
    }
    let tag = asked.unwrap_or("AREA").trim();
    if asked.is_none() {
        let found = defs.iter().find(|(a, _)| a.tag.eq_ignore_ascii_case(tag));
        let blank = found.is_some_and(|(a, _)| decoded(&a.text.value).trim().is_empty());
        let another =
            look.fields.iter().any(|(t, v, _)| !t.eq_ignore_ascii_case(tag) && (is_area_sample(t, v) || (blank && explicit_measurement(t, v))));
        if another || !found.is_some_and(|(a, _)| plain_area_sample(&decoded(&a.text.value))) {
            let tags: Vec<&str> = defs.iter().filter(|(a, visible)| *visible && !a.constant && !a.invisible).map(|(a, _)| a.tag.as_str()).collect();
            return Err(format!(
                "name the attribute that takes the area with `areaTag` ({}); AREA takes it unasked only when its default is a sample like 0.00 and no other attribute has one",
                tags.join(", ")
            ));
        }
    }
    let missing = |b: &Block| format!("block \"{}\" has no attribute {tag}", b.name);
    let found = eligible_field(&defs, name, tag)?.ok_or_else(|| missing(definition))?;
    let actual = if std::ptr::eq(block, definition) {
        found
    } else {
        let actual: Vec<_> = area_definitions(block.entities.iter().map(AsRef::as_ref)).collect();
        eligible_field(&actual, &block.name, tag)?.ok_or_else(|| missing(block))?
    };
    if !actual.shown() {
        return Err(format!("attribute {tag} must be visible to show the area"));
    }
    Sample::new(&found.text.value).map_err(|t| t.text().to_string())?;
    Ok(found.tag.clone())
}

fn is_starter_unit(e: &Entity) -> bool {
    xdata_of(&e.common.xdata, STARTER_UNIT).is_some()
        && matches!(&e.kind, EntityKind::Text(t) if matches!(t.value.as_str(), DRAWING_UNIT | "m²" | "ft²"))
}

fn starter(s: &Session, h: f64) -> Block {
    let mut block = Block::new(STARTER);
    let justify = (cadcraft_doc::HAlign::Left, cadcraft_doc::VAlign::Baseline);
    let style = super::current_style_values(s);
    for (i, (tag, prompt, sample)) in
        [("NAME", "Room name", ""), ("NUMBER", "Room number", ""), ("AREA", "Room area", "0.00")].into_iter().enumerate()
    {
        let kind = super::attdef_kind(tag, prompt, sample, Vec2::new(0.0, -(i as f64) * 1.5 * h), h, false, justify, style.clone());
        block.entities.push(Entity::new(Handle(i as u64 + 1), kind));
    }
    let unit = s.try_doc().and_then(|d| drawing_units(d).1).map_or(DRAWING_UNIT, Unit::label);
    if let EntityKind::AttDef(a) = super::attdef_kind("UNIT", "", unit, Vec2::new(7.0 * h, -3.0 * h), h, false, justify, style) {
        let mut e = Entity::new(Handle(4), EntityKind::Text(a.text));
        set_xdata_app(&mut e.common.xdata, STARTER_UNIT, Some(&[RawTag { code: 1000, value: "UNIT".into() }]));
        block.entities.push(e);
    }
    block
}

fn outline_in(s: &Session, h: Handle) -> Result<Polyline> {
    let d = s.doc()?;
    match d.space(&s.space()).and_then(|st| st.get(h)) {
        Some(e) => outline(e, false).map_err(|t| bad("roomtag", t.text())),
        None if d.entity(h).is_some() => Err(bad("roomtag", "the outline must be in the current space")),
        None => Err(bad("roomtag", format!("there is no outline {}", h.hex()))),
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    match place(s, p, None, false)? {
        Placement::Placed(value) => Ok(value),
        Placement::ChooseUnit => Err(bad("roomtag", format!("{}; say which with `unit`", Trouble::BothUnits.text()))),
    }
}

enum Placement {
    Placed(Value),
    ChooseUnit,
}

fn place(s: &mut Session, p: &Value, draft: Option<&Block>, interactive: bool) -> Result<Placement> {
    let refuse = |why: &str| bad("roomtag", why);
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let block = str_param(p, "block").ok_or_else(|| refuse("`block` is required"))?;
    let h = handle_param(p, "outline").ok_or_else(|| refuse("`outline` (the handle of a closed polyline) is required"))?;
    let scale = scale_param("roomtag", p)?;
    let at = given("at").map(|v| point_value(v).ok_or_else(|| refuse("`at` must be [x, y]"))).transpose()?;
    let asked = given("unit").map(|v| v.as_str().and_then(whole_unit).ok_or_else(|| refuse("`unit` must be \"m2\" or \"ft2\""))).transpose()?;
    let values = p.get("attribs").and_then(Value::as_object).cloned().unwrap_or_default();

    let room = outline_in(s, h)?;
    let d = s.doc()?;
    let starter_block = if draft.is_none() && block.eq_ignore_ascii_case(STARTER) && d.block(block).is_none() {
        let height = given("height")
            .map_or(Some(d.header.f64("TEXTSIZE", 0.2)), Value::as_f64)
            .filter(|h| h.is_finite() && *h > 0.0)
            .ok_or_else(|| refuse("Specify a positive text height."))?;
        Some(starter(s, height))
    } else {
        None
    };
    let draft = draft.or(starter_block.as_ref());
    let block = draft.or_else(|| d.block(block).map(Arc::as_ref)).ok_or_else(|| refuse(&format!(r#"block "{block}" not found"#)))?;
    let defs = if draft.is_some() { block } else { definition(d, &block.name).map_or(block, Arc::as_ref) };
    if !local_block(block) || !local_block(defs) {
        return Err(refuse(Trouble::ExternalBlock.text()));
    }
    check_placement_tags(block, defs).map_err(|why| refuse(&why))?;
    let look = Look::of_block(d, block, defs);
    let field = area_field(&look, block, defs, str_param(p, "areaTag")).map_err(|e| refuse(&e))?;
    let at = at.or_else(|| room.centroid()).unwrap_or(Vec2::ZERO);
    let ins =
        new_reference(block, at, scale, f64_or(p, "rotation", 0.0).to_radians(), None, &|_, ad| attedit::value_for(&values, &ad.tag), Grid::ONE);
    // The values of its other attributes can name the unit.
    let read = match reading(d, &look, &ins, &field, asked, room.area().abs(), None) {
        Ok(read) => read,
        Err(Trouble::BothUnits) => return Ok(Placement::ChooseUnit),
        Err(t) => return Err(refuse(t.text())),
    };
    let in_unit = read.unit_label();
    if let Some(u) = asked.filter(|u| Some(*u) != read.unit && !interactive) {
        return Err(refuse(&format!("the area of this label is in {in_unit}, not {}", u.label())));
    }

    let name = block.name.clone();
    if let Some(b) = draft {
        let d = s.doc_mut()?;
        let mut created = Block::new(&name);
        for e in b.entities.iter() {
            let mut e = (**e).clone();
            e.handle = d.new_handle();
            created.entities.push(e);
        }
        d.blocks.insert(name.clone(), Arc::new(created));
    }
    let label = s.add_entity(EntityKind::Insert(ins))?;
    s.doc_mut()?.modify_entity(label, |e| {
        show(e, &field, &read.text);
        Link { outline: h, own: label, cuts: 0, field: field.clone(), unit: asked.filter(|_| read.both), pending: None, renamed: Vec::new() }
            .write(e);
    })?;
    s.room_label_defaults.scale = Some(scale.xy());
    s.room_label_defaults.block.clone_from(&name);
    s.room_label_defaults.by_block.insert(name, BlockDefaults { field: field.clone(), unit: asked });
    s.echo(format!("{field} reads {}, in {in_unit}.", decoded(&read.text)));
    let others =
        look.fields.iter().filter(|(t, v, _)| !t.eq_ignore_ascii_case(&field) && (t.to_ascii_uppercase().contains("AREA") || is_area_sample(t, v)));
    let others: Vec<&str> = others.map(|(t, ..)| t.as_str()).collect();
    if !others.is_empty() {
        s.echo(format!("Not following the outline: {}.", others.join(", ")));
    }
    Ok(Placement::Placed(attedit::with_unknown_tags(s, label, &values, json!({ "handle": label.hex(), "area": read.text }))))
}
