use super::args::Framing;
use super::error::Result;
use cadcraft_engine::doc::Space;
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::{Session, View};
use cadcraft_io::Format;
use cadcraft_io::svg::SvgBackground;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The process's output streams. A write to stdout that fails never stops the program: once
/// stdout has failed, later output is dropped and the work goes on, so the rest of `run` (later
/// `--cmd` results, `--save`, `--export`) still happens and `cadcraft-cli run … --save out.dxf |
/// head` keeps the drawing. A reader that stopped early (a closed pipe, `cadcraft-cli commands |
/// head`) is not an error, as in ripgrep; any other write error is reported once on stderr and
/// makes the exit status 1.
pub(crate) struct Streams<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    /// Set once a write to `out` has failed; later output is dropped.
    gone: bool,
    /// Set when `out` failed for a reason other than a closed reader.
    failed: bool,
}

impl<'a> Streams<'a> {
    pub(crate) fn new(out: &'a mut dyn Write, err: &'a mut dyn Write) -> Self {
        Streams { out, err, gone: false, failed: false }
    }

    /// Write a line to stdout.
    pub(crate) fn outln(&mut self, args: std::fmt::Arguments) {
        if !self.gone
            && let Err(e) = writeln!(self.out, "{args}")
        {
            self.out_failed(e);
        }
    }

    /// Write `v` to stdout: pretty-printed, or on one line with `compact` (`--compact`).
    pub(crate) fn json(&mut self, v: &serde_json::Value, compact: bool) {
        if compact {
            self.outln(format_args!("{v}"));
        } else {
            self.outln(format_args!("{v:#}"));
        }
    }

    /// Write a line to stderr. A failing stderr has nowhere to report to, so it is ignored.
    pub(crate) fn errln(&mut self, args: std::fmt::Arguments) {
        let _ = writeln!(self.err, "{args}");
    }

    /// Flush stdout (a pipe that closed during buffered output surfaces here).
    pub(crate) fn finish(&mut self) {
        if !self.gone
            && let Err(e) = self.out.flush()
        {
            self.out_failed(e);
        }
    }

    /// Whether stdout failed for a reason other than a closed reader: the exit status is 1.
    pub(crate) fn stdout_failed(&self) -> bool {
        self.failed
    }

    fn out_failed(&mut self, e: std::io::Error) {
        if std::mem::replace(&mut self.gone, true) || e.kind() == std::io::ErrorKind::BrokenPipe {
            return;
        }
        self.errln(format_args!("cadcraft-cli: can't write to stdout: {e}"));
        self.failed = true;
    }
}

/// Why writing or framing an output failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OutputError {
    #[error("--view current: the drawing has no model-space view")]
    NoModelView,
    #[error("A block reference is being edited in place. Finish with REFCLOSE (Save or Discard) before saving.")]
    ReferenceEditOpen,
    #[error("{}: {source}", path.display())]
    Write { path: PathBuf, source: std::io::Error },
}

/// The model-space view of every open drawing, by drawing id (to tell whether commands changed it).
pub(crate) fn model_views(s: &Session) -> Vec<(u64, Option<View>)> {
    s.docs.iter().map(|st| (st.uid, st.views.iter().find(|(sp, _)| *sp == Space::Model).map(|(_, v)| *v))).collect()
}

/// The active drawing's current model-space view as a rectangle with the viewport's aspect ratio
/// (the CLI viewport is 3:2 like the PNG export, so the image shows exactly this view).
fn current_window(s: &Session) -> Option<Bounds2> {
    let st = s.state().ok()?;
    let v = st.views.iter().find(|(sp, _)| *sp == Space::Model).map(|(_, v)| *v)?;
    let (w, h) = s.viewport_px;
    let half = Vec2::new(v.height * w / h.max(1.0), v.height) * 0.5;
    Some(Bounds2::new(v.center - half, v.center + half))
}

