//! Use the normal dimension renderer to measure, with only the text override
//! removed. Compare one complete primary value, never a number taken from a note.
use cadcraft_doc::{DimKind, DimStyle, Dimension, Drawing, Entity};
use cadcraft_render::units::{NumFormat, format_angle, format_linear};
use serde_json::{Value, json};

use super::{EXCERPT, excerpt};
use crate::units::{AngleSettings, parse_distance};

pub(super) struct Reading {
    measured: f64,
    measured_text: String,
    shown: String,
    pub angular: bool,
    pub expected: f64,
    pub rounded: f64,
    pub factor: f64,
    pub number: Option<f64>,
    pub review: Option<&'static str>,
}

impl Reading {
    pub fn row(&self, e: &Entity, layout: &str, associative: bool) -> Value {
        json!({
            "handle": e.handle.hex(), "layout": layout, "layer": e.common.layer, "associative": associative,
            "measured": self.measured, "measuredText": excerpt(&self.measured_text),
            "expected": self.expected, "shown": excerpt(&self.shown), "shownValue": self.number,
            "unit": if self.angular { "degrees" } else { "linear" },
            "textTruncated": self.measured_text.len() > EXCERPT || self.shown.len() > EXCERPT
        })
    }
}

pub(super) fn read(d: &Drawing, dm: &Dimension, paper: bool) -> Reading {
    let mut style = d.dim_style(&dm.style).cloned().unwrap_or_default();
    if !dm.overrides.is_empty() {
        style.apply_fields(&dm.overrides);
    }
    style.linear_factor = style.linear_factor_in(paper);
    let angular = matches!(dm.kind, DimKind::Angular | DimKind::Angular3P);
    let label = |dim: &Dimension| {
        cadcraft_render::linear_dimension_label(dim, &style).unwrap_or_else(|| {
            let mut g = cadcraft_render::dimension_in_space(d, dim, paper);
            if let Some((below, _)) = g.below {
                g.value.push('\n');
                g.value.push_str(&below);
            }
            (g.measurement, g.value)
        })
    };
    let plain = Dimension { text: String::new(), block: None, ..dm.clone() };
    let (raw, measured_text) = label(&plain);
    let measured = if angular { raw.to_degrees() } else { raw };
    let factor = if angular { 1. } else { style.linear_factor };
    let expected = measured * factor;
    // A label equal to what the user would see without the override is not
    // stale, even with zero tolerance (DIMRND, DIMDEC, fractional precision).
    let rounded = if angular {
        angle(&format_angle(raw, style.angular_unit, style.angular_decimals, 0), style.angular_unit)
    } else {
        distance(&format_linear(expected, &NumFormat::from_style(&style)).0, &style)
    }
    .unwrap_or(expected);

    let normal = dm.text.is_empty() || dm.text == "<>";
    let long = dm.text.len() > 4096;
    let shown = if normal {
        measured_text.clone()
    } else if long {
        excerpt(&dm.text)
    } else if dm.text.contains("<>") || dm.marks.inspect.is_some() {
        label(dm).1
    } else {
        plain_text(&dm.text.replace("\\X", "\n"))
    };
    let (number, review) = if !expected.is_finite() || factor <= 0. {
        (None, Some("measurement"))
    } else if normal {
        (Some(rounded), None)
    } else if long {
        (None, Some("longText"))
    } else if dm.text.contains("<>") {
        (None, Some("placeholder"))
    } else if dm.text.trim().is_empty() {
        (None, Some("suppressed"))
    } else if dm.text.contains('^') || dm.text.contains("\\X") {
        // MTEXT turns stacked tolerances into a slash in plain text. They
        // are two values, not a fraction.
        (None, Some("text"))
    } else {
        let value =
            if dm.marks.inspect.is_some() { override_value(&plain_text(&dm.text), &style, dm.kind) } else { override_value(&shown, &style, dm.kind) };
        (value, value.is_none().then_some("text"))
    };
    Reading { measured, measured_text, shown, angular, expected, rounded, factor, number, review }
}

fn plain_text(text: &str) -> String {
    cadcraft_fonts::decode_controls(&cadcraft_fonts::plain_mtext(text)).into_iter().map(|(c, _, _)| c).collect()
}

