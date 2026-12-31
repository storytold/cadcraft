//! Drawing templates: NEW / QNEW from a template file (`.dwt`, which is DWG content, or a `.dxf`),
//! and the default template QNEW uses (the QNEWTEMPLATE setting).
//!
//! A new drawing from a template is the template's content (layers, styles, layouts, objects…)
//! as an untitled drawing: saving asks for a name, so the template file is never overwritten by
//! accident. The templates that come with CADCraft ([`BUILT_IN`]) have no file: their name stands where
//! a path would. All others are the user's files: those in the templates folder (TEMPLATEPATH) are listed.

use cadcraft_doc::Drawing;
use serde_json::{Value, json};

use super::{CommandSpec, Result, Session, always, bad, io, str_param};

/// A template that comes with CADCraft.
struct BuiltIn {
    name: &'static str,
    /// What a drawing made from it has, in a few words.
    about: &'static str,
    /// Its units, as in MEASUREINIT.
    metric: bool,
}

const BUILT_IN: &[BuiltIn] = &[
    BuiltIn { name: "Imperial", about: "Inches, with imperial scales", metric: false },
    BuiltIn { name: "Metric", about: "Millimetres, with ISO dimensions and metric scales", metric: true },
];

/// The most files listed from the templates folder.
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILES: usize = 200;

/// The built-in template called `name`, in any letter case.
fn built_in(name: &str) -> Option<&'static BuiltIn> {
    BUILT_IN.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

/// The template a bare NEW starts from: the name of a built-in one, or a file's path. Without
/// QNEWTEMPLATE it is the built-in one with the units of MEASUREINIT.
fn default_template(s: &crate::Settings) -> String {
    let named = built_in(&s.qnewtemplate).or_else(|| BUILT_IN.iter().find(|t| s.qnewtemplate.is_empty() && t.metric == s.measureinit));
    named.map_or_else(|| s.qnewtemplate.clone(), |t| t.name.to_string())
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("template.list", "List Drawing Templates", run_list)
            .params("{} → {templates: [{name, about?, path?, default}], default, folder, warning?}: those that come with CADCraft, then the .dwt and .dxf files in the templates folder (TEMPLATEPATH)")
            .enabled(always)
            .noundo(),
        CommandSpec::new("template.default", "Set Default Template", run_default)
            .params("{template: the name of a built-in template, or path to a .dwt/.dxf} → as template.list")
            .enabled(always)
            .noundo(),
    ]
}

/// The templates folder: TEMPLATEPATH, else `templates` in the settings folder. `None` on the web and
/// without a settings folder.
#[cfg(not(target_arch = "wasm32"))]
fn folder(s: &crate::Settings) -> Option<std::path::PathBuf> {
    if s.templatepath.is_empty() { crate::settings_dir::current().map(|d| d.join("templates")) } else { Some(s.templatepath.clone().into()) }
}

/// The templates in the folder by name, the folder, and the first problem met: what can't be read is
/// left out of the list. A folder that isn't there yet is empty, unless the user named it.
#[cfg(not(target_arch = "wasm32"))]
fn files(s: &crate::Settings) -> (Vec<String>, Option<String>, std::result::Result<(), String>) {
    let Some(dir) = folder(s) else { return (Vec::new(), None, Ok(())) };
    let shown = Some(dir.display().to_string());
    if let Err(e) = crate::file_access::check_read(&dir) {
        return (Vec::new(), shown, Err(e));
    }
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && s.templatepath.is_empty() => return (Vec::new(), shown, Ok(())),
        Err(e) => return (Vec::new(), shown, Err(format!("{}: {e}", dir.display()))),
    };
    let (mut found, mut problem) = (Vec::new(), Ok(()));
    for entry in entries {
        match entry.map_err(|e| format!("{}: {e}", dir.display())).and_then(|e| template_at(&e.path())) {
            Ok(path) => found.extend(path),
            Err(e) => problem = problem.and(Err(e)),
        }
    }
    found.sort_by_key(|p| p.to_lowercase());
    found.truncate(MAX_FILES);
    (found, shown, problem)
}

#[cfg(target_arch = "wasm32")]
fn files(_: &crate::Settings) -> (Vec<String>, Option<String>, std::result::Result<(), String>) {
    (Vec::new(), None, Ok(()))
}

/// `path` as text when it is a drawing template: a file named `.dwt` or `.dxf`, and not hidden. A link
/// is followed only where the automation roots allow reading what it leads to.
#[cfg(not(target_arch = "wasm32"))]
fn template_at(path: &std::path::Path) -> std::result::Result<Option<String>, String> {
    let hidden = path.file_name().is_none_or(|n| n.to_string_lossy().starts_with('.'));
    let ending = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dwt") || e.eq_ignore_ascii_case("dxf"));
    if hidden || !ending {
        return Ok(None);
    }
    crate::file_access::check_read(path)?;
    let file = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.is_file();
    Ok(path.to_str().filter(|_| file).map(str::to_string))
}

/// Whether two paths are spelled the same, as the system compares file names.
fn same_path(a: &str, b: &str) -> bool {
    let key = |p: &str| if cfg!(windows) { p.replace('/', "\\").to_lowercase() } else { p.to_string() };
    key(a) == key(b)
}

