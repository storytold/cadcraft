//! Plot styles: PLOTSTYLE (an object's or the current named plot style) and STYLESMANAGER (the
//! plot style tables: list, view, create, edit, rename, delete, load and save in our own file
//! format).
//!
//! A table lives in the user's plot style folder ([`super::super::plotstyle_folder`]), which
//! every drawing can use, or in the drawing (`Drawing::plot_style_tables`, saved with it). The
//! drawing's table wins over a folder's of the same name, and both over a built-in one. A page
//! setup (a layout's or Model's) or a plot that uses a folder table takes a copy of it into the
//! drawing, which from then on plots with its copy whatever happens to the file. Editing a
//! built-in table stores an edited copy in the drawing.
//!
//! Changes to the folder's files are written at once: UNDO takes back the drawing's copy, not the
//! file.

use cadcraft_doc::{Drawing, PlotStyle, PlotStyleKind, PlotStyleTable};
use serde_json::{Value, json};

use super::super::targets;
use super::{CommandSpec, Result, Session, bad, str_param};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("plotstyle", "Plot Style...", run_plotstyle)
            .menu(&["Format", "Plot Style..."])
            .params(
                "{name?: \"ByLayer\"|\"ByBlock\"|style name, handles?|handle? (default: the selection; nothing selected sets the current plot style for new objects, CPLOTSTYLE)} (no name: reports the current style and the named styles)",
            ),
        CommandSpec::new("stylesmanager", "Plot Style Manager...", run_stylesmanager)
            .menu(&["File", "Plot Styles..."])
            .params(
                "{action?: list (default)|get|new|set|rename|delete|load|save|reload, name?: table (\"x.ctb\"/\"x.stb\"), where?: folder|drawing (new, load: default drawing; get, set, rename, delete: default the drawing's table, else the folder's), kind?: colorDependent|named (new), from?: table to copy (new), fromWhere?: folder|drawing (new: where `from` is; default the drawing's table, else the folder's, else built-in), freeInDrawing?: bool (new and rename in the folder: also refuse a name the drawing holds), description?, style?: {name, color?: \"#rrggbb\"|null, grayscale?, screening?: 0-100, linetype?: name|null, lineweight?: mm|null, end?, join?, fill?, description?} (set), removeStyle?: name (set, named tables), to?: new name (rename), path? (load/save; save without one returns `text`), text? (load)} (folder tables are files in the settings folder's `plotstyles` folder; list reports it in `folder`)",
            ),
    ]
}

// ---------- PLOTSTYLE ----------

/// The style names an object can be given: those of the named tables the layouts use, else of
/// every named table the drawing can use.
fn named_styles(d: &Drawing) -> Vec<String> {
    let mut used: Vec<PlotStyleTable> =
        d.layouts.iter().filter_map(|l| cadcraft_doc::plot_style_table(d, &l.page.plot_style_table)).filter(|t| !t.is_color_dependent()).collect();
    if used.is_empty() {
        used = cadcraft_doc::plot_style_table_names(d)
            .iter()
            .filter_map(|n| cadcraft_doc::plot_style_table(d, n))
            .filter(|t| !t.is_color_dependent())
            .collect();
    }
    let mut out: Vec<String> = Vec::new();
    for s in used.iter().flat_map(|t| t.styles.iter()) {
        if !out.iter().any(|n| n.eq_ignore_ascii_case(&s.name)) {
            out.push(s.name.clone());
        }
    }
    out
}

/// A plot style property value: `ByLayer`, `ByBlock` or a style name (at most 255 characters).
fn style_value(cmd: &str, v: &str) -> Result<String> {
    let v = v.trim();
    if v.is_empty() {
        return Err(bad(cmd, "the plot style name is empty"));
    }
    Ok(if v.eq_ignore_ascii_case("bylayer") {
        "ByLayer".into()
    } else if v.eq_ignore_ascii_case("byblock") {
        "ByBlock".into()
    } else {
        v.chars().take(255).collect()
    })
}