/// Only strip decorations belonging to the dimension's own style and kind.
fn override_value(text: &str, st: &DimStyle, kind: DimKind) -> Option<f64> {
    if text.contains(['\n', '\r']) {
        return None;
    }
    let parse = |s: &str| parse_number(s.trim(), st, kind);
    let text = text.trim();
    // A numeric DIMPOST suffix like "0" must not turn the override 100 into 10.
    let bare = parse(text);
    if st.post.is_empty() {
        return bare;
    }
    let post = plain_text(&st.post);
    let (prefix, suffix) = post.split_once("<>").unwrap_or(("", &post));
    let wrapped = text.strip_prefix(prefix.trim_start()).and_then(|s| s.strip_suffix(suffix.trim_end())).and_then(parse);
    match (bare, wrapped) {
        (Some(a), Some(b)) if a != b => None,
        _ => bare.or(wrapped),
    }
}

fn parse_number(number: &str, st: &DimStyle, kind: DimKind) -> Option<f64> {
    let number = match kind {
        DimKind::Radius => number.strip_prefix(['R', 'r']),
        DimKind::Diameter => number.strip_prefix(['⌀', 'Ø', 'ø', '∅']),
        DimKind::ArcLength => number.strip_prefix('⌒'),
        _ => None,
    }
    .unwrap_or(number)
    .trim();
    if matches!(kind, DimKind::Angular | DimKind::Angular3P) { angle(&decimal(number, st), st.angular_unit) } else { distance(number, st) }
}

fn decimal(s: &str, st: &DimStyle) -> String {
    let s = s.replace(['′', '’'], "'").replace(['″', '”'], "\"").replace('−', "-");
    match st.decimal_separator.as_str() {
        "" | "." => s,
        sep => s.replace(sep, "."),
    }
}

fn distance(s: &str, st: &DimStyle) -> Option<f64> {
    let mut number = decimal(s, st);
    // The command-line parser tolerates repeated separators. In a drawing
    // those can stand for a range or a second value.
    if number.contains("--") || number.matches('"').count() > 1 || number.contains("/-") || number.contains("/+") {
        return None;
    }
    // In architectural text there may be spaces either side of the feet /
    // inches separator. The dash is a separator, never subtraction.
    if let Some((feet, inches)) = number.split_once('\'') {
        let inches = inches.trim();
        if let Some(rest) = inches.strip_prefix('-') {
            let rest = rest.trim();
            if rest.is_empty() || rest.starts_with(['-', '+', '"']) {
                return None;
            }
            number = format!("{feet}'{rest}");
        } else if inches.starts_with(['+', '"']) {
            return None;
        }
    }
    // With an explicit inch mark, 6-1/2" is a mixed number. Don't
    // reinterpret a bare range or subtraction such as 6-2.
    if let Some((whole, fraction)) = number.strip_suffix('"').and_then(|s| s.rsplit_once('-'))
        && whole.ends_with(|c: char| c.is_ascii_digit())
        && let Some((n, d)) = fraction.split_once('/')
        && n.parse::<u64>().ok()? < d.parse::<u64>().ok()?
    {
        return parse_distance(&format!("{whole} {fraction}"));
    }
    parse_distance(&number)
}

fn angle(s: &str, unit: u8) -> Option<f64> {
    // The command line also accepts bearings, repeated signs and incomplete
    // DMS input. A printed angle must be one number with explicit subdivisions.
    let s = s.trim().replace('°', "d");
    if let Some((degrees, rest)) = s.split_once(['d', 'D']) {
        degrees.trim().parse::<f64>().ok()?;
        if !rest.trim().is_empty() {
            let (minutes, seconds) = rest.split_once('\'')?;
            if minutes.trim().is_empty() || rest.contains(['+', '-']) {
                return None;
            }
            if !seconds.trim().is_empty() {
                seconds.trim().strip_suffix('"')?.trim().parse::<f64>().ok()?;
            }
        }
    } else {
        s.strip_suffix(['g', 'G', 'r', 'R']).unwrap_or(&s).trim().parse::<f64>().ok()?;
    }
    AngleSettings { aunits: i64::from(unit), ..Default::default() }.amount(&s).map(f64::to_degrees).filter(|v| v.is_finite())
}