/// The templates there are and which one is the default, as `template.list` gives them.
pub fn templates(s: &crate::Settings) -> Value {
    let default = default_template(s);
    let mut templates: Vec<Value> = BUILT_IN.iter().map(|t| json!({ "name": t.name, "about": t.about, "default": t.name == default })).collect();
    let (mut found, folder, read) = files(s);
    // A default kept elsewhere is listed too, first.
    if built_in(&default).is_none() && !found.iter().any(|f| same_path(f, &default)) {
        found.insert(0, default.clone());
    }
    for path in &found {
        templates.push(json!({ "name": super::file_name(path), "path": path, "default": same_path(path, &default) }));
    }
    let mut list = json!({ "templates": templates, "default": default, "folder": folder });
    if let Err(e) = read {
        list["warning"] = json!(e);
    }
    list
}

fn run_list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(templates(&s.settings))
}

/// A built-in template is kept as the units it stands for, so that MEASUREINIT and the units in
/// Options always say the same as the default template.
fn run_default(s: &mut Session, p: &Value) -> Result<Value> {
    let given = clean_template(str_param(p, "template").unwrap_or_default());
    if given.is_empty() {
        return Err(bad("template.default", "`template` is required: the name of a built-in template or a file path"));
    }
    if let Some(t) = built_in(&given) {
        s.settings.measureinit = t.metric;
        s.settings.qnewtemplate = String::new();
    } else {
        s.settings.qnewtemplate = given;
    }
    Ok(templates(&s.settings))
}

/// A QNEWTEMPLATE or TEMPLATEPATH value as the setting keeps it: "" or "." clears it. The file is read when a
/// drawing is made from it.
pub fn clean_template(path: &str) -> String {
    let p = path.trim();
    if p == "." { String::new() } else { p.to_string() }
}

/// The template a NEW call starts from: `template` ("" or "." for none), else the default one
/// unless `metric` asks for a blank drawing in given units.
fn template_for(s: &Session, p: &Value) -> Result<Option<String>> {
    match p.get("template") {
        Some(Value::String(t)) => Ok(Some(t.trim().to_string()).filter(|t| !t.is_empty() && t != ".")),
        Some(Value::Null) | None if p.get("metric").is_some_and(|m| !m.is_null()) => Ok(None),
        // The web build cannot read a path, and its saved profile may name one (a profile made on
        // the desktop, or QNEWTEMPLATE set there): a bare NEW stays a blank drawing there.
        Some(Value::Null) | None if cfg!(target_arch = "wasm32") && built_in(&default_template(&s.settings)).is_none() => Ok(None),
        Some(Value::Null) | None => Ok(Some(default_template(&s.settings))),
        Some(_) => Err(bad("new", "`template` must be a file path or the name of a built-in template")),
    }
}

/// NEW from a template, or `None` when the call names none (a blank drawing then).
pub(super) fn run_new(s: &mut Session, p: &Value) -> Result<Option<Value>> {
    let Some(path) = template_for(s, p)? else { return Ok(None) };
    if let Some(t) = built_in(&path) {
        let i = s.new_drawing(t.metric);
        return Ok(Some(json!({ "index": i, "title": s.docs.get(i).map(|d| d.title.clone()), "template": t.name })));
    }
    let d = read_template(&path)?;
    s.untitled_counter = s.untitled_counter.saturating_add(1);
    let title = format!("Drawing{}", s.untitled_counter);
    let i = s.open_with_view_policy(d, &title, None, false);
    if let Some(st) = s.docs.get_mut(i) {
        if st.doc.extents(&cadcraft_doc::Space::Model).is_empty() {
            show_limits(st);
        } else if st.open_model_view == crate::doc_state::OpenModelView::Fit {
            // A template without an authored view used the last drawing's canvas size.
            st.first_frame_fits.push(cadcraft_doc::Space::Model);
        }
    }
    Ok(Some(json!({ "index": i, "title": title, "template": path })))
}

/// An empty template shows its drawing limits.
fn show_limits(st: &mut crate::DocState) {
    if let (Some(lo), Some(hi)) = (st.doc.header.point("LIMMIN"), st.doc.header.point("LIMMAX"))
        && lo.x.is_finite()
        && lo.y.is_finite()
        && hi.x.is_finite()
        && hi.y.is_finite()
        && hi.x > lo.x
        && hi.y > lo.y
    {
        let center = cadcraft_geom::Vec2::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        // The Model tab's view, whichever tab the template opened on.
        let twist = st.model_view().twist;
        st.set_model_view_quiet(crate::View { center, height: (hi.y - lo.y).max(1e-6), twist });
    }
}

/// Read a template drawing through the io hooks (DWG content for `.dwt`, or DXF).
fn read_template(path: &str) -> Result<Drawing> {
    let hooks = io().ok_or_else(|| bad("new", "file formats are not available in this build"))?;
    let bytes = read_bytes(path)?;
    (hooks.read)(&bytes, path).map_err(|e| bad("new", format!("template {path}: {e}")))
}

#[cfg(not(target_arch = "wasm32"))]
/// The bytes of the template at `path`, once the automation roots allow reading it.
fn read_bytes(path: &str) -> Result<Vec<u8>> {
    crate::file_access::check_read(path).map_err(|e| bad("new", e))?;
    crate::capped_read::read_capped(std::path::Path::new(path), super::MAX_DRAWING_BYTES).map_err(|e| bad("new", format!("template {path}: {e}")))
}

/// The bytes of the template at `path`, held to the automation roots.
#[cfg(target_arch = "wasm32")]
fn read_bytes(path: &str) -> Result<Vec<u8>> {
    Err(bad("new", format!("template {path}: paths are not available on the web")))
}
