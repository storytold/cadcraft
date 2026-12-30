//! Drawing templates: NEW / QNEW from a template file (`.dwt`, which is DWG content, or a `.dxf`),
//! and the default template QNEW uses (the QNEWTEMPLATE setting).
//!
//! A new drawing from a template is the template's content (layers, styles, layouts, objects…)
//! as an untitled drawing: saving asks for a name, so the template file is never overwritten by
//! accident. CADCraft ships no template; templates are the user's files.

use cadcraft_doc::Drawing;
use serde_json::{Value, json};

use super::{Result, Session, bad, io};

/// A QNEWTEMPLATE value as the setting keeps it: "" or "." clears it. The file is read when a
/// drawing is made from it.
pub fn clean_template(path: &str) -> String {
    let p = path.trim();
    if p == "." { String::new() } else { p.to_string() }
}

/// The template a NEW call starts from: `template` ("" or "." for none), else the QNEWTEMPLATE
/// setting unless `metric` asks for a blank drawing in given units.
fn template_for(s: &Session, p: &Value) -> Result<Option<String>> {
    match p.get("template") {
        Some(Value::String(t)) => Ok(Some(t.trim().to_string()).filter(|t| !t.is_empty() && t != ".")),
        Some(Value::Null) | None if p.get("metric").is_some_and(|m| !m.is_null()) => Ok(None),
        // The web build cannot read a path, and its saved profile may name one (a profile made on
        // the desktop, or QNEWTEMPLATE set there): a bare NEW stays a blank drawing there.
        Some(Value::Null) | None if cfg!(target_arch = "wasm32") => Ok(None),
        Some(Value::Null) | None => Ok(Some(s.settings.qnewtemplate.clone()).filter(|t| !t.is_empty())),
        Some(_) => Err(bad("new", "`template` must be a file path")),
    }
}

/// NEW from a template, or `None` when the call names none (a blank drawing then).
pub(super) fn run_new(s: &mut Session, p: &Value) -> Result<Option<Value>> {
    let Some(path) = template_for(s, p)? else { return Ok(None) };
    // The template may be the file being written.
    s.finish_save();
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
