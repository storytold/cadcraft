//! Named profiles (Options ▸ Profiles): sets of preferences to switch between. The current
//! profile's settings are the live ones; the others are kept as the OPTIONS JSON of their settings
//! and saved with [`CadApp::profile_json`]. A profile holds the preferences OPTIONS reports except
//! the interface language, the command line's width (part of the panel arrangement) and what the
//! open drawing keeps itself: switching profiles never changes a drawing.
//!
//! `options.profile` is their JSON form (the Profiles tab uses it too):
//!
//! | `action` | parameters | does |
//! |---|---|---|
//! | `list` (default) | | `{current, profiles}` |
//! | `set` | `name` | make `name` current: the current one's settings are kept, `name`'s applied |
//! | `add` | `name` | a new profile with the current settings |
//! | `copy` | `name`, `newName` | a new profile with `name`'s settings |
//! | `rename` | `name`, `newName` | |
//! | `delete` | `name` | not the current profile |
//! | `reset` | `name?` (default the current) | back to the defaults |
//! | `export` | `name?` (default the current), `path?` | writes a profile file; without `path` returns its `text` |
//! | `import` | `path` or `text`, `name?` (default the file's, numbered if taken) | adds the file's profile |
//!
//! `set` and `import` name the settings they could not use in `ignored`. A profile file never
//! carries the folder for automatic saves or the default template: they name folders of one
//! computer, and a file from someone else must not choose where drawings are written.

use std::collections::BTreeMap;

use cadcraft_engine::cmd::options::{DRAWING_VARS, is_profile_var};
use serde_json::{Map, Value, json};

use crate::CadApp;

/// The command id of the JSON form.
pub const COMMAND: &str = "options.profile";
/// The profile a first run starts with.
pub const FIRST: &str = "Default";
/// The most profiles kept.
pub const MAX_PROFILES: usize = 64;
/// The longest profile name.
pub(super) const MAX_NAME: usize = 64;
/// The largest profile file `import` reads.
const MAX_FILE: usize = 256 * 1024;
/// The most room the named profiles take in the saved profile: each at most a profile file.
pub(super) const MAX_SAVED_BYTES: usize = MAX_PROFILES * MAX_FILE;
/// The most settings one saved profile holds.
const MAX_SETTINGS: usize = 512;
/// The `format` of a profile file.
const FORMAT: &str = "cadcraft-profile";
/// Preferences a profile leaves alone, with the engine's [`DRAWING_VARS`]: `dimStyle` is the open
/// drawing's dimension style (`dimDefaults`, for new drawings, is in the profile).
const NOT_IN_PROFILE: &[&str] = &["interfaceLanguage", "commandLineWidth", "dimStyle"];
/// Settings that name folders of this computer: kept in the profiles here, in no profile file.
const THIS_COMPUTER: &[&str] = &["SAVEFILEPATH", "QNEWTEMPLATE"];

/// Whether `key` is one of `names` (any case).
fn named(names: &[&str], key: &str) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(key.trim()))
}

/// The named profiles.
#[derive(Clone, Debug, PartialEq)]
pub struct Profiles {
    /// The current profile's name.
    pub current: String,
    /// The other profiles' settings (OPTIONS JSON), by name.
    saved: BTreeMap<String, Value>,
}

impl Default for Profiles {
    fn default() -> Self {
        Profiles { current: FIRST.into(), saved: BTreeMap::new() }
    }
}

/// A profile's name as the dialog shows it: the first-run profile's in the interface language.
pub fn display_name(name: &str) -> &str {
    if name == FIRST { crate::i18n::t(FIRST) } else { name }
}

impl Profiles {
    /// Every profile's name, the current one included, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.saved.keys().filter(|n| **n != self.current).cloned().collect();
        v.push(self.current.clone());
        v.sort_by_key(|n| n.to_lowercase());
        v
    }

    /// The profile called `name` (any case), as it is spelled.
    pub fn find(&self, name: &str) -> Option<String> {
        let n = name.trim();
        if self.current.eq_ignore_ascii_case(n) {
            return Some(self.current.clone());
        }
        self.saved.keys().find(|k| k.eq_ignore_ascii_case(n)).cloned()
    }

    pub(super) fn saved_json(&self) -> Value {
        Value::Object(self.saved.iter().filter(|(n, _)| **n != self.current).map(|(n, v)| (n.clone(), v.clone())).collect())
    }

    /// Read the names and profiles [`CadApp::profile_json`] saved; bad entries are skipped.
    pub(super) fn load(&mut self, v: &Value) {
        if let Some(n) = v.get("profileName").and_then(Value::as_str).and_then(|n| valid_name(n).ok()) {
            self.current = n;
        }
        if let Some(obj) = v.get("profiles").and_then(Value::as_object) {
            self.saved = obj
                .iter()
                .filter_map(|(n, s)| Some((valid_name(n).ok()?, settings_of(s)?.0)))
                .filter(|(n, _)| !n.eq_ignore_ascii_case(&self.current))
                .take(MAX_PROFILES - 1)
                .collect();
        }
    }
}

