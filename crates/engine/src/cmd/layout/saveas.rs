//! LAYOUT SAveas: a layout written to a drawing template file (`.dwt`, or a `.dwg` or `.dxf`).
//!
//! The template holds the layout's page setup and paper space objects, viewports included, and
//! no model space objects and no other layout. Named objects the layout does not use (blocks,
//! layers, linetypes, text, dimension, multileader, multiline and table styles, empty groups)
//! are left out, as PURGE All removes them; layers the layout's viewports freeze or recolor stay.
//! The open drawing is not changed.

use std::collections::BTreeSet;

use cadcraft_doc::{Common, Drawing, Entity, EntityKind, EntityStore, Point};
use cadcraft_geom::Vec3;
use serde_json::{Value, json};

use super::super::file::{check_save_refedit, drops_unknown, dwg_notes, io, lost_writing, own_version, report_dwg_notes, report_lost};
use super::super::{bad, str_param};
use super::layout_name;
use super::prompts::current_layout;
use crate::{Result, Session};

/// File types a layout template is written as; a path without an extension gets `.dwt`.
const TEMPLATE_TYPES: [&str; 3] = ["dwt", "dwg", "dxf"];

/// The most PURGE All passes run on a template; they stop at the first pass that purges nothing.
const MAX_PURGE_PASSES: usize = 64;

/// The file a SAveas typed at the command line suggests: `<layout>.dwt` beside the drawing.
pub(super) fn default_path(s: &Session, layout: &str) -> String {
    beside_drawing(s, layout, "dwt")
}

/// A free path for `<name>.<ext>` beside the drawing, `name` made safe as a file name.
pub(super) fn beside_drawing(s: &Session, name: &str, ext: &str) -> String {
    // A layout name from a file may hold path separators or `..`; the suggestion is one file name
    // beside the drawing, so those become `_`.
    let name: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).collect();
    // Windows reserves device names (`CON`, `NUL`, `COM1`...) with any extension, so prefix them.
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && base.ends_with(|c: char| ('1'..='9').contains(&c)));
    let file = if reserved { format!("_{name}.{ext}") } else { format!("{name}.{ext}") };
    let candidate = match s.try_state().and_then(|st| st.path.clone()) {
        Some(p) => std::path::Path::new(&p).with_file_name(&file),
        None => std::path::PathBuf::from(file),
    };
    if !candidate.exists() {
        return candidate.to_string_lossy().into_owned();
    }
    let stem = candidate.file_stem().and_then(|s| s.to_str()).unwrap_or("layout");
    let extension = candidate.extension().and_then(|e| e.to_str()).unwrap_or(ext);
    let parent = candidate.parent().unwrap_or_else(|| std::path::Path::new(""));
    // The suffix range never ends in practice; the fallback only keeps the code panic-free.
    let alternative = (2u64..)
        .map(|suffix| parent.join(format!("{stem}-{suffix}.{extension}")))
        .find(|alternative| !alternative.exists())
        .unwrap_or(candidate.clone());
    alternative.to_string_lossy().into_owned()
}

/// `path` with `.dwt` added when it has no extension; an error for any other file type.
fn template_path(path: &str) -> Result<String> {
    let path = path.trim();
    if path.is_empty() {
        return Err(bad("layout.saveas", "`path` is empty"));
    }
    match std::path::Path::new(path).extension() {
        None => Ok(format!("{path}.dwt")),
        Some(e) if TEMPLATE_TYPES.iter().any(|t| e.eq_ignore_ascii_case(t)) => Ok(path.to_string()),
        Some(_) => Err(bad("layout.saveas", "a layout template is saved as a .dwt, .dwg or .dxf file")),
    }
}