fn run_plotstyle(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plotstyle";
    let Some(name) = p.get("name") else {
        let d = s.doc()?;
        return Ok(json!({ "current": d.header.str("CPLOTSTYLE", "ByLayer"), "styles": named_styles(d) }));
    };
    let name = style_value(cmd, name.as_str().ok_or_else(|| bad(cmd, "`name` must be a plot style name"))?)?;
    let handles = targets(s, p)?;
    if handles.is_empty() {
        s.doc_mut()?.header.set_str("CPLOTSTYLE", &name);
        return Ok(json!({ "current": name }));
    }
    let mut changed = 0usize;
    for h in &handles {
        if super::super::curves::is_locked(s, *h) {
            continue;
        }
        let d = s.doc_mut()?;
        if d.entity(*h).is_none() {
            return Err(bad(cmd, format!("no object {}", h.hex())));
        }
        d.modify_entity(*h, |e| e.common.plot_style = name.clone())?;
        changed += 1;
    }
    Ok(json!({ "changed": changed, "plotStyle": name }))
}

// ---------- STYLESMANAGER ----------

fn in_drawing(d: &Drawing, name: &str) -> bool {
    d.plot_style_tables.iter().any(|x| x.name.eq_ignore_ascii_case(name.trim()))
}

fn in_folder(name: &str) -> bool {
    cadcraft_doc::plot_style_folder_table(name).is_some()
}

fn table_summary(d: &Drawing, t: &PlotStyleTable) -> Value {
    let drawing = in_drawing(d, &t.name);
    let folder = in_folder(&t.name);
    json!({
        "name": t.name,
        "description": t.description,
        "kind": if t.is_color_dependent() { "colorDependent" } else { "named" },
        "styles": t.styles.len(),
        "source": if drawing { "drawing" } else if folder { "folder" } else { "builtin" },
        "inFolder": folder,
        "inDrawing": drawing,
        "builtin": PlotStyleTable::builtin(&t.name).is_some() && !drawing && !folder,
    })
}

/// Where a table goes or comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Where {
    Folder,
    Drawing,
}

fn where_param(cmd: &str, p: &Value) -> Result<Option<Where>> {
    place_param(cmd, p, "where")
}

