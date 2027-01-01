//! Settings read from a text file when the app starts (`cadcraft --defaults FILE`), so a shared
//! shortcut can give every user the same start without each of them setting it by hand.
//!
//! The file holds one `NAME=value` per line. Blank lines and lines that start with `#` or `;` are
//! skipped; a value may be wrapped in double quotes. Any profile variable can be named (the ones
//! OPTIONS lists), except the ones the drawing keeps in its own header: [`accepts`]. An `LWDISPLAY`
//! line, which older templates wrote, is skipped with a warning; the others are refused. A name in the
//! file is set on every start from that shortcut, over what the profile holds, so changing the
//! file changes every user's start; a name left out of the file is not touched. The file is
//! checked whole before anything is set: one bad line sets nothing and says which line. Only
//! whole-line comments exist: a ` #` or ` ;` inside an unquoted value is refused, so a trailing note
//! is never taken for part of the value (quote the value to keep one). The option is desktop only;
//! the web build has no command line, though OPTIONS still returns the template there.
//! [`template`] writes a file that holds every name with its current value, to start from.

use crate::Session;
use crate::cmd::options::{DRAWING_VARS, PROFILE_VARS};
use serde_json::{Value, json};

/// The largest defaults file read; it is a few short lines.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: usize = 64 * 1024;

/// A name or value as an error shows it: a garbage file cannot fill the status line.
fn shown(text: &str) -> String {
    const LIMIT: usize = 64;
    match text.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// Whether an unquoted value holds what looks like a trailing comment.
fn has_comment_mark(value: &str) -> bool {
    [" #", " ;", "\t#", "\t;"].iter().any(|m| value.contains(m))
}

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
    read(text).map(|(entries, _)| entries)
}

/// [`parse`], with the numbers of the `LWDISPLAY` lines it skipped.
fn read(text: &str) -> Result<(Vec<Entry>, Vec<usize>), String> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut skipped = Vec::new();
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
            return Err(format!("line {line}: {} is not a profile setting (OPTIONS lists them)", shown(key)));
        };
        // Older templates wrote LWDISPLAY, which is now the drawing's own.
        if name == "LWDISPLAY" {
            skipped.push(line);
            continue;
        }
        if DRAWING_VARS.contains(&name) {
            return Err(format!("line {line}: {name} belongs to the drawing, so a defaults file cannot set it"));
        }
        if entries.iter().any(|e| e.name == name) {
            return Err(format!("line {line}: {name} is set twice"));
        }
        let value = value.trim();
        // Quotes are delimiters: both or none, a lone one is a mistake worth naming.
        let quoted = value.starts_with('"');
        let value = match (value.strip_prefix('"'), value.ends_with('"')) {
            (Some(rest), true) if !rest.is_empty() => &rest[..rest.len() - 1],
            (None, false) => value,
            _ => return Err(format!("line {line}: {name} has an unmatched quote")),
        };
        if !quoted && has_comment_mark(value) {
            return Err(format!(
                "line {line}: {name} has a comment after the value: put the value in quotes to keep it, or move the comment to its own line"
            ));
        }
        if name == "DIMLAYER" && crate::sysvars::dim_layer_name(value).is_none() {
            return Err(format!("line {line}: {:?} is not a valid layer name", shown(value)));
        }
        entries.push(Entry { name, value: value.to_string(), line });
    }
    Ok((entries, skipped))
}

/// A file's value as the variable takes it: text for a variable that holds text (a template named
/// `2024` is not the number 2024), a number when it reads as one, text otherwise (SETVAR accepts
/// both for the rest, and says what it refuses).
fn json_value(session: &Session, name: &str, text: &str) -> Value {
    if matches!(crate::sysvars::get(session, name), Some(Value::String(_))) {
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
/// wrong: not a name, not a value the variable takes. Returns the names set. A skipped line is
/// reported in the command history.
pub fn apply(session: &mut Session, text: &str) -> Result<Vec<&'static str>, String> {
    let (entries, skipped) = read(text)?;
    let before = session.settings.clone();
    for entry in &entries {
        let value = json_value(session, entry.name, &entry.value);
        if let Err(e) = crate::sysvars::set(session, entry.name, &value) {
            session.settings = before;
            return Err(format!("line {}: {}: {e}", entry.line, entry.name));
        }
    }
    for line in skipped {
        session.echo(format!("Defaults file line {line}: LWDISPLAY is saved in each drawing, so it was skipped"));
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
        // A line break would split the value over two lines, and the second would not read back.
        if text.chars().any(char::is_control) {
            out.push_str(&format!("# {name} is not written: its value holds a control character\n"));
            continue;
        }
        // The reader trims an unquoted value, takes a quote at either end as a delimiter and refuses
        // a comment mark in it, so a value that has any of those is quoted.
        let plain = text == text.trim() && !text.starts_with('"') && !text.ends_with('"') && !has_comment_mark(&text);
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