/// The window an image export shows, or `None` to fit the extents. `before` is [`model_views`]
/// taken before the commands ran (`None` for `convert`, where nothing ran).
pub(crate) fn export_window(s: &Session, framing: Framing, before: Option<&[(u64, Option<View>)]>) -> Result<Option<Bounds2>, OutputError> {
    match framing {
        Framing::Window(w) => Ok(Some(w)),
        Framing::Extents => Ok(None),
        Framing::Current => current_window(s).map(Some).ok_or(OutputError::NoModelView),
        Framing::Auto => {
            let Some(before) = before else { return Ok(None) };
            let Ok(st) = s.state() else { return Ok(None) };
            let now = model_views(s);
            let was = before.iter().find(|(uid, _)| *uid == st.uid);
            let is = now.iter().find(|(uid, _)| *uid == st.uid);
            // Only a view the commands changed counts; a drawing opened by the commands keeps
            // the extents framing.
            match (was, is) {
                (Some(a), Some(b)) if a.1 != b.1 => Ok(current_window(s)),
                _ => Ok(None),
            }
        }
    }
}

/// Write `bytes` to `out` through the engine's atomic writer (an exclusively created sibling file
/// renamed over `out`), so a failed or interrupted write leaves the previous file untouched. An
/// existing `out` is resolved first: the rename would otherwise replace a symlink with a file and
/// leave the file it points to (`--in-place` through a link) unchanged. Folders missing above `out`
/// are created, and the topmost one returned for the caller to report.
pub(crate) fn write_atomic(out: &Path, bytes: &[u8]) -> Result<Option<std::path::PathBuf>, OutputError> {
    let target = std::fs::canonicalize(out).unwrap_or_else(|_| out.to_path_buf());
    let folder = cadcraft_engine::atomic_write::missing_folder(&target);
    cadcraft_engine::atomic_write::write_atomic_making_folders(&target, bytes)
        .map_err(|source| OutputError::Write { path: out.to_path_buf(), source })?;
    Ok(folder)
}

/// Say that `out` went into a folder that didn't exist, so a mistyped path is noticed.
pub(crate) fn report_new_folder(folder: Option<std::path::PathBuf>, io: &mut Streams) {
    if let Some(folder) = folder {
        io.errln(format_args!("created the folder {}, which did not exist", folder.display()));
    }
}

pub(crate) fn export(s: &Session, out: &Path, background: SvgBackground, io: &mut Streams) -> Result {
    export_framed(s, out, None, background, io)
}

pub(crate) fn export_framed(s: &Session, out: &Path, window: Option<Bounds2>, background: SvgBackground, io: &mut Streams) -> Result {
    let state = s.state()?;
    // Both flags accept drawings and images. Only images show the Block Editor's work in progress.
    let is_drawing = Format::from_path(out).is_some_and(Format::is_drawing);
    let (drawing, label_notes) = if is_drawing {
        // The drawing written is the host's, so a reference edit left open there counts too: a
        // REFCLOSE inside the Block Editor ends it only in the editor's copy.
        if state.doc.refedit.is_some() || state.drawing().refedit.is_some() {
            return Err(OutputError::ReferenceEditOpen.into());
        }
        // As SAVE does, the room labels first: a BSAVE leaves them for BCLOSE to bring up to date.
        cadcraft_engine::cmd::file::drawing_for_output(s)?
    } else {
        (state.shown_drawing(), Vec::new())
    };
    let d = drawing.as_ref();
    let (bytes, notes) = match view3d_image(s, d, out, background)? {
        Some(bytes) => (bytes, Vec::new()),
        None => cadcraft_io::write_framed_noted_with_background(d, out, window, background)?,
    };
    let folder = write_atomic(out, &bytes)?;
    report_new_folder(folder, io);
    io.errln(format_args!("wrote {} ({} bytes)", out.display(), bytes.len()));
    // What the image draws short of the drawing (dashed runs past a dash limit drawn continuous).
    for note in notes {
        io.errln(format_args!("{}: {note}", out.display()));
    }
    if let Some(m) = cadcraft_engine::cmd::file::left_out_message(d, &out.to_string_lossy()) {
        io.errln(format_args!("{m}"));
    }
    if cadcraft_engine::cmd::file::drops_unknown(out) {
        for note in cadcraft_engine::cmd::file::dwg_notes(d) {
            io.errln(format_args!("{note}"));
        }
    }
    for note in label_notes {
        io.errln(format_args!("{note}"));
    }
    // The run ends with the session, so changes the file leaves out would be lost.
    if is_drawing && state.block_unsaved() {
        io.errln(format_args!("The Block Editor has changes that are not in this file; run BSAVE first to include them."));
    }
    Ok(())
}

