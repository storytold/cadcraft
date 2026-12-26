//! The user's plot style folder: plot style tables kept as files on the computer, which every
//! drawing can use (STYLESMANAGER `where: "folder"`, `docs/plot-styles.md`).
//!
//! Each table is one file in our own format ([`cadcraft_doc::PlotStyleTable::to_file_text`]),
//! named after the table plus `.json`: `studio.ctb.json` holds `studio.ctb`. Native builds use
//! the `plotstyles` folder of the CADCraft settings directory ([`crate::settings_dir::current`]);
//! the web keeps the tables for the session. A host can install another store with
//! [`set_plot_style_store`] (first call wins).
//!
//! The tables read are handed to `cadcraft_doc` ([`cadcraft_doc::set_plot_style_folder`]), so
//! layouts, plots and the screen find them by name like the drawing's own tables.

use std::sync::{Mutex, OnceLock};

use cadcraft_doc::PlotStyleTable;

/// Ending of a table file.
pub const FILE_EXT: &str = ".json";
/// Most table files read from the folder.
pub const MAX_FILES: usize = 1000;

/// Where table files live. Names are file names ending in [`FILE_EXT`]; the engine never passes paths.
#[derive(Clone, Copy)]
pub struct PlotStyleStore {
    /// The folder as the user would look for it, if it is a place on disk.
    pub location: fn() -> Option<String>,
    /// File names in the folder.
    pub list: fn() -> std::result::Result<Vec<String>, String>,
    pub read: fn(&str) -> std::result::Result<String, String>,
    pub write: fn(&str, &str) -> std::result::Result<(), String>,
    pub delete: fn(&str) -> std::result::Result<(), String>,
}

static STORE: OnceLock<PlotStyleStore> = OnceLock::new();
static MEMORY: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Files skipped by the last read, with the reason.
static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Which file holds each table the last read found: (table name, file name). A file need not be
/// named after its table (`studio.json` holds `studio.ctb`), and edits go back to that file.
static SOURCES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static READ_ONCE: OnceLock<()> = OnceLock::new();
/// Held through a whole read, so a read that started before a change can't hand `cadcraft_doc`
/// its older list after the read that follows the change.
static READING: Mutex<()> = Mutex::new(());

/// Install the host's plot style folder (first call wins).
pub fn set_plot_style_store(s: PlotStyleStore) {
    let _ = STORE.set(s);
}

/// Whether `name` can be a table file's name: no path separators, no leading dot, no characters
/// a file system refuses, at most 200 characters (the file name adds its ending).
pub fn valid_table_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n == name
        && n.chars().count() <= 200
        && !n.starts_with('.')
        && !n.ends_with('.')
        && !n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'))
}

/// The file that holds table `name`.
pub fn file_name(name: &str) -> String {
    format!("{name}{FILE_EXT}")
}

impl PlotStyleStore {
    /// A folder kept in memory for the life of the process.
    pub fn memory() -> PlotStyleStore {
        fn lock() -> std::result::Result<std::sync::MutexGuard<'static, Vec<(String, String)>>, String> {
            MEMORY.lock().map_err(|_| "the plot style folder is unavailable".to_string())
        }
        PlotStyleStore {
            location: || None,
            list: || Ok(lock()?.iter().map(|(n, _)| n.clone()).collect()),
            read: |n| lock()?.iter().find(|(f, _)| f == n).map(|(_, t)| t.clone()).ok_or_else(|| format!("{n}: no such file")),
            write: |n, t| {
                let mut m = lock()?;
                m.retain(|(f, _)| f != n);
                m.push((n.to_string(), t.to_string()));
                Ok(())
            },
            delete: |n| {
                let mut m = lock()?;
                let before = m.len();
                m.retain(|(f, _)| f != n);
                if m.len() == before { Err(format!("{n}: no such file")) } else { Ok(()) }
            },
        }
    }

    /// The `plotstyles` folder of the CADCraft settings directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn settings_folder() -> PlotStyleStore {
        fn dir() -> std::result::Result<std::path::PathBuf, String> {
            crate::settings_dir::current()
                .map(|r| r.join("plotstyles"))
                .ok_or_else(|| "there is no settings folder for plot style tables".to_string())
        }
        fn file(n: &str) -> std::result::Result<std::path::PathBuf, String> {
            let ok = n.strip_suffix(FILE_EXT).is_some_and(valid_table_name);
            if !ok {
                return Err(format!("`{n}` is not a plot style table file name"));
            }
            Ok(dir()?.join(n))
        }
        PlotStyleStore {
            location: || dir().ok().map(|d| d.display().to_string()),
            list: || {
                let d = dir()?;
                crate::file_access::check_read(&d)?;
                let rd = match std::fs::read_dir(d) {
                    Ok(rd) => rd,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
                    Err(e) => return Err(e.to_string()),
                };
                // All of them: `reload` keeps the first [`MAX_FILES`] in name order and says so.
                Ok(rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(FILE_EXT) && !n.starts_with('.')).collect())
            },
            read: |n| {
                let p = file(n)?;
                crate::file_access::check_read(&p)?;
                let bytes = crate::capped_read::read_capped(&p, cadcraft_doc::MAX_TABLE_FILE).map_err(|e| format!("{n}: {e}"))?;
                String::from_utf8(bytes).map_err(|e| format!("{n}: {e}"))
            },
            write: |n, t| {
                let p = file(n)?;
                crate::file_access::check_write(&p)?;
                std::fs::create_dir_all(dir()?).map_err(|e| e.to_string())?;
                crate::atomic_write::write_atomic(&p, t.as_bytes()).map_err(|e| format!("{n}: {e}"))
            },
            delete: |n| {
                let p = file(n)?;
                crate::file_access::check_write(&p)?;
                std::fs::remove_file(p).map_err(|e| format!("{n}: {e}"))
            },
        }
    }
}

