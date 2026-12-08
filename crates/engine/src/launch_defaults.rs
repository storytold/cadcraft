//! Settings read from a text file when the app starts (`cadcraft --defaults FILE`), so a shared
//! shortcut can give every user the same default template and dimension layer without each of them
//! setting them by hand.
//!
//! The file holds one `NAME=value` per line. Blank lines and lines that start with `#` or `;` are
//! skipped; a value may be wrapped in double quotes. Only the names in [`NAMES`] are accepted.
//! A name in the file is set on every start from that shortcut, over what the profile holds, so
//! changing the file changes every user's start; a name left out of the file is not touched. The
//! file is checked whole before anything is set: one bad line sets nothing and says which line.

use crate::Session;
use serde_json::json;

/// The settings a defaults file can hold: the ones that set up a drawing office's standard start.
pub const NAMES: [&str; 2] = ["QNEWTEMPLATE", "DIMLAYER"];

/// The largest defaults file read; it is a few short lines.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: usize = 64 * 1024;

/// One setting from a defaults file.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// The setting, one of [`NAMES`].
    pub name: &'static str,
    /// Its value as the file gives it, without the quotes; empty clears the setting.
    pub value: String,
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
        let Some(name) = NAMES.iter().copied().find(|n| n.eq_ignore_ascii_case(key)) else {
            return Err(format!("line {line}: {key} is not a setting this file can hold ({})", NAMES.join(", ")));
        };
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
        entries.push(Entry { name, value: value.to_string() });
    }
    Ok(entries)
}

/// Sets what `text` holds in `session`, over the profile's values. Nothing is set when any line is
/// wrong. Returns the names set.
pub fn apply(session: &mut Session, text: &str) -> Result<Vec<&'static str>, String> {
    let entries = parse(text)?;
    for entry in &entries {
        crate::sysvars::set(session, entry.name, &json!(entry.value)).map_err(|e| format!("{}: {e}", entry.name))?;
    }
    Ok(entries.iter().map(|e| e.name).collect())
}

/// Reads the defaults file at `path` and applies it (see [`apply`]). The error names the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(session: &mut Session, path: &std::path::Path) -> Result<Vec<&'static str>, String> {
    let bytes = crate::capped_read::read_capped(path, MAX_BYTES).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
    apply(session, &text).map_err(|e| format!("{}: {e}", path.display()))
}