/// A profile name: trimmed, 1-64 characters, no control characters.
fn valid_name(n: &str) -> Result<String, String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(format!("a profile name has 1 to {MAX_NAME} characters"));
    }
    Ok(n.to_string())
}

/// Saved settings: what a profile can hold of an object's first [`MAX_SETTINGS`] entries, and the
/// names of those it can't. Saved and imported profiles are untrusted, so nothing else is kept.
fn settings_of(v: &Value) -> Option<(Value, Vec<String>)> {
    let mut kept = Map::new();
    let mut ignored = Vec::new();
    for (k, v) in v.as_object()?.iter().take(MAX_SETTINGS) {
        if named(NOT_IN_PROFILE, k) || named(DRAWING_VARS, k) {
            continue;
        }
        let usable = match super::parse_ui(k, v, &mut super::UiChanges::default()) {
            Ok(true) => true,
            // The engine's: `set` checks the value, here only that it is a small one.
            Ok(false) => {
                is_profile_var(k) && !v.is_object() && !v.is_array() && v.as_str().is_none_or(|s| s.chars().count() <= super::MAX_PATH_CHARS)
            }
            Err(_) => false,
        };
        if usable {
            kept.insert(k.clone(), v.clone());
        } else {
            ignored.push(k.chars().take(MAX_NAME).collect());
        }
    }
    Some((Value::Object(kept), ignored))
}

/// The current settings as a profile keeps them.
pub fn snapshot(app: &CadApp) -> Value {
    let mut m = match super::report(app) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    m.retain(|k, _| !named(NOT_IN_PROFILE, k) && !named(DRAWING_VARS, k));
    Value::Object(m)
}

/// `settings`, unless they are more than a profile file holds: what is kept can be exported, read
/// back and saved with the others.
fn bounded(settings: Value) -> Result<Value, String> {
    // Room for the longest name and the lines around the settings.
    let most = MAX_FILE - 2048;
    if serde_json::to_string_pretty(&settings).map_or(usize::MAX, |s| s.len()) > most {
        return Err(format!("options.profile: the settings are too large for a profile (at most {} KB)", MAX_FILE / 1024));
    }
    Ok(settings)
}

/// Make `settings` the live settings: the defaults, then each setting that is still valid; the
/// names of the others are returned. The bars, panels and their layout are in no profile, so they
/// stay (a plain reset brings them back).
fn apply(app: &mut CadApp, settings: &Value) -> Vec<String> {
    super::reset_preferences(app);
    // Usually every setting is valid, and they are changed in one go.
    if super::run_json(app, settings).is_ok() {
        return Vec::new();
    }
    let mut ignored = Vec::new();
    for (k, v) in settings.as_object().into_iter().flatten() {
        let one: Map<String, Value> = std::iter::once((k.clone(), v.clone())).collect();
        if super::run_json(app, &Value::Object(one)).is_err() {
            ignored.push(k.clone());
        }
    }
    ignored
}

fn list(app: &CadApp) -> Value {
    json!({ "current": app.profiles.current, "profiles": app.profiles.names() })
}

fn name_param(p: &Value, key: &str) -> Result<String, String> {
    valid_name(p.get(key).and_then(Value::as_str).ok_or_else(|| format!("options.profile: `{key}` is required"))?)
}

/// An existing profile named by `p[key]`.
fn existing(app: &CadApp, p: &Value, key: &str) -> Result<String, String> {
    let n = name_param(p, key)?;
    app.profiles.find(&n).ok_or_else(|| format!("options.profile: there is no profile \"{n}\""))
}

