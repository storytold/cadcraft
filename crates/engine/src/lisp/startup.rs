//! LISP loaded at startup, from CADCraft's support folder (`<settings>/support`) and the
//! APPLOAD Startup Suite (`<settings>/startup-suite.json`):
//!
//! - `acad.lsp` once per session, in the first drawing (every drawing with ACADLSPASDOC on);
//! - `acaddoc.lsp` in every drawing opened or created;
//! - each `.lsp` file in the Startup Suite, in list order, in every drawing opened or created;
//! - then `S::STARTUP`, when any of them define it.
//!
//! Never from a drawing's own folder: an `acaddoc.lsp` that came along with a downloaded drawing
//! would run on opening it, the way LISP viruses spread.

use std::path::{Path, PathBuf};

use super::value::Value;
use crate::Session;

/// File name in the CADCraft settings directory storing the APPLOAD Startup Suite list.
pub const STARTUP_SUITE_FILE: &str = "startup-suite.json";

/// Maximum number of `.lsp` files held in the Startup Suite list.
const MAX_STARTUP_FILES: usize = 128;
/// Maximum byte length of a single stored Startup Suite path.
const MAX_PATH_BYTES: usize = 4096;
/// Maximum size of `startup-suite.json` read from or written to disk (comfortably accommodates
/// `MAX_STARTUP_FILES` entries of `MAX_PATH_BYTES` bytes plus JSON formatting).
#[cfg(not(target_arch = "wasm32"))]
const MAX_LIST_BYTES: usize = 1024 * 1024;
/// Path-free refusal when the backing `startup-suite.json` lies outside active automation roots.
const SUITE_OUTSIDE_ROOTS: &str = "Startup Suite list is outside the automation roots";

/// The support-folder startup files, in load order: (name, once per session unless ACADLSPASDOC).
const FILES: [(&str, bool); 2] = [("acad.lsp", true), ("acaddoc.lsp", false)];

/// Whether `path` names an AutoLISP routine: APPLOAD and the Startup Suite load `.lsp` files only.
pub(crate) fn is_lisp_path(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("lsp"))
}

