//! Settings read from a text file when the app starts (`cadcraft --defaults FILE`), so a shared
//! shortcut can give every user the same start without each of them setting it by hand.
//!
//! The file holds one `NAME=value` per line. Blank lines and lines that start with `#` or `;` are
//! skipped; a value may be wrapped in double quotes. Any profile variable can be named (the ones
//! OPTIONS lists), except the two the drawing keeps in its own header: [`accepts`]. A name in the
//! file is set on every start from that shortcut, over what the profile holds, so changing the
//! file changes every user's start; a name left out of the file is not touched. The file is
//! checked whole before anything is set: one bad line sets nothing and says which line.
//! [`template`] writes a file that holds every name with its current value, to start from.

use crate::Session;
use crate::cmd::options::{DRAWING_VARS, PROFILE_VARS};
use serde_json::{Value, json};

/// The largest defaults file read; it is a few short lines.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: usize = 64 * 1024;

/// The variables whose value is text, kept as text however it looks: a template named `2024` is not
/// the number 2024.
const TEXT_VARS: &[&str] = &["QNEWTEMPLATE", "DIMLAYER", "POLARADDANG"];

/// One setting from a defaults file.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// The setting, one of [`PROFILE_VARS`].
    pub name: &'static str,
    /// Its value as the file gives it, without the quotes; empty clears the setting.
    pub value: String,
    /// The line of the file it came from, counted from 1.
    pub line: usize,
}

/// The variables a defaults file can hold: the profile variables, less those that belong to a
/// drawing (the start has none yet, and the next one would keep its own).
pub fn accepts() -> impl Iterator<Item = &'static str> {
    PROFILE_VARS.iter().copied().filter(|n| !DRAWING_VARS.contains(n))
}

/// The settings in `text`, in file order, or the first problem with its line number.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries: Vec<Entry> = Vec::new();
    // Notepad saves UTF-8 with a byte order mark unless told otherwise.
    for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return Err(format!("line {line}: expected NAME=value"));
        };
        let key = key.trim();
        let Some(name) = PROFILE_VARS.iter().copied().find(|n| n.eq_ignore_ascii_case(key)) else {
            return Err(format!("line {line}: {key} is not a profile setting (OPTIONS lists them)"));
        };
        if DRAWING_VARS.contains(&name) {
            return Err(format!("line {line}: {name} belongs to the drawing, so a defaults file cannot set it"));
        }
        if entries.iter().any(|e| e.name == name) {
            return Err(format!("line {line}: {name} is set twice"));
        }
        let value = value.trim();
        // Quotes are delimiters: both or none, a lone one is a mistake worth naming.
        let value = match (value.strip_prefix('"'), value.ends_with('"')) {
            (Some(rest), true) if !rest.is_empty() => &rest[..rest.len() - 1],
            (None, false) => value,
            _ => return Err(format!("line {line}: {key} has an unmatched quote")),
        };
        if name == "DIMLAYER" && crate::sysvars::dim_layer_name(value).is_none() {
            return Err(format!("line {line}: {value:?} is not a valid layer name"));
        }
        entries.push(Entry { name, value: value.to_string(), line });
    }
    Ok(entries)
}

/// A file's value as the variable takes it: text for the text variables, a number when it reads as
/// one, text otherwise (SETVAR accepts both for the rest, and says what it refuses).
fn json_value(name: &str, text: &str) -> Value {
    if TEXT_VARS.contains(&name) {
        return json!(text);
    }
    if let Ok(i) = text.parse::<i64>() {
        return json!(i);
    }
    match text.parse::<f64>() {
        Ok(f) if f.is_finite() => json!(f),
        _ => json!(text),
    }
}

/// Sets what `text` holds in `session`, over the profile's values. Nothing is set when any line is
/// wrong: not a name, not a value the variable takes. Returns the names set.
pub fn apply(session: &mut Session, text: &str) -> Result<Vec<&'static str>, String> {
    let entries = parse(text)?;
    let before = session.settings.clone();
    for entry in &entries {
        if let Err(e) = crate::sysvars::set(session, entry.name, &json_value(entry.name, &entry.value)) {
            session.settings = before;
            return Err(format!("line {}: {}: {e}", entry.line, entry.name));
        }
    }
    Ok(entries.iter().map(|e| e.name).collect())
}

/// A defaults file that holds every name [`accepts`] with its value in `session`: the starting
/// point to edit, deleting the lines a shortcut should leave to each user.
pub fn template(session: &Session) -> String {
    let mut out = String::from("# CADCraft defaults: NAME=value, one per line. Delete a line to leave it to each user.\n");
    for name in accepts() {
        let Some(value) = crate::sysvars::get(session, name) else { continue };
        let text = match value {
            Value::String(s) => s,
            Value::Bool(b) => i32::from(b).to_string(),
            other => other.to_string(),
        };
        // The reader trims an unquoted value and takes a quote at either end as a delimiter, so those are quoted.
        let plain = text == text.trim() && !text.starts_with('"') && !text.ends_with('"');
        if plain {
            out.push_str(&format!("{name}={text}\n"));
        } else {
            out.push_str(&format!("{name}=\"{text}\"\n"));
        }
    }
    out
}

/// Reads the defaults file at `path` and applies it (see [`apply`]). The error names the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(session: &mut Session, path: &std::path::Path) -> Result<Vec<&'static str>, String> {
    let bytes = crate::capped_read::read_capped(path, MAX_BYTES).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
    apply(session, &text).map_err(|e| format!("{}: {e}", path.display()))
}
