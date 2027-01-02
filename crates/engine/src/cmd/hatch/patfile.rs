//! Hatch patterns from the user's own `.pat` files.
//!
//! Loaded patterns join the pattern list for the rest of the session, for every drawing (as a
//! pattern file on the support path is available to all of them). A hatch made with one keeps
//! the pattern's line families (`Hatch::pattern_lines`), so the drawing shows and saves it
//! without the file: DXF writes the definition with the hatch, and reading it back restores it.
//! A file can't replace a built-in pattern (its name keeps meaning the library's definition).

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use cadcraft_doc::library::files::{UserPattern, parse_pat};
use cadcraft_doc::library::{PatternLine, is_reserved_pattern_name, standard_patterns};
use cadcraft_doc::{Drawing, Entity, EntityKind, Hatch, RawTag, check_xdata_groups, set_xdata_app, xdata_of};
use serde_json::{Value, json};

use super::super::helpers::support_text;
use super::{Result, Session, bad, bool_or};

/// Most user patterns held at once.
pub const MAX_USER_PATTERNS: usize = 4096;

fn store() -> MutexGuard<'static, Vec<UserPattern>> {
    static USER: OnceLock<Mutex<Vec<UserPattern>>> = OnceLock::new();
    USER.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The user pattern called `name` (case-insensitive), if a file loaded one.
pub(crate) fn user_pattern(name: &str) -> Option<UserPattern> {
    store().iter().find(|p| p.name.eq_ignore_ascii_case(name)).cloned()
}

/// The name of the user pattern that is the Greek word `name` in another case or accent
/// ([`user_pattern`] folds ASCII only).
pub(crate) fn user_pattern_name(name: &str) -> Option<String> {
    let same = crate::keyboard::same_greek_word_as(name)?;
    store().iter().find(|p| same(&p.name)).map(|p| p.name.clone())
}

/// The line families a new hatch of pattern `name` carries: a user pattern's, else none (the
/// library's patterns are drawn and saved from the library).
pub(crate) fn lines_for(name: &str) -> Vec<PatternLine> {
    if is_reserved_pattern_name(name) {
        return Vec::new();
    }
    user_pattern(name).map(|p| p.lines).unwrap_or_default()
}

/// Every pattern name offered: the library's, then the loaded user patterns.
pub(crate) fn names() -> Vec<String> {
    let mut v: Vec<String> = standard_patterns().iter().map(|p| p.name.to_string()).collect();
    v.extend(store().iter().map(|p| p.name.clone()));
    v
}

/// A pattern offered for new hatches: a library pattern or one a `.pat` file loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternChoice {
    pub name: String,
    pub description: String,
    /// The line families at unit scale (none for SOLID).
    pub lines: Vec<PatternLine>,
}

/// Every pattern offered for new hatches, in the order of [`names`], for a pattern picker.
pub fn pattern_choices() -> Vec<PatternChoice> {
    let mut v: Vec<PatternChoice> = standard_patterns()
        .into_iter()
        .map(|p| PatternChoice { name: p.name.to_string(), description: p.description.to_string(), lines: p.lines })
        .collect();
    v.extend(store().iter().map(|p| PatternChoice { name: p.name.clone(), description: p.description.clone(), lines: p.lines.clone() }));
    v
}

/// The xdata application that marks a hatch whose line families a mirrored or stretched block, or
/// grip MIRROR, changed: they are no longer those of its pattern. Its group 1000 is the pattern's name; a group
/// 1070 of 1 says that they are only mirrored, so another mirror gives the pattern's lines back.
const CHANGED_APP: &str = "CADCRAFT_HATCH_CHANGED";

/// Mark `e`, just moved by `m`, when that changed the lines of a pattern the drawing defines, or
/// end its mark when `m` mirrored them back.
pub(crate) fn mark_changed_lines(e: &mut Entity, m: &cadcraft_geom::Mat3) {
    let EntityKind::Hatch(h) = &e.kind else { return };
    if Hatch::angle_and_scale_hold(m) || h.pattern_lines.is_empty() || is_reserved_pattern_name(&h.pattern) {
        return;
    }
    let mut mark = vec![RawTag { code: 1000, value: h.pattern.clone() }];
    if m.similarity_scale().is_some() {
        if has_changed_lines(e, h) {
            let mirrored = |g: &[RawTag]| g.iter().any(|t| t.code == 1070 && t.value.trim() == "1");
            if xdata_of(&e.common.xdata, CHANGED_APP).is_some_and(mirrored) {
                set_xdata_app(&mut e.common.xdata, CHANGED_APP, None);
            }
            return;
        }
        mark.push(RawTag { code: 1070, value: "1".into() });
    }
    if check_xdata_groups(&mark).is_ok() {
        set_xdata_app(&mut e.common.xdata, CHANGED_APP, Some(&mark));
    }
}

