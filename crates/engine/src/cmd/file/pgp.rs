//! The user's command alias file (the publicly documented `.pgp` format: `ALIAS, *COMMAND` lines,
//! `;` comments): ALIASEDIT and REINIT.
//!
//! A loaded file replaces the user aliases, which add to or override the built-in ones for every
//! drawing; command names themselves always win. Lines that define external commands
//! (programs the file would have the application start) are never run: they are skipped with a
//! note. CADCraft ships no alias file; the aliases built into the command catalog stay the
//! defaults. The user can turn a built-in alias off: its name then starts nothing until it is
//! turned on again or becomes a user alias. No alias file says so, so loading one changes only the
//! user aliases.
//!
//! The aliases are user settings, never part of a drawing: [`alias_profile`] gives them (with the
//! built-in ones turned off and the file REINIT reads) to the host's user profile, and [`restore_aliases`] brings them back on the
//! next start. The desktop and web hosts keep that profile; the headless CLI has no profile, so
//! aliases set in a script last for that session only.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::{Value, json};

use super::super::always;
use super::super::helpers::support_text;
use super::{CommandSpec, Result, Session, bad, bool_or, find_command};
use crate::cmd::built_in_alias;

/// Most user aliases held.
pub const MAX_ALIASES: usize = 10_000;
/// Longest alias name.
const MAX_ALIAS_CHARS: usize = 64;
/// Longest command id (the catalog's longest is `texttofront.dimensions`; a test keeps it true).
const MAX_COMMAND_ID_CHARS: usize = 32;
/// Longest line read.
const MAX_LINE_CHARS: usize = 4096;
/// Most warnings reported.
const MAX_WARNINGS: usize = 100;
/// Longest alias file path kept in the user profile.
const MAX_ALIAS_FILE_CHARS: usize = 1024;
/// Room in the user profile for every built-in alias turned off (a test keeps it enough).
const MAX_OFF_BYTES: usize = 32 * 1024;

/// The largest alias section [`alias_profile`] can produce: [`MAX_ALIASES`] entries, each a
/// [`MAX_ALIAS_CHARS`]-character name (up to four UTF-8 bytes per character, and JSON adds its
/// quotes) mapped to a command id, plus the built-in aliases turned off, the alias file path and the
/// section's keys. A host that
/// keeps the section in its user profile allows at least this much, so a full set always comes
/// back after a restart.
pub const MAX_ALIAS_PROFILE_BYTES: usize =
    MAX_ALIASES * (MAX_ALIAS_CHARS * 4 + MAX_COMMAND_ID_CHARS + 6) + MAX_OFF_BYTES + MAX_ALIAS_FILE_CHARS * 4 + 64;

#[derive(Default)]
struct Aliases {
    /// Lower-case alias → command id.
    map: BTreeMap<String, String>,
    /// The built-in aliases the user turned off, in lower case.
    off: BTreeSet<String>,
    /// The file last loaded (REINIT reads it again).
    file: Option<String>,
}

fn store() -> MutexGuard<'static, Aliases> {
    static USER: OnceLock<Mutex<Aliases>> = OnceLock::new();
    USER.get_or_init(|| Mutex::new(Aliases::default())).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The command a user alias stands for, `name` typed in any case; `None` when it is no user alias.
/// The interface resolves a lone typed alias with this before its own command routes, so a user
/// alias of HATCH opens the Hatch dialog as HATCH does.
pub fn user_alias_command(name: &str) -> Option<String> {
    // Keys are stored with their ASCII letters in lower case. Past ASCII, the key and the name
    // are compared in lower case, so `ΚΡ` finds `κρ` and `éx` finds a key stored as `Éx`.
    let name = name.trim();
    if let Some(command) = user_alias(&name.to_ascii_lowercase()) {
        return Some(command);
    }
    let lower = name.to_lowercase();
    let aliases = store();
    aliases.map.iter().find(|(key, _)| key.to_lowercase() == lower).map(|(_, command)| command.clone())
}

/// The command a user alias stands for (`name` in lower case).
pub(crate) fn user_alias(name: &str) -> Option<String> {
    store().map.get(name).cloned()
}

/// Whether the user turned the built-in alias `name` off; a typed `_` or `.` before it is skipped.
pub fn built_in_alias_off(name: &str) -> bool {
    store().off.contains(&name.trim_start_matches(['_', '.']).to_ascii_lowercase())
}