/// Whether `path` has a compiled CAD add-on extension that CADCraft does not execute.
fn is_compiled_addon_path(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| ["fas", "vlx", "arx", "dll", "dvb", "dbx"].iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

/// Whether `path` is safe to echo and store (non-blank, bounded length, no control characters).
pub(crate) fn is_safe_path_text(path: &str) -> bool {
    !path.trim().is_empty() && path.len() <= MAX_PATH_BYTES && !path.chars().any(char::is_control)
}

/// User-facing error when a non-`.lsp` file is handed to APPLOAD or the Startup Suite.
pub(crate) fn non_lisp_error(path: &str) -> String {
    if !is_safe_path_text(path) {
        return "invalid AutoLISP path (APPLOAD loads .lsp files)".to_string();
    }
    if is_compiled_addon_path(path) {
        format!("{path}: compiled add-ons (.fas, .vlx, .arx, .dll) are not supported; APPLOAD loads plain-text .lsp AutoLISP files")
    } else {
        format!("{path}: not an AutoLISP file (APPLOAD loads .lsp files)")
    }
}

/// A path the Startup Suite list may hold: non-blank, bounded, no control characters, `.lsp`.
fn acceptable(path: &str) -> bool {
    is_safe_path_text(path) && is_lisp_path(path)
}

/// Collapse `.` and `..` components lexically without requiring the path to exist on disk.
#[cfg(not(target_arch = "wasm32"))]
fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Strip the Win32 verbatim prefix (`\\?\C:\...` or `\\?\UNC\...`) produced by
/// `std::fs::canonicalize` on Windows so persisted paths remain clean and comparable.
#[cfg(windows)]
fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    if let Some(s) = path.to_str() {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            let b = rest.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

#[cfg(all(not(target_arch = "wasm32"), not(windows)))]
fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    path
}

/// Normalize a Startup Suite path lexically without touching the filesystem (used when automation
/// roots confine filesystem probing for an entry outside the allowed roots).
#[cfg(not(target_arch = "wasm32"))]
fn normalize_startup_lexical(path: &str) -> Result<String, String> {
    let norm = strip_windows_verbatim(normalize_lexical(Path::new(path)));
    let text = norm.to_str().ok_or_else(|| "invalid Startup Suite path".to_string())?.to_string();
    if !is_safe_path_text(&text) {
        return Err("invalid Startup Suite path".to_string());
    }
    Ok(text)
}

/// Resolve a Startup Suite path to a normalized absolute path while preserving symlink identity:
/// checks active automation roots before touching the filesystem, canonicalizes the deepest
/// existing ancestor (peeling both normal names and `..` components so `/base/link/../missing/../a.lsp`
/// follows `link` first), then lexically normalizes any remaining non-existent tail components.
#[cfg(not(target_arch = "wasm32"))]
fn resolve_startup_path(path: &str) -> Result<String, String> {
    use std::path::Component;
    if crate::file_access::current().is_some() {
        crate::file_access::check_read(path)?;
    }
    let abs = std::path::absolute(Path::new(path)).map_err(|e| format!("can't resolve relative path: {e}"))?;
    let resolved = if let Ok(canon) = std::fs::canonicalize(&abs) {
        strip_windows_verbatim(canon)
    } else {
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        let mut cur = abs.as_path();
        let base = loop {
            if let Ok(canon) = std::fs::canonicalize(cur) {
                break Some(strip_windows_verbatim(canon));
            }
            match cur.components().next_back() {
                Some(Component::Normal(name)) => {
                    tail.push(name.to_os_string());
                }
                Some(Component::ParentDir) => {
                    tail.push(std::ffi::OsString::from(".."));
                }
                Some(Component::CurDir) => {}
                _ => break None,
            }
            let Some(parent) = cur.parent() else {
                break None;
            };
            cur = parent;
        };
        let mut combined = base.unwrap_or_else(|| cur.to_path_buf());
        for part in tail.into_iter().rev() {
            combined.push(part);
        }
        strip_windows_verbatim(normalize_lexical(&combined))
    };
    let text = resolved.to_str().ok_or_else(|| "invalid Startup Suite path".to_string())?.to_string();
    if !is_safe_path_text(&text) {
        return Err("invalid Startup Suite path".to_string());
    }
    Ok(text)
}

#[cfg(target_arch = "wasm32")]
fn resolve_startup_path(path: &str) -> Result<String, String> {
    Ok(path.to_string())
}

/// Check automation-root access on the backing `startup-suite.json` without leaking its host path.
fn check_suite_access(path: &Path, write: bool) -> Result<(), String> {
    let r = if write { crate::file_access::check_write(path) } else { crate::file_access::check_read(path) };
    r.map_err(|_| SUITE_OUTSIDE_ROOTS.to_string())
}

/// Whether two stored paths refer to the same file spelling on this platform.
fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        #[cfg(windows)]
        let (a_buf, b_buf) = (strip_windows_verbatim(PathBuf::from(a)), strip_windows_verbatim(PathBuf::from(b)));
        #[cfg(windows)]
        let (a, b) = (a_buf.to_string_lossy(), b_buf.to_string_lossy());
        a.len() == b.len()
            && a.bytes().zip(b.bytes()).all(|(x, y)| {
                let norm = |c: u8| if c == b'/' { b'\\' } else { c.to_ascii_lowercase() };
                norm(x) == norm(y)
            })
    } else if cfg!(target_os = "macos") {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Read the Startup Suite list from `path`. `Ok(None)` when the file does not exist yet;
/// `Err` when it exists (or is denied by automation roots) and cannot be read or parsed.
#[cfg(not(target_arch = "wasm32"))]
fn read_suite_file(path: &Path) -> Result<Option<Vec<String>>, String> {
    check_suite_access(path, false)?;
    let bytes = match crate::capped_read::read_capped(path, MAX_LIST_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let raw: Vec<String> = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    let confined = crate::file_access::current().is_some();
    for entry in raw {
        if !acceptable(&entry) || !Path::new(&entry).is_absolute() {
            continue;
        }
        let norm = if confined && crate::file_access::check_read(entry.as_str()).is_err() {
            // Outside automation roots: never probe the filesystem (avoids UNC/device contact and
            // existence oracles); keep only a lexically normalized, safe path for visibility filtering.
            let Ok(lex) = normalize_startup_lexical(&entry) else {
                continue;
            };
            lex
        } else {
            let Ok(res) = resolve_startup_path(&entry) else {
                continue;
            };
            res
        };
        if acceptable(&norm) && !out.iter().any(|p: &String| same_path(p, &norm)) {
            out.push(norm);
            if out.len() >= MAX_STARTUP_FILES {
                break;
            }
        }
    }
    Ok(Some(out))
}

#[cfg(target_arch = "wasm32")]
fn read_suite_file(_path: &Path) -> Result<Option<Vec<String>>, String> {
    Ok(None)
}

/// Persist `list` atomically to `path`, respecting active automation roots and `MAX_LIST_BYTES`.
#[cfg(not(target_arch = "wasm32"))]
fn write_suite_file(path: &Path, list: &[String]) -> Result<(), String> {
    check_suite_access(path, true)?;
    let bytes = serde_json::to_vec_pretty(list).map_err(|e| format!("can't encode startup suite: {e}"))?;
    if bytes.len() > MAX_LIST_BYTES {
        return Err(format!("Startup Suite exceeds the {MAX_LIST_BYTES}-byte limit"));
    }
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create settings folder: {e}"))?;
    }
    crate::atomic_write::write_atomic(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(target_arch = "wasm32")]
fn write_suite_file(_path: &Path, _list: &[String]) -> Result<(), String> {
    Ok(())
}

impl Session {
    /// The folder startup LISP files are read from (`None`: no startup files, the default; the
    /// app sets it).
    pub fn set_lisp_support_dir(&mut self, dir: Option<PathBuf>) {
        self.lisp.support_dir = dir;
    }

    /// The folder startup LISP files are read from.
    pub fn lisp_support_dir(&self) -> Option<&Path> {
        self.lisp.support_dir.as_deref()
    }

    /// Make the startup files wait for the drawing `uid` (`None`: for none). A host holds them
    /// for a blank drawing that stands in while a file is read, so that they load into the
    /// drawing that stays.
    pub fn hold_lisp_startup(&mut self, uid: Option<u64>) {
        self.lisp.startup_held = uid;
    }

    /// Whether LISP has run in the drawing `uid`, which then has an environment of its own.
    pub fn lisp_ran_in(&self, uid: u64) -> bool {
        self.lisp.envs.contains_key(&uid)
    }

    /// Whether the drawing `uid` still has its startup files to come: they wait while it is held or
    /// a command runs ([`Session::lisp_tick`]). A host keeps back what has to follow them.
    pub fn lisp_startup_pending(&self, uid: u64) -> bool {
        (self.lisp.support_dir.is_some() || !self.lisp.startup_suite.is_empty()) && !self.lisp.autoloaded.contains(&uid)
    }

    /// Whether [`Session::lisp_autoload`] is currently evaluating startup routines.
    pub(crate) fn lisp_in_startup(&self) -> bool {
        self.lisp.in_startup
    }

    /// Configure the backing JSON file for the APPLOAD Startup Suite (`None`: in-memory only).
    /// When `Some(path)` exists on disk its `.lsp` entries are loaded immediately.
    pub fn set_lisp_startup_file(&mut self, path: Option<PathBuf>) {
        self.lisp.startup_suite_file = path.clone();
        self.lisp.startup_suite_unreadable = None;
        self.lisp.startup_suite_error_reported = false;
        let Some(path) = path else { return };
        match read_suite_file(&path) {
            Ok(Some(list)) => self.lisp.startup_suite = list,
            Ok(None) => self.lisp.startup_suite.clear(),
            Err(why) => {
                self.lisp.startup_suite.clear();
                self.lisp.startup_suite_unreadable = Some(why);
            }
        }
    }

    /// Re-read and validate the backing file before any mutation: recovers automatically if a
    /// previously corrupt file was repaired, clears cached entries if the file was deleted on
    /// disk, picks up concurrent updates, and refuses to overwrite a currently corrupt file.
    #[cfg(not(target_arch = "wasm32"))]
    fn refresh_startup_from_disk(&mut self) -> Result<(), String> {
        let Some(file) = self.lisp.startup_suite_file.clone() else { return Ok(()) };
        check_suite_access(&file, true)?;
        match read_suite_file(&file) {
            Ok(Some(latest)) => {
                self.lisp.startup_suite = latest;
                self.lisp.startup_suite_unreadable = None;
                self.lisp.startup_suite_error_reported = false;
                Ok(())
            }
            Ok(None) => {
                self.lisp.startup_suite.clear();
                self.lisp.startup_suite_unreadable = None;
                self.lisp.startup_suite_error_reported = false;
                Ok(())
            }
            Err(why) => {
                self.lisp.startup_suite_unreadable = Some(why.clone());
                Err(format!("the Startup Suite list cannot be read, so it is left as it is ({why})"))
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn refresh_startup_from_disk(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// Ordered `.lsp` paths currently registered in the APPLOAD Startup Suite.
    pub fn lisp_startup_suite(&self) -> &[String] {
        &self.lisp.startup_suite
    }

    /// Startup Suite paths visible under the current file-access policy. Enforces automation roots
    /// first (with a path-free error), reports backing-file load errors, and filters entries
    /// outside allowed roots.
    pub fn lisp_startup_suite_visible(&self) -> Result<Vec<String>, String> {
        if let Some(file) = self.lisp.startup_suite_file.as_deref() {
            check_suite_access(file, false)?;
        }
        if let Some(why) = &self.lisp.startup_suite_unreadable {
            return Err(format!("the Startup Suite list cannot be read ({why})"));
        }
        Ok(self.lisp.startup_suite.iter().filter(|p| crate::file_access::check_read(p.as_str()).is_ok()).cloned().collect())
    }

    /// Error recorded when `startup-suite.json` existed on disk but could not be read or parsed.
    pub fn lisp_startup_suite_error(&self) -> Option<&str> {
        self.lisp.startup_suite_unreadable.as_deref()
    }

    /// Add `path` to the APPLOAD Startup Suite, persisting to the configured file when set.
    /// Paths are resolved and normalized (preserving symlink identity) before deduplication.
    /// Returns `(stored_path, added)` where `added` is `false` when the path was already listed.
    pub fn add_lisp_startup_file(&mut self, path: &str) -> Result<(String, bool), String> {
        self.refresh_startup_from_disk()?;
        if path.trim().is_empty() {
            return Err("`path` is required".to_string());
        }
        if !is_safe_path_text(path) {
            return Err("invalid Startup Suite path".to_string());
        }
        if !is_lisp_path(path) {
            return Err(non_lisp_error(path));
        }
        crate::file_access::check_read(path)?;
        let resolved = resolve_startup_path(path)?;
        crate::file_access::check_read(&resolved)?;
        if let Some(existing) = self.lisp.startup_suite.iter().find(|p| same_path(p, &resolved)) {
            return Ok((existing.clone(), false));
        }
        if self.lisp.startup_suite.len() >= MAX_STARTUP_FILES {
            return Err(format!("at most {MAX_STARTUP_FILES} Startup Suite files"));
        }
        let mut next = self.lisp.startup_suite.clone();
        next.push(resolved.clone());
        if let Some(file) = self.lisp.startup_suite_file.as_deref() {
            write_suite_file(file, &next)?;
        }
        self.lisp.startup_suite = next;
        Ok((resolved, true))
    }

    /// Remove `path` from the APPLOAD Startup Suite, persisting to the configured file when set.
    /// Returns `true` if a matching entry was removed.
    pub fn remove_lisp_startup_file(&mut self, path: &str) -> Result<bool, String> {
        self.refresh_startup_from_disk()?;
        if path.trim().is_empty() {
            return Err("`path` is required".to_string());
        }
        let resolved = if crate::file_access::current().is_some() && crate::file_access::check_read(path).is_err() {
            #[cfg(not(target_arch = "wasm32"))]
            {
                normalize_startup_lexical(path).unwrap_or_else(|_| path.to_string())
            }
            #[cfg(target_arch = "wasm32")]
            {
                path.to_string()
            }
        } else {
            resolve_startup_path(path).unwrap_or_else(|_| path.to_string())
        };
        let matches = |p: &String| same_path(p, path) || same_path(p, &resolved);
        if !self.lisp.startup_suite.iter().any(matches) {
            return Ok(false);
        }
        let mut next = self.lisp.startup_suite.clone();
        next.retain(|p| !matches(p));
        if let Some(file) = self.lisp.startup_suite_file.as_deref() {
            write_suite_file(file, &next)?;
        }
        self.lisp.startup_suite = next;
        Ok(true)
    }

    /// Remove every entry from the APPLOAD Startup Suite, persisting when configured.
    /// Returns the number of removed entries.
    pub fn clear_lisp_startup_suite(&mut self) -> Result<usize, String> {
        self.refresh_startup_from_disk()?;
        let removed = self.lisp.startup_suite.len();
        if removed == 0 {
            return Ok(0);
        }
        if let Some(file) = self.lisp.startup_suite_file.as_deref() {
            write_suite_file(file, &[])?;
        }
        self.lisp.startup_suite.clear();
        Ok(removed)
    }

    /// Load the startup files (support folder + Startup Suite) into the active drawing, once
    /// (called from [`Session::lisp_tick`] and around script drawing changes).
    pub(crate) fn lisp_autoload(&mut self) {
        if let Some(why) = self.lisp.startup_suite_unreadable.clone()
            && !self.lisp.startup_suite_error_reported
        {
            self.lisp.startup_suite_error_reported = true;
            if why == SUITE_OUTSIDE_ROOTS {
                self.echo(SUITE_OUTSIDE_ROOTS.to_string());
            } else {
                self.echo(format!("Startup Suite: cannot read list ({why})"));
            }
        }
        if self.lisp.support_dir.is_none() && self.lisp.startup_suite.is_empty() {
            return;
        }
        // A running command would take what a startup file types with `(command …)`: wait for it.
        if self.lisp.active || self.running.is_some() {
            return;
        }
        let Ok(uid) = self.state().map(|s| s.uid) else { return };
        if self.lisp.startup_held == Some(uid) || !self.lisp.autoloaded.insert(uid) {
            return;
        }
        let prev_in_startup = self.lisp.in_startup;
        self.lisp.in_startup = true;
        if let Some(dir) = self.lisp.support_dir.clone() {
            let per_drawing = self.settings.acadlspasdoc;
            for (name, once) in FILES {
                if self.state().ok().map(|s| s.uid) != Some(uid) {
                    break;
                }
                if once && self.lisp.acad_loaded && !per_drawing {
                    continue;
                }
                let Some(text) = super::builtins::read_text_file(dir.join(name)) else { continue };
                if once {
                    self.lisp.acad_loaded = true;
                }
                self.lisp.files.insert(name.trim_end_matches(".lsp").to_string(), text.clone());
                // Startup files don't ask for input: they run to the end. Errors are shown.
                match self.lisp_eval(&text, false, true, Vec::new()) {
                    Ok(Some(Err(e))) => self.echo(format!("{name}: {e}")),
                    Err(e) => self.echo(format!("{name}: {e}")),
                    Ok(_) => {}
                }
            }
        }
        let suite = self.lisp.startup_suite.clone();
        for path in suite {
            if self.state().ok().map(|s| s.uid) != Some(uid) {
                break;
            }
            if !acceptable(&path) {
                continue;
            }
            let Some(text) = super::builtins::read_text_file(&path) else {
                self.echo(format!("{path}: can't read the file"));
                continue;
            };
            let key = super::file_key(&path);
            let before = self.lisp.files.insert(key.clone(), text.clone());
            let label = Path::new(&path).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(&path);
            match self.lisp_eval(&text, false, true, Vec::new()) {
                Ok(Some(Err(e))) => self.echo(format!("{label}: {e}")),
                Err(e) => {
                    match before {
                        Some(old) => {
                            self.lisp.files.insert(key, old);
                        }
                        None => {
                            self.lisp.files.remove(&key);
                        }
                    }
                    self.echo(format!("{label}: {e}"));
                }
                Ok(_) => {}
            }
        }
        if self.state().ok().map(|s| s.uid) == Some(uid) && matches!(self.lisp_var("S::STARTUP"), Value::Func(_) | Value::Subr(_)) {
            let _ = self.lisp_eval("(S::STARTUP)", false, true, Vec::new());
        }
        self.lisp.in_startup = prev_in_startup;
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;

    #[test]
    fn startup_files_wait_while_held_for_a_stand_in() {
        let dir = crate::temp_dir::TempDir::new("stand-in-startup");
        dir.file("acaddoc.lsp", "(setq ran 1)");
        let mut s = Session::empty();
        s.new_drawing(true);
        let uid = s.state().unwrap().uid;
        s.set_lisp_support_dir(Some(dir.to_path_buf()));
        s.hold_lisp_startup(Some(uid));
        s.lisp_tick();
        assert!(!s.lisp_ran_in(uid));
        // A command started meanwhile goes on undisturbed; the files follow it.
        s.start("line").unwrap();
        s.hold_lisp_startup(None);
        s.lisp_tick();
        assert!(!s.lisp_ran_in(uid));
        s.cancel();
        s.lisp_tick();
        assert!(s.lisp_ran_in(uid));
    }
}