/// End the mark of `e` once it has another pattern: if it takes the first one again, it takes that
/// pattern's own lines.
pub(crate) fn end_left_mark(e: &mut Entity) {
    if !matches!(&e.kind, EntityKind::Hatch(h) if has_changed_lines(e, h)) {
        set_xdata_app(&mut e.common.xdata, CHANGED_APP, None);
    }
}

/// Give `e` the lines and the mark of the hatch among `source` whose lines it has again but for
/// rounding, after it was shown stretched and moved back.
pub(crate) fn take_back_lines<'a>(e: &mut Entity, source: impl Iterator<Item = &'a Entity>) {
    let EntityKind::Hatch(h) = &mut e.kind else { return };
    if h.pattern_lines.is_empty() {
        return;
    }
    let original = source.filter_map(|o| if let EntityKind::Hatch(was) = &o.kind { Some((o, was)) } else { None });
    for (o, was) in original {
        if was.pattern.eq_ignore_ascii_case(&h.pattern) && near_lines(&h.pattern_lines, &was.pattern_lines) {
            h.pattern_lines.clone_from(&was.pattern_lines);
            copy_changed_mark(&o.common.xdata, &mut e.common.xdata);
            return;
        }
    }
}

/// Whether two patterns have the same line families but for the rounding of a transform and back.
fn near_lines(a: &[PatternLine], b: &[PatternLine]) -> bool {
    const T: f64 = 1e-9;
    let near = |a: &PatternLine, b: &PatternLine| {
        let lengths = |l: &PatternLine| [&[l.origin.0, l.origin.1, l.delta.0, l.delta.1], l.dashes.as_slice()].concat();
        let (x, y) = (lengths(a), lengths(b));
        let size = x.iter().chain(&y).fold(0.0, |m: f64, v| m.max(v.abs()));
        let turn = (a.angle - b.angle).rem_euclid(360.0);
        turn.min(360.0 - turn) <= T * 360.0 && x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| (p - q).abs() <= T * size)
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(a, b))
}

/// Give `to` the mark of `from`, whose pattern and lines it takes.
pub(crate) fn copy_changed_mark(from: &[RawTag], to: &mut Vec<RawTag>) {
    set_xdata_app(to, CHANGED_APP, xdata_of(from, CHANGED_APP));
}

fn has_changed_lines(e: &Entity, h: &Hatch) -> bool {
    xdata_of(&e.common.xdata, CHANGED_APP).is_some_and(|g| g.iter().any(|t| t.code == 1000 && t.value.eq_ignore_ascii_case(&h.pattern)))
}

/// The hatches that define their pattern in `d`: those with lines of their own that are still the
/// pattern's.
fn embedded(d: &Drawing) -> impl Iterator<Item = &Hatch> {
    let stores = std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| &b.entities));
    stores.flat_map(|s| s.iter()).filter_map(|e| match &e.kind {
        EntityKind::Hatch(h) if !h.pattern_lines.is_empty() && !has_changed_lines(e, h) => Some(h),
        _ => None,
    })
}

pub(crate) fn drawing_lines(d: &cadcraft_doc::Drawing, name: &str) -> Option<Vec<PatternLine>> {
    if is_reserved_pattern_name(name) {
        return None;
    }
    embedded(d).find(|h| h.pattern.eq_ignore_ascii_case(name)).map(|h| h.pattern_lines.clone())
}

/// An embedded definition takes precedence over the session library in its own drawing.
pub fn pattern_choices_in(d: &cadcraft_doc::Drawing) -> Vec<PatternChoice> {
    let mut choices = pattern_choices();
    let mut seen = std::collections::HashSet::new();
    for h in embedded(d) {
        if !seen.insert(h.pattern.to_ascii_uppercase()) || is_reserved_pattern_name(&h.pattern) {
            continue;
        }
        if let Some(c) = choices.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&h.pattern)) {
            c.lines.clone_from(&h.pattern_lines);
        } else {
            choices.push(PatternChoice { name: h.pattern.clone(), description: String::new(), lines: h.pattern_lines.clone() });
        }
    }
    choices
}