/// A name no profile has yet, and room for one more.
fn fresh(app: &CadApp, p: &Value, key: &str) -> Result<String, String> {
    let n = name_param(p, key)?;
    if app.profiles.find(&n).is_some() {
        return Err(format!("options.profile: a profile named \"{n}\" already exists"));
    }
    if app.profiles.names().len() >= MAX_PROFILES {
        return Err(format!("options.profile: at most {MAX_PROFILES} profiles"));
    }
    Ok(n)
}

/// The settings of the profile called `name` (the current one's are the live settings).
fn settings(app: &CadApp, name: &str) -> Value {
    if name == app.profiles.current { snapshot(app) } else { app.profiles.saved.get(name).cloned().unwrap_or_else(|| json!({})) }
}

/// The name suggested for `name`'s file: what no file system takes is `_`, and the ending keeps a
/// name Windows reserves (`CON`) from standing alone.
pub(super) fn file_name(name: &str) -> String {
    let stem: String = name.chars().map(|c| if c.is_alphanumeric() || " -_()+,".contains(c) { c } else { '_' }).collect();
    format!("{} profile.json", stem.trim())
}

/// A profile file's text, without what belongs to this computer.
fn file_text(name: &str, mut settings: Value) -> String {
    if let Some(m) = settings.as_object_mut() {
        m.retain(|k, _| !named(THIS_COMPUTER, k));
    }
    serde_json::to_string_pretty(&json!({ "format": FORMAT, "version": 1, "name": name, "settings": settings })).unwrap_or_default()
}

/// The profile file at `path`, which automation may have been kept from ([`file_access`]).
///
/// [`file_access`]: cadcraft_engine::file_access
#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &str) -> Result<String, String> {
    cadcraft_engine::file_access::check_read(path)?;
    let bytes = cadcraft_engine::capped_read::read_capped(path.as_ref(), MAX_FILE).map_err(|e| format!("{path}: {e}"))?;
    String::from_utf8(bytes).map_err(|_| format!("{path}: not a profile file"))
}

/// Write a profile file; the topmost folder made for it, if any.
#[cfg(not(target_arch = "wasm32"))]
fn write_file(path: &str, text: &str) -> Result<Option<String>, String> {
    use cadcraft_engine::atomic_write::{missing_folder, write_atomic_making_folders};
    cadcraft_engine::file_access::check_write(path)?;
    let file = std::path::Path::new(path);
    let folder = missing_folder(file);
    write_atomic_making_folders(file, text.as_bytes()).map_err(|e| format!("{path}: {e}"))?;
    Ok(folder.map(|f| f.display().to_string()))
}

#[cfg(target_arch = "wasm32")]
fn read_file(_: &str) -> Result<String, String> {
    Err("files can't be read by path in the browser; pass the file's `text`".into())
}

#[cfg(target_arch = "wasm32")]
fn write_file(_: &str, _: &str) -> Result<Option<String>, String> {
    Err("files can't be written by path in the browser; leave `path` out for the `text`".into())
}

/// A file path given as `path`.
fn path_param(p: &Value) -> Result<Option<&str>, String> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(path) => {
            path.as_str().map(str::trim).filter(|p| !p.is_empty()).map(Some).ok_or_else(|| "options.profile: `path` must be a file path".into())
        }
    }
}

/// `reply` with the settings that could not be used, when there are any.
fn with_ignored(mut reply: Value, ignored: &[String]) -> Value {
    if !ignored.is_empty() {
        reply["ignored"] = json!(ignored);
    }
    reply
}

