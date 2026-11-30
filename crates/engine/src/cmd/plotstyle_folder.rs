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
                Ok(rd
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| n.ends_with(FILE_EXT) && !n.starts_with('.'))
                    .take(MAX_FILES)
                    .collect())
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
    match (st.list)() {
        Ok(mut files) => {
            files.sort();
            for f in files.iter().take(MAX_FILES) {
                match (st.read)(f).and_then(|text| table_from_file(f, &text)) {
                    Ok(t) if tables.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) => {
                        warn.push(format!("{f}: another file already holds `{}`", t.name));
                    }
                    Ok(t) => tables.push(t),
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

/// Write `t` to the folder (replacing the file that holds a table of the same name) and read the
/// folder again.
pub fn write(t: &PlotStyleTable) -> std::result::Result<(), String> {
    if !valid_table_name(&t.name) {
        return Err(format!("`{}` can't be a file name in the plot style folder (no / \\ : < > \" | ? * or leading dot)", t.name));
    }
    let st = store();
    let file = file_name(&t.name);
    // A file that holds the table under another case of its name is replaced, not doubled.
    let old = (st.list)().unwrap_or_default().into_iter().find(|f| f.eq_ignore_ascii_case(&file) && *f != file);
    (st.write)(&file, &t.to_file_text())?;
    if let Some(old) = old {
        let _ = (st.delete)(&old);
    }
    reload();
    Ok(())
}

/// Remove table `name` from the folder and read it again.
pub fn delete(name: &str) -> std::result::Result<(), String> {
    let st = store();
    let file = file_name(name.trim());
    let found =
        (st.list)()?.into_iter().find(|f| f.eq_ignore_ascii_case(&file)).ok_or_else(|| format!("the plot style folder has no table `{name}`"))?;
    (st.delete)(&found)?;
    reload();
    Ok(())
}