/// Make embedded custom definitions available when opening the hatch manager in an older drawing.
pub fn register_drawing_patterns(d: &cadcraft_doc::Drawing) {
    let mut user = store();
    let mut known: std::collections::HashSet<_> = user.iter().map(|p| p.name.to_ascii_uppercase()).collect();
    for h in embedded(d) {
        if user.len() >= MAX_USER_PATTERNS {
            break;
        }
        if !h.pattern_lines.is_empty() && known.insert(h.pattern.to_ascii_uppercase()) && !is_reserved_pattern_name(&h.pattern) {
            user.push(UserPattern { name: h.pattern.clone(), description: String::new(), lines: h.pattern_lines.clone() });
        }
    }
}

/// Add the patterns of a `.pat` file's text (a pattern loaded before under the same name is
/// replaced). Returns the names added and the file's problems.
pub(crate) fn load(text: &str) -> (Vec<String>, Vec<String>) {
    let parsed = parse_pat(text);
    let mut warnings = parsed.warnings;
    let mut added = Vec::new();
    let mut user = store();
    for p in parsed.items {
        if is_reserved_pattern_name(&p.name) {
            warnings.push(format!("{} is a built-in pattern; the built-in definition is kept", p.name));
            continue;
        }
        let full = user.len() >= MAX_USER_PATTERNS;
        match user.iter_mut().find(|q| q.name.eq_ignore_ascii_case(&p.name)) {
            Some(q) => *q = p.clone(),
            None if full => {
                warnings.push(format!("more than {MAX_USER_PATTERNS} user patterns; {} not loaded", p.name));
                continue;
            }
            None => user.push(p.clone()),
        }
        added.push(p.name);
    }
    (added, warnings)
}

/// Load the pattern file a HATCH call names (`patternFile` path or `patternText` contents).
pub(super) fn load_param(p: &Value) -> Result<Vec<String>> {
    if let Some((text, source)) = support_text("hatch", p, "patternFile", "patternText")? {
        let (added, warnings) = load(&text);
        if added.is_empty() {
            return Err(bad("hatch", format!("no hatch pattern could be read from {source}: {}", warnings.join("; "))));
        }
        return Ok(added);
    }
    Ok(Vec::new())
}

/// A `.pat` file typed at HATCH's pattern prompt: load it and return the pattern to use (the
/// one named like the file, else its first). `None` when `t` isn't a `.pat` file name.
pub(super) fn typed_file(s: &mut Session, t: &str) -> Option<String> {
    if !t.to_ascii_lowercase().ends_with(".pat") {
        return None;
    }
    let text = match support_text("hatch", &json!({ "file": t }), "file", "text") {
        Ok(Some((text, _))) => text,
        Ok(None) => return None,
        Err(e) => {
            s.echo(e.to_string());
            return Some(String::new());
        }
    };
    let (added, warnings) = load(&text);
    for w in warnings {
        s.echo(w);
    }
    s.echo(format!("{} pattern(s) loaded from {t}: {}", added.len(), added.join(", ")));
    let file = t.rsplit(['/', '\\']).next().unwrap_or(t);
    let stem = file.get(..file.len().saturating_sub(4)).unwrap_or("");
    Some(added.iter().find(|n| n.eq_ignore_ascii_case(stem)).or(added.first()).cloned().unwrap_or_default())
}

/// HATCH.PATTERNS `{file?: path, text?: contents, clear?: bool}`: load a `.pat` file into the
/// pattern list, or forget the loaded ones; returns the list.
pub(crate) fn run_patterns(_s: &mut Session, p: &Value) -> Result<Value> {
    if bool_or(p, "clear", false) {
        store().clear();
    }
    let (added, warnings) = match support_text("hatch.patterns", p, "file", "text")? {
        Some((text, _)) => load(&text),
        None => (Vec::new(), Vec::new()),
    };
    let user: Vec<Value> = store().iter().map(|p| json!({ "name": p.name, "description": p.description, "families": p.lines.len() })).collect();
    Ok(json!({
        "standard": standard_patterns().iter().map(|p| p.name).collect::<Vec<_>>(),
        "user": user,
        "added": added,
        "warnings": warnings,
    }))
}