/// The drawing a template of `layouts` holds: `d` with those layouts alone, an empty model space,
/// and without the named objects nothing left in it uses.
pub(super) fn template_of(d: &Drawing, layouts: &[String]) -> Result<Drawing> {
    // A drawing of its own: the handles it takes below must not move the open drawing's floor.
    let mut t = d.clone();
    t.detach_floor();
    // Another drawing, as WBLOCK's: its records get new handles.
    std::sync::Arc::make_mut(&mut t.foreign).keep_handles = false;
    t.blocks.remove(crate::blockedit::OUTSIDE);
    t.layouts.retain(|l| layouts.contains(&l.name));
    t.active_layout = layouts.first().cloned();
    // As before $TILEMODE was written, the template opens on Model, not on the tab the drawing was saved on.
    t.header.set_i64("TILEMODE", 1);
    t.model = EntityStore::new();
    t.hidden_objects.clear();
    let gone: Vec<u32> = t.constraints.iter().filter(|c| c.refs.iter().any(|r| t.entity(r.handle).is_none())).map(|c| c.id).collect();
    t.constraints.retain(|c| !gone.contains(&c.id));
    // Layers the layout's viewports freeze or recolor stay, with those settings. PURGE counts
    // only objects, so each such layer gets a point in model space while PURGE runs.
    let named: BTreeSet<String> = t
        .layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some(v.frozen_layers.iter().cloned().chain(v.layer_colors.iter().map(|(n, _)| n.clone())).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect();
    for layer in named {
        let handle = t.new_handle();
        t.model.push(Entity { handle, common: Common { layer, ..Common::default() }, kind: EntityKind::Point(Point { p: Vec3::ZERO, angle: 0.0 }) });
    }
    // PURGE runs on a session of its own, so the open drawing keeps everything.
    let mut scratch = Session::empty();
    scratch.open_drawing(t, "template", None);
    for _ in 0..MAX_PURGE_PASSES {
        let r = super::super::blocks::purge::run(&mut scratch, &json!({ "type": "all" }))?;
        let purged = r.get("purged").and_then(Value::as_object).is_some_and(|o| o.values().any(|v| v.as_array().is_some_and(|a| !a.is_empty())));
        if !purged {
            break;
        }
    }
    let st = scratch.docs.pop().ok_or_else(|| bad("layout.saveas", "the template could not be made"))?;
    let mut t = std::sync::Arc::unwrap_or_clone(st.doc);
    t.model = EntityStore::new();
    Ok(t)
}

/// `layout.saveas {name?, path}`: write a layout as a drawing template.
pub(super) fn run_saveas(s: &mut Session, p: &Value) -> Result<Value> {
    let path = template_path(str_param(p, "path").ok_or_else(|| bad("layout.saveas", "`path` is required"))?)?;
    check_save_refedit(s.state()?, true).map_err(|why| bad("layout.saveas", why))?;
    let name = match str_param(p, "name") {
        Some(n) => n.to_string(),
        None => current_layout(s).ok_or_else(|| bad("layout.saveas", "the drawing has no layout"))?,
    };
    // A file is the drawing outside the Block Editor.
    let d = s.state()?.drawing();
    let name = layout_name("layout.saveas", d, &name)?;
    let t = template_of(d, std::slice::from_ref(&name))?;
    let hooks = io().ok_or_else(|| bad("layout.saveas", "file formats are not available in this build"))?;
    let bytes = (hooks.write)(&t, &path).map_err(|e| bad("layout.saveas", e))?;
    let folder = super::super::file::new_folder(&path);
    store("layout.saveas", &path, &bytes, true)?;
    let mut r = json!({ "name": name, "path": path, "bytes": bytes.len() });
    super::super::file::report_new_folder(s, &mut r, folder);
    let version = own_version(&t, &path);
    report_lost(s, &mut r, &path, version, &lost_writing(&t, &path, version));
    if drops_unknown(&path) {
        report_dwg_notes(s, &mut r, dwg_notes(&t, version));
    }
    Ok(r)
}

/// Write the file: natively to `path` through a temporary file; on the web as a download. Without
/// `replace` a file that is there by then stays, and the write fails.
pub(super) fn store(cmd: &str, path: &str, bytes: &[u8], replace: bool) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
        let file = std::path::Path::new(path);
        if !replace {
            return crate::atomic_write::write_new_making_folders(file, bytes).map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => taken(cmd, path),
                _ => bad(cmd, format!("{path}: {e}")),
            });
        }
        // Exclusively create a fresh temporary file and rename it into place so a planted
        // `<path>.cadcraft-tmp` symlink cannot redirect the write (CWE-59).
        crate::atomic_write::write_atomic_making_folders(file, bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = replace;
        super::super::exchange::deliver_file(cmd, path, bytes, super::super::file::deliver())
    }
}

/// Why a file is not written where there is one.
pub(super) fn taken(cmd: &str, path: &str) -> crate::EngineError {
    bad(cmd, format!("{path} already exists: pass overwrite: true to replace it"))
}

#[cfg(test)]
mod default_path_tests {
    use super::*;

    /// A layout name with separators suggests a file beside the drawing, not a path elsewhere.
    #[test]
    fn layout_name_is_one_file_name() {
        let s = Session::empty();
        for name in ["../../etc/x", "a/b", "a\\b", "C:x"] {
            let p = default_path(&s, name);
            assert!(!p.contains('/') && !p.contains('\\') && !p.contains(':'), "{p}");
            assert!(p.ends_with(".dwt"));
        }
        assert_eq!(default_path(&s, "Layout1"), "Layout1.dwt");
    }

    /// Windows device names are prefixed so the suggestion is never a device.
    #[test]
    fn reserved_device_names_are_prefixed() {
        let s = Session::empty();
        for name in ["CON", "nul", "Com1", "LPT9", "aux.x"] {
            assert_eq!(default_path(&s, name), format!("_{name}.dwt"));
        }
        for name in ["COM0", "CONSOLE", "COM10"] {
            assert_eq!(default_path(&s, name), format!("{name}.dwt"));
        }
    }
}

#[cfg(test)]
mod template_tests {
    use super::*;
    use cadcraft_doc::{Space, Viewport};
    use cadcraft_geom::Vec2;

    /// The template is a drawing of its own: the handles it takes for the layers a viewport
    /// freezes leave the open drawing's next handle where it was (#4010).
    #[test]
    fn a_template_takes_no_handle_from_the_open_drawing() {
        let mut d = Drawing::new_imperial();
        let viewport = Viewport {
            center: Vec3::new(100.0, 50.0, 0.0),
            width: 20.0,
            height: 20.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: vec!["0".into()],
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        };
        d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(viewport)).unwrap();
        let next = d.next_handle();
        template_of(&d, &["Layout1".to_string()]).unwrap();
        assert_eq!(d.next_handle(), next);
    }
}