/// The built-in alias `name` as [`Aliases::off`] keeps it; `None` when it is not one, or is a
/// command's own name, which always starts that command.
fn built_in_name(name: &str) -> Option<String> {
    let l = name.trim().to_ascii_lowercase();
    (find_command(&l).is_none() && built_in_alias(&l).is_some()).then_some(l)
}

/// The user aliases that start with `prefix` (ASCII in lower case), with the command each stands
/// for. AutoComplete offers them while a name is typed; there are at most [`MAX_ALIASES`]. Past
/// ASCII, `prefix` matches in any case, so `lä` offers an alias stored as `lÄnge`, the way
/// [`user_alias_command`] finds the whole name. A Greek `prefix` also matches a Greek alias with
/// another accent or final sigma, the way [`greek_alias`] resolves the whole name when Enter runs it.
pub fn user_aliases_starting_with(prefix: &str) -> Vec<(String, String)> {
    let st = store();
    let mut out: Vec<(String, String)> = st
        .map
        .range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
        .take_while(|(alias, _)| alias.starts_with(prefix))
        .map(|(alias, id)| (alias.clone(), id.clone()))
        .collect();
    // Keys have only their ASCII lower-cased, so an ASCII prefix is matched in full above.
    let lower = (!prefix.is_ascii()).then(|| prefix.to_lowercase());
    let fold = crate::keyboard::greek_fold(prefix);
    if lower.is_some() || fold.is_some() {
        for (alias, id) in &st.map {
            if alias.starts_with(prefix) {
                continue;
            }
            let other_case = lower.as_ref().is_some_and(|l| alias.to_lowercase().starts_with(l.as_str()));
            let greek = fold.as_ref().is_some_and(|f| crate::keyboard::greek_fold(alias).is_some_and(|a| a.starts_with(f.as_str())));
            if other_case || greek {
                out.push((alias.clone(), id.clone()));
            }
        }
    }
    out
}

/// The user alias that is the Greek word `word` in another case or accent.
pub(crate) fn greek_alias(word: &str) -> Option<String> {
    let same = crate::keyboard::same_greek_word_as(word)?;
    store().map.keys().find(|alias| same(alias)).cloned()
}

/// The user aliases, the built-in aliases turned off and the file REINIT reads, as the host's user
/// profile keeps them: `{"aliases": {alias: command}, "off": [alias], "file": path or null}`. Not
/// drawing data.
pub fn alias_profile() -> Value {
    let st = store();
    // A path [`restore_aliases`] would refuse is left out, so it can't grow the profile either.
    json!({ "aliases": st.map, "off": st.off, "file": st.file.as_deref().filter(|f| keepable_path(f)) })
}

/// Whether the profile keeps an alias file path: short enough, and no control characters.
fn keepable_path(f: &str) -> bool {
    f.chars().count() <= MAX_ALIAS_FILE_CHARS && !f.chars().any(char::is_control)
}

/// Restore aliases saved by [`alias_profile`], replacing the user aliases, the built-in ones turned
/// off and the file.
///
/// The saved set is untrusted (a hand-edited or older profile): entries that are not aliases of
/// real commands are skipped, command names are never aliased or turned off, at most
/// [`MAX_ALIASES`] are kept, and a malformed section changes nothing.
pub fn restore_aliases(saved: &Value) {
    let Some(obj) = saved.as_object() else { return };
    let file = match obj.get("file") {
        None | Some(Value::Null) => None,
        Some(Value::String(f)) if keepable_path(f) => Some(f.clone()),
        Some(Value::String(_)) => None,
        // A file entry that is not a path makes the section malformed: keep the aliases as they are.
        Some(_) => return,
    };
    let off = match obj.get("off") {
        None | Some(Value::Null) => BTreeSet::new(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).filter_map(built_in_name).collect(),
        Some(_) => return,
    };
    let Some(map) = obj.get("aliases").and_then(Value::as_object) else { return };
    let mut aliases = BTreeMap::new();
    // Entries that are skipped don't use up the cap.
    for (alias, target) in map {
        if aliases.len() >= MAX_ALIASES {
            break;
        }
        let Ok(name) = alias_name(alias) else { continue };
        let Some(id) = target.as_str().and_then(command_id) else { continue };
        aliases.insert(name, id);
    }
    let mut st = store();
    st.map = aliases;
    st.off = off;
    st.file = file;
}