/// The JSON form ([module docs](self)).
pub fn run(app: &mut CadApp, p: &Value) -> Result<Value, String> {
    let action = match p.get("action") {
        None | Some(Value::Null) => "list",
        Some(Value::String(a)) => a.as_str(),
        Some(_) => return Err("options.profile: `action` must be text".into()),
    };
    match action {
        "list" => {}
        "set" => {
            let name = existing(app, p, "name")?;
            if name != app.profiles.current {
                let mine = bounded(snapshot(app))?;
                let theirs = app.profiles.saved.remove(&name).unwrap_or_else(|| json!({}));
                let old = std::mem::replace(&mut app.profiles.current, name);
                app.profiles.saved.insert(old, mine);
                let ignored = apply(app, &theirs);
                return Ok(with_ignored(list(app), &ignored));
            }
        }
        "add" => {
            let name = fresh(app, p, "name")?;
            let s = bounded(snapshot(app))?;
            app.profiles.saved.insert(name, s);
        }
        "copy" => {
            let from = existing(app, p, "name")?;
            let name = fresh(app, p, "newName")?;
            let s = bounded(settings(app, &from))?;
            app.profiles.saved.insert(name, s);
        }
        "rename" => {
            let from = existing(app, p, "name")?;
            let to = name_param(p, "newName")?;
            if app.profiles.find(&to).is_some_and(|n| n != from) {
                return Err(format!("options.profile: a profile named \"{to}\" already exists"));
            }
            if from == app.profiles.current {
                app.profiles.current = to;
            } else if let Some(s) = app.profiles.saved.remove(&from) {
                app.profiles.saved.insert(to, s);
            }
        }
        "delete" => {
            let name = existing(app, p, "name")?;
            if name == app.profiles.current {
                return Err("options.profile: the current profile can't be deleted; make another one current first".into());
            }
            app.profiles.saved.remove(&name);
        }
        "reset" => {
            let name = match p.get("name") {
                Some(_) => existing(app, p, "name")?,
                None => app.profiles.current.clone(),
            };
            if name == app.profiles.current {
                super::run_json(app, &json!({ "reset": true }))?;
                super::reset_safety();
            } else {
                app.profiles.saved.insert(name, json!({}));
            }
        }
        "export" => {
            let name = match p.get("name") {
                Some(_) => existing(app, p, "name")?,
                None => app.profiles.current.clone(),
            };
            let text = file_text(&name, bounded(settings(app, &name))?);
            let Some(path) = path_param(p)? else { return Ok(json!({ "name": name, "text": text })) };
            let folder = write_file(path, &text).map_err(|e| format!("options.profile: {e}"))?;
            let mut reply = json!({ "name": name, "path": path });
            if let Some(folder) = folder {
                reply["createdFolder"] = json!(folder);
            }
            return Ok(reply);
        }
        "import" => {
            let text = match (p.get("text").and_then(Value::as_str), path_param(p)?) {
                (Some(t), _) if t.len() <= MAX_FILE => t.to_string(),
                (Some(_), _) => return Err("options.profile: `text` is too large for a profile".into()),
                (None, Some(path)) => read_file(path).map_err(|e| format!("options.profile: {e}"))?,
                (None, None) => return Err("options.profile: `path` or `text` is required".into()),
            };
            let v: Value = serde_json::from_str(&text).map_err(|e| format!("options.profile: not a profile file ({e})"))?;
            if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
                return Err("options.profile: not a CADCraft profile file".into());
            }
            let (mut s, mut ignored) = v.get("settings").and_then(settings_of).ok_or("options.profile: the profile file has no settings")?;
            if let Some(m) = s.as_object_mut() {
                ignored.extend(m.keys().filter(|k| named(THIS_COMPUTER, k)).cloned());
                m.retain(|k, _| !named(THIS_COMPUTER, k));
            }
            let name = match p.get("name") {
                Some(_) => fresh(app, p, "name")?,
                // The file's own name; one a profile already has gets a number.
                None => {
                    let base = v.get("name").and_then(Value::as_str).and_then(|n| valid_name(n).ok()).unwrap_or_else(|| "Imported".into());
                    let short: String = base.chars().take(MAX_NAME - 5).collect();
                    let free = (1..=MAX_PROFILES + 1)
                        .map(|i| if i == 1 { base.clone() } else { format!("{short} ({i})") })
                        .find(|n| app.profiles.find(n).is_none())
                        .ok_or("options.profile: no free profile name")?;
                    fresh(app, &json!({ "name": free }), "name")?
                }
            };
            app.profiles.saved.insert(name.clone(), bounded(s)?);
            let mut out = list(app);
            out["name"] = json!(name);
            return Ok(with_ignored(out, &ignored));
        }
        other => return Err(format!("options.profile: unknown action `{other}` (list, set, add, copy, rename, delete, reset, export, import)")),
    }
    Ok(list(app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggested_file_name_is_one_every_system_takes() {
        for name in ["CON", "../../etc/passwd", "a<b>:\"c/d\\e|f?g*", "trailing. ", ".hidden", "辦公室"] {
            let file = file_name(name);
            assert!(!file.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) && !file.starts_with(['.', ' ']), "{file}");
            assert!(!file.split('.').next().is_some_and(|stem| stem.eq_ignore_ascii_case(name)), "{file}");
        }
        assert_ne!(file_name("辦公室"), file_name("___"), "letters of any script stay");
    }
}
