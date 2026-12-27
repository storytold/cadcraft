//! The units, numbers and samples that the text of a room label names.

use std::collections::BTreeSet;
use std::ops::Range;

use super::{Found, Trouble};

// ---------------- units ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Unit {
    M2,
    Ft2,
}

impl Unit {
    pub(super) fn label(self) -> &'static str {
        match self {
            Unit::M2 => "m²",
            Unit::Ft2 => "ft²",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum UnitHint {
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

    pub(super) fn supported(self) -> Option<Unit> {
        match self {
            Self::Supported(unit) => Some(unit),
            Self::Unsupported => None,
        }
    }
}

/// Text as it is drawn: control codes decoded.
pub(super) fn decoded(text: &str) -> String {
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
pub(super) fn units_in(text: &str) -> BTreeSet<Unit> {
    unit_mentions(text).filter_map(|(unit, _)| unit.supported()).collect()
}

/// A sample that can settle the AREA field without asking. A heading like ZONE 0 does not.
pub(super) fn plain_area_sample(text: &str) -> bool {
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
pub(super) fn area_value(value: &str, sample: Option<&Sample>) -> bool {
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
pub(super) fn written_from(sample: &str, value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let Ok([number]) = <[_; 1]>::try_from(numbers(&chars)) else { return false };
    let Ok(n) = chars[number].iter().map(|c| if *c == ',' { '.' } else { *c }).collect::<String>().parse::<f64>() else { return false };
    [None, Some(Unit::M2), Some(Unit::Ft2)]
        .into_iter()
        .any(|unit| Sample::new(sample).is_ok_and(|s| decoded(&s.written(n, unit)).trim() == value.trim()))
}

/// The unit that is all `text` says.
pub(super) fn whole_unit(text: &str) -> Option<Unit> {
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
pub(super) fn printed_units(text: &str) -> impl Iterator<Item = UnitHint> + '_ {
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
pub(super) fn unit_code(text: &str) -> bool {
    readings(text).iter().any(|w| matches!(w.as_slice(), [w] if matches!(w.as_str(), "m2" | "sf" | "ft2" | "mm2" | "cm2" | "in2" | "yd2" | "ha")))
}

/// The unit another visible attribute of the label prints for the area.
pub(super) fn units_beside(tag: &str, default: &str, value: &str) -> BTreeSet<UnitHint> {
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
pub(super) fn is_area_sample(tag: &str, text: &str) -> bool {
    let text = text.trim();
    has_placeholder(text) || (has_zeros(text) && (!tag.eq_ignore_ascii_case("NUMBER") || has_decimal(text) || !units_in(text).is_empty()))
}

/// An integer after ':' or '=' is a possible secondary measurement. In the retained field,
/// require a zero placeholder or other measurement evidence when the integer has a heading.
pub(super) fn measurement_default(tag: &str, text: &str, allow_labeled_integer: bool) -> bool {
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
pub(super) fn explicit_measurement(tag: &str, text: &str) -> bool {
    unit_mentions(text).any(|(_, span)| measurement_beside(text, span)) && measurement_default(tag, text, true)
}

/// When another measurement appears, a zero or decimal pattern alone cannot tell
/// an area heading from a descriptive code. Leave ambiguous replacements untouched.
pub(super) fn retains_measurement(tag: &str, text: &str) -> bool {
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

pub(super) struct Sample {
    controls: Vec<(char, bool, bool)>,
    pub(super) text: Vec<char>,
    pub(super) number: Option<Range<usize>>,
    pub(super) units: BTreeSet<Unit>,
}

impl Sample {
    /// Normalize one placeholder and check the pattern before resolving units or choosing an outline.
    pub(super) fn new(raw: &str) -> Found<Self> {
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
    pub(super) fn written(self, area: f64, unit: Option<Unit>) -> String {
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