/// A png or svg of model space through the session's 3D camera (`--view3d`, `3dorbit`, `view3d`);
/// `None` for the plan view and for other formats, which export as usual. The png is drawn with a
/// per-pixel depth test and is at most 2048 pixels on a side (the 2400x1600 frame is scaled down
/// to 2048x1365); the svg is the vector painter's projection of the faces and lines.
fn view3d_image(s: &Session, d: &cadcraft_engine::doc::Drawing, out: &Path, background: SvgBackground) -> Result<Option<Vec<u8>>> {
    let Some(v) = s.view3d else { return Ok(None) };
    let ext = out.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => Ok(Some(cadcraft_engine::cmd::view3d::render_png_of(d, v, 2400, 1600)?.png)),
        "svg" => {
            let opts = cadcraft_render::Options { transparency: true, ..cadcraft_render::Options::default() };
            let camera = cadcraft_render::view3d::Camera3d { azimuth: v.azimuth, elevation: v.elevation };
            let list = cadcraft_render::view3d::build_3d(d, &Space::Model, &opts, camera);
            Ok(Some(cadcraft_io::svg::export_list_with_background(&list, None, background).into_bytes()))
        }
        _ => Ok(None),
    }
}

/// The warning for the model-space entities of `path` an image can't show, by type (those kept
/// as unknown objects, `Proxy` in `info`), or `None` when there are none.
pub(crate) fn undrawn_message(d: &cadcraft_engine::doc::Drawing, path: &str) -> Option<String> {
    let mut types: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut ole = 0usize;
    for e in d.model.iter() {
        // An OLE2FRAME's frame outline is drawn, so it isn't an undrawn entity; its content is
        // not, which gets a note of its own.
        if let cadcraft_engine::doc::EntityKind::Unknown(u) = &e.kind {
            if u.is_ole_frame() && cadcraft_engine::doc::ole_frame(&u.tags).is_some() {
                // A bitmap is drawn inside the frame: nothing is left out.
                if cadcraft_engine::doc::ole_key(&u.tags).and_then(|k| d.rasters.get_ole(k)).is_none() {
                    ole = ole.saturating_add(1);
                }
                continue;
            }
            // One with proxy graphics draws them (#2697, #3438).
            if !u.graphics.is_empty() {
                continue;
            }
            let n = types.entry(u.dxf_type.as_str()).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    let n = types.values().fold(0usize, |a, n| a.saturating_add(*n));
    let mut lines = Vec::new();
    if n > 0 {
        let list: Vec<String> = types.iter().map(|(t, n)| format!("{t}: {n}")).collect();
        let entities = if n == 1 { "entity" } else { "entities" };
        lines.push(format!("{path}: {n} {entities} not drawn ({})", list.join(", ")));
    }
    if ole > 0 {
        let objects = if ole == 1 { "object" } else { "objects" };
        lines.push(format!("{path}: {ole} OLE {objects} shown as the frame only (the OLE content is not drawn)"));
    }
    if lines.is_empty() { None } else { Some(lines.join("\n")) }
}

/// The hint when model space is empty while one or more paper-space layouts hold non-viewport
/// entities, so a blank model-space image export tells the caller which layouts contain geometry.
pub(crate) fn empty_model_layouts_message(d: &cadcraft_engine::doc::Drawing, path: &str) -> Option<String> {
    if !d.model.is_empty() {
        return None;
    }
    let mut layouts: Vec<_> = d.layouts.iter().collect();
    layouts.sort_by_key(|l| l.tab_order);
    let populated: Vec<String> = layouts
        .into_iter()
        .filter_map(|l| {
            let n = l.entities.iter().filter(|e| !matches!(&e.kind, cadcraft_engine::doc::EntityKind::Viewport(_))).count();
            if n == 0 {
                return None;
            }
            let noun = if n == 1 { "entity" } else { "entities" };
            Some(format!("{} ({n} {noun})", l.name))
        })
        .collect();
    if populated.is_empty() {
        return None;
    }
    Some(format!(
        "{path}: model space is empty; geometry exists on paper-space layout(s): {} (plot a layout with `cadcraft-cli run` and `plot`)",
        populated.join(", ")
    ))
}

/// The reader's notes on what it left out of `path` (a damaged DWG's unreadable object records,
/// #859), one warning line each; empty for a complete read.
pub(crate) fn read_note_messages(d: &cadcraft_engine::doc::Drawing, path: &str) -> Vec<String> {
    d.read_notes.iter().map(|note| format!("{path}: {note}")).collect()
}

/// The warning for the records of `path` the reader could not place, or `None` when there are none.
pub(crate) fn skipped_message(d: &cadcraft_engine::doc::Drawing, path: &str) -> Option<String> {
    let n = d.skipped_records.values().fold(0usize, |a, n| a.saturating_add(*n));
    if n == 0 {
        return None;
    }
    let list: Vec<String> = d.skipped_records.iter().map(|(section, n)| format!("{section}: {n}")).collect();
    let records = if n == 1 { "record" } else { "records" };
    Some(format!("{path}: {n} {records} could not be read and are left out ({})", list.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::{empty_model_layouts_message, read_note_messages};
    use cadcraft_engine::doc::{Entity, EntityKind, Line, Viewport};
    use cadcraft_engine::geom::Vec3;

    fn viewport_entity(handle: cadcraft_engine::doc::Handle, id: u32) -> Entity {
        Entity::new(handle, EntityKind::Viewport(Viewport { id, ..Viewport::default() }))
    }

    #[test]
    fn read_notes_become_one_warning_each() {
        let mut d = cadcraft_engine::doc::Drawing::new_imperial();
        assert!(read_note_messages(&d, "a.dwg").is_empty());
        d.read_notes =
            vec!["DWG: 3 of 10 object records couldn't be read and were left out (LINE × 3); saving over the original file would lose them".into()];
        assert_eq!(
            read_note_messages(&d, "a.dwg"),
            vec!["a.dwg: DWG: 3 of 10 object records couldn't be read and were left out (LINE × 3); saving over the original file would lose them"]
        );
    }

    #[test]
    fn empty_model_space_names_populated_paper_space_layouts() {
        let mut d = cadcraft_engine::doc::Drawing::new_imperial();
        assert!(empty_model_layouts_message(&d, "sheet.dxf").is_none());

        // Layouts containing only viewport records (sheet id 1 or empty model viewports) are not geometry.
        let vp1 = viewport_entity(d.new_handle(), 1);
        let vp2 = viewport_entity(d.new_handle(), 2);
        if let Some(layout) = d.layouts.iter_mut().find(|l| l.name == "Layout1") {
            layout.entities.push(vp1);
            layout.entities.push(vp2);
        }
        assert!(empty_model_layouts_message(&d, "viewports-only.dxf").is_none());

        // A viewport plus one real entity counts as 1 entity.
        let h = d.new_handle();
        let line = Entity::new(h, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
        if let Some(layout) = d.layouts.iter_mut().find(|l| l.name == "Layout1") {
            layout.entities.push(line);
        }
        let msg = empty_model_layouts_message(&d, "sheet.dxf");
        assert!(msg.as_deref().is_some_and(|m| m.contains("model space is empty") && m.contains("Layout1 (1 entity)")), "unexpected: {msg:?}");

        // Multiple populated layouts are ordered by tab_order even when stored out of order.
        let l2_a = Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(5.0, 0.0, 0.0) }));
        let l2_b = Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(5.0, 5.0, 0.0) }));
        if let Some(layout) = d.layouts.iter_mut().find(|l| l.name == "Layout2") {
            layout.entities.push(l2_a);
            layout.entities.push(l2_b);
        }
        d.layouts.reverse();
        let msg = empty_model_layouts_message(&d, "multi.dxf");
        assert_eq!(
            msg.as_deref(),
            Some(
                "multi.dxf: model space is empty; geometry exists on paper-space layout(s): Layout1 (1 entity), Layout2 (2 entities) (plot a layout with `cadcraft-cli run` and `plot`)"
            )
        );
    }

    #[test]
    fn populated_model_space_emits_no_empty_model_hint() {
        let mut d = cadcraft_engine::doc::Drawing::new_imperial();
        let h1 = d.new_handle();
        let h2 = d.new_handle();
        let l1 = Entity::new(h1, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
        let l2 = Entity::new(h2, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 10.0, 0.0) }));
        d.model.push(l1);
        if let Some(layout) = d.layouts.iter_mut().find(|l| l.name == "Layout1") {
            layout.entities.push(l2);
        }
        assert!(empty_model_layouts_message(&d, "both.dxf").is_none());
    }
}