/// The command id `target` names (`*LINE`, `_.line`, `-LAYER`…), if there is such a command.
pub fn command_id(target: &str) -> Option<String> {
    let t = target.trim().trim_start_matches('*').trim().trim_start_matches(['_', '.']).to_ascii_lowercase();
    find_command(&t).map(|c| c.id.to_string())
}

/// Whether `a` can be typed as an alias: one word of printable characters, not a command name.
pub fn alias_name(a: &str) -> std::result::Result<String, String> {
    let a = a.trim();
    if a.is_empty() || a.chars().count() > MAX_ALIAS_CHARS || a.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\'' || c == '{') {
        return Err(format!("`{a}` can't be an alias"));
    }
    let l = a.to_ascii_lowercase();
    if find_command(&l).is_some() {
        return Err(format!("{a} is a command name; it stays the command"));
    }
    Ok(l)
}

/// The aliases of a `.pgp` file's text, and its problems.
fn parse(text: &str) -> (BTreeMap<String, String>, Vec<String>) {
    let mut out = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut warn = |no: usize, msg: String| {
        if warnings.len() < MAX_WARNINGS {
            warnings.push(format!("line {no}: {msg}"));
        }
    };
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let no = i.saturating_add(1);
        let line = line.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.chars().count() > MAX_LINE_CHARS {
            warn(no, "line too long; skipped".into());
            continue;
        }
        let Some((alias, target)) = line.split_once(',') else {
            warn(no, format!("`{line}` is not ALIAS, *COMMAND; skipped"));
            continue;
        };
        if !target.trim_start().starts_with('*') {
            warn(no, format!("{} is an external command; CADCraft doesn't run programs from alias files", alias.trim()));
            continue;
        }
        let name = match alias_name(alias) {
            Ok(n) => n,
            Err(e) => {
                warn(no, format!("{e}; skipped"));
                continue;
            }
        };
        let Some(id) = command_id(target) else {
            warn(no, format!("{}: unknown command {}; skipped", alias.trim(), target.trim()));
            continue;
        };
        // Once full, stop at the next valid definition, even if it repeats an alias.
        if out.len() >= MAX_ALIASES {
            warn(no, format!("more than {MAX_ALIASES} aliases; the rest are skipped"));
            break;
        }
        // A later definition wins without scanning all the aliases accumulated so far.
        out.insert(name, id);
    }
    (out, warnings)
}

fn listing(warnings: &[String], added: usize) -> Value {
    let st = store();
    json!({ "aliases": st.map, "off": st.off, "file": st.file, "loaded": added, "warnings": warnings })
}

/// Replace the user aliases with a file's (`path` is remembered for REINIT).
fn load(text: &str, path: Option<String>) -> (usize, Vec<String>) {
    let (aliases, warnings) = parse(text);
    let mut st = store();
    st.map = aliases;
    if path.is_some() {
        st.file = path;
    }
    (st.map.len(), warnings)
}