/// A place parameter (`where`, or `fromWhere` for `new`'s `from`): folder or drawing.
fn place_param(cmd: &str, p: &Value, key: &str) -> Result<Option<Where>> {
    match str_param(p, key).map(str::to_ascii_lowercase).as_deref() {
        None => Ok(None),
        Some("folder") => Ok(Some(Where::Folder)),
        Some("drawing") => Ok(Some(Where::Drawing)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be folder or drawing"))),
    }
}

/// `name` with the ending a table of `t`'s kind needs (added when it has none), at most 255
/// characters with it: the length every action that looks a table up reads (`table_name`).
fn with_ending(cmd: &str, t: &PlotStyleTable, name: &str) -> Result<String> {
    let ext = if t.is_color_dependent() { ".ctb" } else { ".stb" };
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(ext) && (lower.ends_with(".ctb") || lower.ends_with(".stb")) {
        return Err(bad(cmd, format!("a {} table's name ends in {ext}", if ext == ".ctb" { "colour-dependent" } else { "named" })));
    }
    let full = if lower.ends_with(ext) { name.to_string() } else { format!("{name}{ext}") };
    if full.chars().count() > 255 {
        return Err(bad(cmd, "a plot style table's name is at most 255 characters, with its ending"));
    }
    Ok(full)
}

/// `freeInDrawing`: a folder table made or renamed for use at once can't take a name the drawing
/// holds, since the drawing's table of that name would be the one used.
fn free_in_drawing(cmd: &str, p: &Value, d: &Drawing, name: &str) -> Result<()> {
    if p.get("freeInDrawing").and_then(Value::as_bool) == Some(true) && in_drawing(d, name) {
        return Err(bad(cmd, format!("this drawing already has a plot style table `{name}`, which it would use instead")));
    }
    Ok(())
}

/// Write `t` to the plot style folder.
fn write_folder(cmd: &str, t: &PlotStyleTable) -> Result<()> {
    super::super::plotstyle_folder::write(t).map_err(|e| bad(cmd, e))
}

/// Copy the folder's table `name` into `d` when `d` has no table of that name: a layout that
/// chooses a folder table takes it into the drawing, and the drawing then plots with its copy
/// whatever later happens to the file. A table the drawing already has is left as it is.
/// Returns whether a copy was taken.
pub(super) fn keep_folder_copy(d: &mut Drawing, name: &str) -> bool {
    let name = name.trim();
    if !needs_folder_copy(d, name) {
        return false;
    }
    match cadcraft_doc::plot_style_folder_table(name) {
        Some(t) => {
            store(d, t);
            true
        }
        None => false,
    }
}

/// Whether the drawing lacks the folder table `name`, which `keep_folder_copy` would copy in.
fn needs_folder_copy(d: &Drawing, name: &str) -> bool {
    let name = name.trim();
    !cadcraft_doc::no_plot_style_table(name) && !in_drawing(d, name) && cadcraft_doc::plot_style_folder_table(name).is_some()
}

/// `name` as Model's page setup keeps it: empty for no table.
fn model_name(name: &str) -> String {
    let name: String = name.trim().chars().take(260).collect();
    if cadcraft_doc::no_plot_style_table(&name) { String::new() } else { name }
}

/// Whether Model's table is something other than `name` (as `model_name` keeps it).
fn model_differs(d: &Drawing, name: &str) -> bool {
    let current = d.model_page.as_ref().map(|p| p.plot_style_table.trim()).unwrap_or_default();
    !current.eq_ignore_ascii_case(name)
}

/// Whether choosing `name` would change `d`: Model's table (`model`), or a folder copy the
/// drawing lacks. Read first, as changing the drawing copies it and records an undo step.
pub(crate) fn table_choice_changes(d: &Drawing, name: &str, model: bool) -> bool {
    (model && model_differs(d, &model_name(name))) || needs_folder_copy(d, name)
}

/// Remember `name` as Model's plot style table. A drawing without a saved Model page setup gets
/// the default one (ISO A4 in a metric drawing, ANSI A otherwise) with this table; `"None"` or an
/// empty name clears it. A folder table is copied into the drawing. Returns whether anything changed.
pub(crate) fn set_model_table(d: &mut Drawing, name: &str) -> bool {
    let name = model_name(name);
    let changed = model_differs(d, &name);
    if changed {
        if d.model_page.is_none() {
            let page = cadcraft_render::paper::default_model_page(d);
            d.model_page = Some(page);
        }
        if let Some(page) = d.model_page.as_mut() {
            page.plot_style_table = name.clone();
        }
    }
    keep_folder_copy(d, &name) || changed
}

/// Copy into `d` every folder table its page setups (each layout's and Model's) use that it
/// doesn't have yet, so a saved drawing carries all its plot style tables (like the built-in
/// ones, it then plots the same on a computer without the files). Returns whether anything was
/// copied.
pub(crate) fn keep_used_folder_copies(d: &mut Drawing) -> bool {
    let used: Vec<String> = d.layouts.iter().map(|l| &l.page).chain(d.model_page.as_ref()).map(|page| page.plot_style_table.clone()).collect();
    let mut copied = false;
    for name in used {
        copied |= keep_folder_copy(d, &name);
    }
    copied
}

/// Which table `name` an action works on: `where` when given, else the drawing's (the one its
/// layouts plot with), else the folder's. `None` for a table in neither (a built-in one).
fn place_of(cmd: &str, s: &Session, p: &Value, name: &str) -> Result<Option<Where>> {
    Ok(match where_param(cmd, p)? {
        Some(w) => Some(w),
        None if in_drawing(s.doc()?, name) => Some(Where::Drawing),
        None if in_folder(name) => Some(Where::Folder),
        None => None,
    })
}

/// Table `name` from `place`, or as the drawing sees it when `place` is `None`.
fn table_at(cmd: &str, d: &Drawing, name: &str, place: Option<Where>) -> Result<PlotStyleTable> {
    let found = match place {
        Some(Where::Drawing) => d.plot_style_tables.iter().find(|t| t.name.eq_ignore_ascii_case(name.trim())).cloned(),
        Some(Where::Folder) => cadcraft_doc::plot_style_folder_table(name.trim()),
        None => cadcraft_doc::plot_style_table(d, name),
    };
    let here = match place {
        Some(Where::Drawing) => " in the drawing",
        Some(Where::Folder) => " in the plot style folder",
        None => "",
    };
    found.ok_or_else(|| bad(cmd, format!("no plot style table `{name}`{here}")))
}

fn table_name(cmd: &str, p: &Value) -> Result<String> {
    let n = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` (the table) is required"))?;
    Ok(n.chars().take(255).collect())
}

/// Store `t` in the drawing, replacing a table of the same name.
fn store(d: &mut Drawing, t: PlotStyleTable) {
    match d.plot_style_tables.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&t.name)) {
        Some(x) => *x = t,
        None => d.plot_style_tables.push(t),
    }
}

/// Apply the fields present in `v` to style `st`.
fn edit_style(cmd: &str, st: &mut PlotStyle, v: &Value) -> Result<()> {
    let opt_str = |k: &str| -> Result<Option<Option<String>>> {
        match v.get(k) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(Value::String(s)) if s.trim().is_empty() || s.eq_ignore_ascii_case("object") => Ok(Some(None)),
            Some(Value::String(s)) => Ok(Some(Some(s.trim().chars().take(255).collect()))),
            Some(_) => Err(bad(cmd, format!("`{k}` must be a string or null"))),
        }
    };
    if let Some(c) = opt_str("color")? {
        st.color = match c {
            None => None,
            Some(h) => {
                Some(cadcraft_color::Rgb::parse_hex(h.trim_start_matches('#')).ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or null"))?)
            }
        };
    }
    if let Some(lt) = opt_str("linetype")? {
        st.linetype = lt;
    }
    if let Some(d) = opt_str("description")? {
        st.description = d.unwrap_or_default();
    }
    if let Some(g) = v.get("grayscale") {
        st.grayscale = g.as_bool().ok_or_else(|| bad(cmd, "`grayscale` must be true or false"))?;
    }
    if let Some(sc) = v.get("screening") {
        let n = sc.as_f64().filter(|n| n.is_finite() && (0.0..=100.0).contains(n)).ok_or_else(|| bad(cmd, "`screening` must be 0 to 100"))?;
        st.screening = n.round() as u8;
    }
    match v.get("lineweight") {
        None => {}
        Some(Value::Null) => st.lineweight = None,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("object") => st.lineweight = None,
        Some(w) => {
            let mm = w
                .as_f64()
                .filter(|n| n.is_finite() && (0.0..=2.11).contains(n))
                .ok_or_else(|| bad(cmd, "`lineweight` must be 0 to 2.11 mm or null"))?;
            st.lineweight = Some((mm * 100.0).round() as u16);
        }
    }
    fn field<T: serde::de::DeserializeOwned>(cmd: &str, v: &Value, k: &str, msg: &str) -> Result<Option<T>> {
        v.get(k).map(|x| serde_json::from_value(x.clone()).map_err(|_| bad(cmd, msg))).transpose()
    }
    if let Some(e) = field(cmd, v, "end", "`end` must be object, butt, square, round or diamond")? {
        st.end = e;
    }
    if let Some(j) = field(cmd, v, "join", "`join` must be object, miter, bevel, round or diamond")? {
        st.join = j;
    }
    if let Some(f) = field(
        cmd,
        v,
        "fill",
        "`fill` must be object, solid, checkerboard, crosshatch, diamonds, horizontalBars, slantLeft, slantRight, squareDots or verticalBars",
    )? {
        st.fill = f;
    }
    Ok(())
}

/// List, read, change, load and export plot style tables; any file is held to the automation roots.
fn run_stylesmanager(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "stylesmanager";
    let action = str_param(p, "action").unwrap_or("list").to_ascii_lowercase();
    match action.as_str() {
        "list" | "reload" => {
            if action == "reload" {
                super::super::plotstyle_folder::reload();
                for st in &mut s.docs {
                    st.revision += 1;
                }
            }
            let d = s.doc()?;
            let tables: Vec<Value> = cadcraft_doc::plot_style_table_names(d)
                .iter()
                .filter_map(|n| cadcraft_doc::plot_style_table(d, n))
                .map(|t| table_summary(d, &t))
                .collect();
            Ok(json!({
                "tables": tables,
                "folder": super::super::plotstyle_folder::location(),
                "warnings": super::super::plotstyle_folder::warnings(),
            }))
        }
        "get" => {
            let name = table_name(cmd, p)?;
            let place = where_param(cmd, p)?;
            let d = s.doc()?;
            let t = table_at(cmd, d, &name, place)?;
            let mut v = serde_json::to_value(&t).unwrap_or(Value::Null);
            if let (Some(o), Value::Object(sum)) = (v.as_object_mut(), table_summary(d, &t)) {
                o.insert("inDrawing".into(), sum.get("inDrawing").cloned().unwrap_or(Value::Null));
                o.insert("builtin".into(), sum.get("builtin").cloned().unwrap_or(Value::Null));
            }
            Ok(v)
        }
        "new" => {
            let mut name = table_name(cmd, p)?;
            let d = s.doc()?;
            let mut t = match str_param(p, "from") {
                // A name both the drawing and the folder hold: `fromWhere` says which to copy.
                Some(from) => table_at(cmd, d, from, place_param(cmd, p, "fromWhere")?)?,
                None => {
                    let named = match str_param(p, "kind").map(str::to_ascii_lowercase).as_deref() {
                        None if name.to_ascii_lowercase().ends_with(".stb") => true,
                        None | Some("colordependent" | "ctb") => false,
                        Some("named" | "stb") => true,
                        Some(_) => return Err(bad(cmd, "`kind` must be colorDependent or named")),
                    };
                    if named { PlotStyleTable::named("", "", Vec::new()) } else { PlotStyleTable::color_dependent("", "", |_| None) }
                }
            };
            name = with_ending(cmd, &t, &name)?;
            let place = where_param(cmd, p)?.unwrap_or(Where::Drawing);
            if place == Where::Folder {
                free_in_drawing(cmd, p, d, &name)?;
            }
            let taken = match place {
                Where::Folder => in_folder(&name),
                Where::Drawing => in_drawing(d, &name),
            };
            if taken {
                return Err(bad(cmd, format!("plot style table `{name}` already exists")));
            }
            t.name = name;
            if let Some(desc) = str_param(p, "description") {
                t.description = desc.chars().take(255).collect();
            }
            let t = t.sanitized();
            match place {
                Where::Folder => {
                    write_folder(cmd, &t)?;
                    s.touch();
                }
                Where::Drawing => store(s.doc_mut()?, t.clone()),
            }
            Ok(table_summary(s.doc()?, &t))
        }
        "set" => {
            let name = table_name(cmd, p)?;
            let place = place_of(cmd, s, p, &name)?;
            let mut t = table_at(cmd, s.doc()?, &name, place)?;
            if let Some(desc) = str_param(p, "description") {
                t.description = desc.chars().take(255).collect();
            }
            if let Some(rm) = str_param(p, "removeStyle") {
                if t.is_color_dependent() && PlotStyleTable::rgb_key(rm.trim()).is_none() {
                    return Err(bad(cmd, "indexed styles cannot be removed"));
                }
                if rm.trim().eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE) {
                    return Err(bad(cmd, "the Normal style can't be removed"));
                }
                let before = t.styles.len();
                t.styles.retain(|x| !x.name.eq_ignore_ascii_case(rm.trim()));
                if t.styles.len() == before {
                    return Err(bad(cmd, format!("`{name}` has no style `{rm}`")));
                }
            }
            let mut changed: Option<String> = None;
            let styles = match p.get("styles") {
                None => &[][..],
                Some(Value::Array(values)) => values.as_slice(),
                Some(_) => return Err(bad(cmd, "`styles` must be an array")),
            };
            for v in p.get("style").into_iter().chain(styles) {
                let sname = v.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
                let sname = sname.ok_or_else(|| bad(cmd, "`style.name` is required"))?;
                // The name as it is stored (at most 255 characters, as `sanitized` cuts it, and
                // without a space the cut leaves at the end, which `sanitized` trims), so a long
                // name finds the style it was stored as and the reply finds the edited style.
                let cut: String = sname.chars().take(255).collect();
                let sname = cut.trim_end();
                changed = Some(sname.to_string());
                let idx = match t.styles.iter().position(|x| x.name.eq_ignore_ascii_case(sname)) {
                    Some(i) => i,
                    None if t.kind == PlotStyleKind::Named => {
                        if t.styles.len() >= cadcraft_doc::MAX_NAMED_STYLES {
                            return Err(bad(cmd, "the table has too many styles"));
                        }
                        t.styles.push(PlotStyle::object(sname));
                        t.styles.len() - 1
                    }
                    None => {
                        let rgb = PlotStyleTable::rgb_key(sname).ok_or_else(|| bad(cmd, format!("`{name}` has no style `{sname}`")))?;
                        if t.styles.len() >= cadcraft_doc::CTB_STYLES + cadcraft_doc::MAX_NAMED_STYLES {
                            return Err(bad(cmd, "the table has too many true colours"));
                        }
                        t.styles.push(t.new_rgb_style(rgb));
                        t.styles.len() - 1
                    }
                };
                if let Some(st) = t.styles.get_mut(idx) {
                    edit_style(cmd, st, v)?;
                }
            }
            let t = t.sanitized();
            // Only what changed, not the table (a colour-dependent one has 255 styles): the table's
            // name, the description if given, the edited style and the removed style's name.
            let mut out = json!({ "name": t.name });
            if let Some(o) = out.as_object_mut() {
                if str_param(p, "description").is_some() {
                    o.insert("description".into(), json!(t.description));
                }
                let edited = changed.and_then(|n| t.styles.iter().find(|x| x.name.eq_ignore_ascii_case(&n)));
                if let Some(e) = edited.and_then(|x| serde_json::to_value(x).ok()) {
                    o.insert("style".into(), e);
                }
                if let Some(r) = str_param(p, "removeStyle") {
                    o.insert("removedStyle".into(), json!(r.trim()));
                }
            }
            // The folder's file is written, and the drawings that keep a copy of it keep their copy;
            // a built-in table edited keeps an edited copy in the drawing.
            if place == Some(Where::Folder) {
                write_folder(cmd, &t)?;
                s.touch();
            } else {
                store(s.doc_mut()?, t);
            }
            Ok(out)
        }
        "rename" => run_rename(s, p, cmd),
        "delete" => run_delete(s, p, cmd),
        "load" => {
            let text = match (str_param(p, "text"), str_param(p, "path")) {
                (Some(t), _) => t.to_string(),
                (None, Some(_path)) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        crate::file_access::check_read(_path).map_err(|e| bad(cmd, e))?;
                        let bytes = crate::capped_read::read_capped(std::path::Path::new(_path), cadcraft_doc::MAX_TABLE_FILE)
                            .map_err(|e| bad(cmd, format!("{_path}: {e}")))?;
                        String::from_utf8(bytes).map_err(|e| bad(cmd, format!("{_path}: {e}")))?
                    }
                    #[cfg(target_arch = "wasm32")]
                    return Err(bad(cmd, "files can't be read here: pass `text`"));
                }
                (None, None) => return Err(bad(cmd, "`path` or `text` is required")),
            };
            let mut t = PlotStyleTable::from_file_text(&text).map_err(|e| bad(cmd, e))?;
            if let Some(n) = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
                t.name = n.chars().take(255).collect();
            }
            if t.name.is_empty() {
                return Err(bad(cmd, "the table has no name: pass `name`"));
            }
            t.name = with_ending(cmd, &t, &t.name.clone())?;
            if p.get("confirmReplace") == Some(&Value::Bool(true)) && in_drawing(s.doc()?, &t.name) {
                return Ok(json!({"name":t.name,"replacement":t.to_readable_file_text().map_err(|e| bad(cmd, e))?}));
            }
            match where_param(cmd, p)?.unwrap_or(Where::Drawing) {
                Where::Folder => {
                    write_folder(cmd, &t)?;
                    s.touch();
                }
                Where::Drawing => store(s.doc_mut()?, t.clone()),
            }
            Ok(table_summary(s.doc()?, &t))
        }
        "save" => {
            let name = table_name(cmd, p)?;
            let table = if str_param(p, "where") == Some("builtin") {
                PlotStyleTable::builtin(&name).ok_or_else(|| bad(cmd, format!("no built-in table named {name}")))?
            } else {
                table_at(cmd, s.doc()?, &name, where_param(cmd, p)?)?
            };
            // A file the import would refuse as too large is not written (nor returned as `text`).
            let text = table.to_readable_file_text().map_err(|e| bad(cmd, e))?;
            match str_param(p, "path") {
                None => Ok(json!({ "name": name, "text": text })),
                Some(_path) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        crate::file_access::check_write(_path).map_err(|e| bad(cmd, e))?;
                        crate::atomic_write::write_atomic(std::path::Path::new(_path), text.as_bytes())
                            .map_err(|e| bad(cmd, format!("{_path}: {e}")))?;
                        Ok(json!({ "name": name, "path": _path, "bytes": text.len() }))
                    }
                    #[cfg(target_arch = "wasm32")]
                    Err(bad(cmd, "files can't be written here: leave out `path` to get `text`"))
                }
            }
        }
        other => Err(bad(cmd, format!("unknown action `{other}` (list, get, new, set, rename, delete, load, save, reload)"))),
    }
}

/// STYLESMANAGER rename: the folder's file, or the drawing's table and the layouts (and Model)
/// of this drawing that use it. Renaming the file leaves the drawings' copies as they are.
fn run_rename(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let name = table_name(cmd, p)?;
    let to = str_param(p, "to").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`to` (the new name) is required"))?;
    let Some(place) = place_of(cmd, s, p, &name)? else {
        return Err(bad(
            cmd,
            format!("no plot style table `{name}` in the folder or the drawing (built-in tables can't be renamed: copy one with `new` and `from`)"),
        ));
    };
    let mut t = table_at(cmd, s.doc()?, &name, Some(place))?;
    let old = t.name.clone();
    let to = with_ending(cmd, &t, to)?;
    let same = to.eq_ignore_ascii_case(&old);
    let taken = match place {
        Where::Folder => in_folder(&to),
        Where::Drawing => in_drawing(s.doc()?, &to),
    };
    if !same && taken {
        return Err(bad(cmd, format!("plot style table `{to}` already exists")));
    }
    if !same && place == Where::Folder {
        free_in_drawing(cmd, p, s.doc()?, &to)?;
    }
    t.name = to.clone();
    let mut layouts = 0usize;
    match place {
        Where::Folder => {
            write_folder(cmd, &t)?;
            if !same && let Err(e) = super::super::plotstyle_folder::delete(&old) {
                // Take the new file back, so the table isn't held twice and the rename can be tried again.
                let undone = super::super::plotstyle_folder::delete(&to);
                let left = if undone.is_ok() { "the table keeps its old name" } else { "both files now hold the table" };
                return Err(bad(cmd, format!("can't remove `{old}` from the plot style folder ({e}); {left}")));
            }
            s.touch();
        }
        Where::Drawing => {
            let d = s.doc_mut()?;
            for x in d.plot_style_tables.iter_mut().filter(|x| x.name.eq_ignore_ascii_case(&old)) {
                x.name = to.clone();
            }
            for l in d.layouts.iter_mut().filter(|l| l.page.plot_style_table.trim().eq_ignore_ascii_case(&old)) {
                l.page.plot_style_table = to.clone();
                layouts += 1;
            }
            if let Some(m) = d.model_page.as_mut().filter(|m| m.plot_style_table.trim().eq_ignore_ascii_case(&old)) {
                m.plot_style_table = to.clone();
            }
        }
    }
    Ok(json!({ "name": to, "renamed": old, "layouts": layouts, "where": if place == Where::Folder { "folder" } else { "drawing" } }))
}

/// STYLESMANAGER delete: the drawing's table or the folder's file.
fn run_delete(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let name = table_name(cmd, p)?;
    let place = match where_param(cmd, p)? {
        Some(w) => w,
        None if in_drawing(s.doc()?, &name) => Where::Drawing,
        None if in_folder(&name) => Where::Folder,
        None => {
            return Err(bad(cmd, format!("no plot style table `{name}` in the folder or the drawing (built-in tables can't be deleted)")));
        }
    };
    match place {
        Where::Folder => {
            super::super::plotstyle_folder::delete(&name).map_err(|e| bad(cmd, e))?;
            s.touch();
        }
        Where::Drawing => {
            let d = s.doc_mut()?;
            let before = d.plot_style_tables.len();
            d.plot_style_tables.retain(|t| !t.name.eq_ignore_ascii_case(&name));
            if d.plot_style_tables.len() == before {
                return Err(bad(cmd, format!("the drawing keeps no plot style table `{name}` (built-in tables can't be deleted)")));
            }
        }
    }
    Ok(json!({ "deleted": name, "where": if place == Where::Folder { "folder" } else { "drawing" } }))
}