fn store() -> PlotStyleStore {
    *STORE.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            PlotStyleStore::settings_folder()
        }
        #[cfg(target_arch = "wasm32")]
        {
            PlotStyleStore::memory()
        }
    })
}

/// The folder as the user would look for it (`None` on the web or without a settings folder).
pub fn location() -> Option<String> {
    (store().location)()
}

/// Files the last read skipped, and why.
pub fn warnings() -> Vec<String> {
    WARNINGS.lock().map(|w| w.clone()).unwrap_or_default()
}

/// The table a file holds: named after the file (so renaming the file renames the table), with
/// the `.ctb`/`.stb` ending its kind asks for.
fn table_from_file(file: &str, text: &str) -> std::result::Result<PlotStyleTable, String> {
    let mut t = PlotStyleTable::from_file_text(text)?;
    let stem = file.strip_suffix(FILE_EXT).unwrap_or(file);
    let ext = if t.is_color_dependent() { ".ctb" } else { ".stb" };
    let lower = stem.to_ascii_lowercase();
    t.name = if lower.ends_with(ext) {
        stem.to_string()
    } else if lower.ends_with(".ctb") || lower.ends_with(".stb") {
        return Err(format!("the file name ends in {} but the table is {}", &stem[stem.len() - 4..], kind_words(&t)));
    } else {
        format!("{stem}{ext}")
    };
    Ok(t)
}

fn kind_words(t: &PlotStyleTable) -> &'static str {
    if t.is_color_dependent() { "colour-dependent (.ctb)" } else { "named (.stb)" }
}

/// Read the folder again and hand its tables to `cadcraft_doc`. Unreadable files are skipped and
/// listed in [`warnings`]; a folder that can't be listed counts as empty.
pub fn reload() -> Vec<PlotStyleTable> {
    let _reading = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let st = store();
    let mut warn = Vec::new();
    let mut tables: Vec<PlotStyleTable> = Vec::new();
    let mut sources = Vec::new();
    match (st.list)() {
        Ok(mut files) => {
            files.sort();
            if files.len() > MAX_FILES {
                warn.push(format!("only the first {MAX_FILES} files by name are read; {} more were left out", files.len() - MAX_FILES));
            }
            for f in files.iter().take(MAX_FILES) {
                match (st.read)(f).and_then(|text| table_from_file(f, &text)) {
                    Ok(t) if tables.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) => {
                        warn.push(format!("{f}: another file already holds `{}`", t.name));
                    }
                    Ok(t) => {
                        sources.push((t.name.clone(), f.clone()));
                        tables.push(t);
                    }
                    Err(e) => warn.push(format!("{f}: {e}")),
                }
            }
        }
        Err(e) => warn.push(e),
    }
    tables.sort_by_key(|t| t.name.to_lowercase());
    if let Ok(mut w) = WARNINGS.lock() {
        *w = warn;
    }
    if let Ok(mut x) = SOURCES.lock() {
        *x = sources;
    }
    cadcraft_doc::set_plot_style_folder(tables.clone());
    let _ = READ_ONCE.set(());
    tables
}

/// Read the folder the first time a session starts; later calls do nothing.
pub fn read_once() {
    if READ_ONCE.get().is_none() {
        reload();
    }
}

/// The file that holds table `name`: the one the last read found it in, else one named after it
/// in any case.
fn held_by(st: &PlotStyleStore, name: &str) -> Option<String> {
    let known = SOURCES.lock().ok().and_then(|x| x.iter().find(|(t, _)| t.eq_ignore_ascii_case(name)).map(|(_, f)| f.clone()));
    known.or_else(|| {
        let file = file_name(name);
        (st.list)().unwrap_or_default().into_iter().find(|f| f.eq_ignore_ascii_case(&file))
    })
}

/// Write `t` to the folder and read it again. The file that held a table of the same name (under
/// another file name, or another case of it) is replaced, not doubled.
pub fn write(t: &PlotStyleTable) -> std::result::Result<(), String> {
    if !valid_table_name(&t.name) {
        return Err(format!("`{}` can't be a file name in the plot style folder (no / \\ : < > \" | ? * or leading dot)", t.name));
    }
    let st = store();
    let file = file_name(&t.name);
    let text = t.to_readable_file_text()?;
    let old = held_by(&st, &t.name).filter(|f| *f != file);
    (st.write)(&file, &text)?;
    let result = match old {
        None => Ok(()),
        Some(old) => {
            let files = (st.list)().unwrap_or_default();
            if files.contains(&old) && files.contains(&file) {
                // Two files: the old one would still win the next read.
                (st.delete)(&old).map_err(|e| format!("{file} was written, but {old} still holds the old `{}`: {e}", t.name))
            } else {
                // One file under two spellings (a disk that ignores case): the write went to the
                // old file. Remove it and write again, so the file takes the new spelling; if
                // that fails, put the table back under the old one.
                (st.delete)(&old).and_then(|()| match (st.write)(&file, &text) {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        let _ = (st.write)(&old, &text);
                        Err(e)
                    }
                })
            }
        }
    };
    reload();
    result
}

/// Remove table `name` from the folder and read it again.
pub fn delete(name: &str) -> std::result::Result<(), String> {
    let st = store();
    let found = held_by(&st, name.trim()).ok_or_else(|| format!("the plot style folder has no table `{name}`"))?;
    let result = (st.delete)(&found);
    reload();
    result
}