/// ALIASEDIT `{file? | text?, set?: {alias: command}, remove?: [alias], builtin?: {alias: bool},
/// clear?: bool}`: load an alias file (replacing the user aliases), clear them, add and remove single
/// aliases, or turn built-in ones off (`false`) and on. Clearing turns them all on. The whole request
/// is checked first: a refused one changes nothing.
fn run_aliasedit(_s: &mut Session, p: &Value) -> Result<Value> {
    let clear = bool_or(p, "clear", false);
    let loaded = support_text("aliasedit", p, "file", "text")?.map(|(text, source)| {
        let path = p.get("file").and_then(Value::as_str).map(|_| source);
        (parse(&text), path)
    });
    let mut set = Vec::new();
    match p.get("set") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (alias, target) in m {
                let name = alias_name(alias).map_err(|e| bad("aliasedit", e))?;
                let target = target.as_str().ok_or_else(|| bad("aliasedit", format!("{alias}: the command must be a name")))?;
                let id = command_id(target).ok_or_else(|| bad("aliasedit", format!("{alias}: unknown command {target}")))?;
                set.push((name, id));
            }
        }
        Some(_) => return Err(bad("aliasedit", "`set` is an object {alias: command}")),
    }
    let remove: Vec<String> = match p.get("remove") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|n| n.trim().to_ascii_lowercase()).collect(),
        Some(_) => return Err(bad("aliasedit", "`remove` is a list of aliases")),
    };
    let mut built_in = Vec::new();
    match p.get("builtin") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (alias, on) in m {
                let name = built_in_name(alias).ok_or_else(|| bad("aliasedit", format!("{alias} is not a built-in alias")))?;
                let on = on.as_bool().ok_or_else(|| bad("aliasedit", format!("{alias}: true turns it on, false off")))?;
                built_in.push((name, on));
            }
        }
        Some(_) => return Err(bad("aliasedit", "`builtin` is an object {alias: true or false}")),
    }

    let mut st = store();
    let mut map = if clear || loaded.is_some() { BTreeMap::new() } else { st.map.clone() };
    let (mut file, mut warnings, mut added) = (None, Vec::new(), 0);
    if let Some(((aliases, notes), path)) = loaded {
        (map, warnings, file) = (aliases, notes, path);
        added = map.len();
    }
    for (name, id) in set {
        if !map.contains_key(&name) && map.len() >= MAX_ALIASES {
            return Err(bad("aliasedit", format!("more than {MAX_ALIASES} aliases")));
        }
        map.insert(name, id);
        added += 1;
    }
    for name in &remove {
        map.remove(name);
    }
    // Nothing can be refused from here on.
    st.map = map;
    if clear {
        st.off.clear();
        st.file = None;
    }
    if file.is_some() {
        st.file = file;
    }
    for (name, on) in built_in {
        if on {
            st.off.remove(&name);
        } else {
            st.off.insert(name);
        }
    }
    drop(st);
    Ok(listing(&warnings, added))
}

/// REINIT `{file? | text?}`: read the alias file again (the one last loaded, or the given one).
fn run_reinit(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some((text, source)) = support_text("reinit", p, "file", "text")? {
        let path = p.get("file").and_then(Value::as_str).map(|_| source);
        let (n, warnings) = load(&text, path);
        s.echo(format!("{n} command alias(es) loaded."));
        return Ok(listing(&warnings, n));
    }
    let Some(path) = store().file.clone() else {
        s.echo("No command alias file is loaded; ALIASEDIT {file} loads one.");
        return Ok(listing(&[], 0));
    };
    let (text, _) = support_text("reinit", &json!({ "file": path }), "file", "text")?.ok_or_else(|| bad("reinit", "no alias file"))?;
    let (n, warnings) = load(&text, Some(path.clone()));
    s.echo(format!("{n} command alias(es) loaded from {path}."));
    Ok(listing(&warnings, n))
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("aliasedit", "Command Aliases", run_aliasedit)
            .menu(&["Tools", "Customize", "Edit Command Aliases (PGP)..."])
            .params("{file?: path to a .pgp alias file | text?: its contents, set?: {alias: command}, remove?: [alias], builtin?: {alias: bool} (false turns a built-in alias off), clear?: bool} → {aliases, off, file, loaded, warnings}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("reinit", "Reinitialize", run_reinit).params("{file? | text?} (default: the alias file loaded last)").enabled(always).noundo(),
    ]
}

#[cfg(test)]
mod tests {
    use super::{MAX_COMMAND_ID_CHARS, MAX_OFF_BYTES};

    /// [`super::MAX_ALIAS_PROFILE_BYTES`] bounds a saved alias's command id by the longest id in
    /// the catalog: keep that true as commands are added.
    #[test]
    fn every_command_id_fits_the_saved_alias_bound() {
        for spec in crate::cmd::command_specs() {
            assert!(spec.id.chars().count() <= MAX_COMMAND_ID_CHARS, "`{}` exceeds the alias profile bound", spec.id);
        }
    }

    /// Every built-in alias turned off still fits the saved profile.
    #[test]
    fn every_built_in_alias_turned_off_fits_the_profile() {
        let quoted: usize = crate::cmd::command_specs().iter().flat_map(|c| c.aliases).map(|a| a.len() + 3).sum();
        assert!(quoted <= MAX_OFF_BYTES, "{quoted} bytes");
    }

    /// An alias file path the profile couldn't restore isn't saved in it.
    #[test]
    fn only_paths_the_profile_restores_are_saved() {
        assert!(super::keepable_path("C:\\support\\mine.pgp"));
        assert!(!super::keepable_path(&"x".repeat(super::MAX_ALIAS_FILE_CHARS + 1)));
        assert!(!super::keepable_path("mine\n.pgp"));
    }
}
