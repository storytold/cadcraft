//! The Save As dialog: the file type, the DXF/DWG version and binary DXF, chosen before the
//! host's file picker, which cannot report the type the user picked. "Save..." opens the picker
//! for the chosen type and runs `saveas` (images: an export, as SAVEAS to an image does).
//!
//! QSAVE of a drawing that has no file yet skips this dialog and goes straight to the picker
//! (`ui.saveas.pick`): the close prompt's "Save" relies on that save finishing in the same call.

use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _};
use egui::{RichText, vec2};
use serde_json::{Value, json};

use crate::theme::Tokens;
use crate::{CadApp, SaveFormat, SaveVersion};

/// A file type the dialog saves as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Dxf,
    Dwg,
    Dwt,
    Svg,
    Png,
    Jpeg,
    Pdf,
}

impl FileType {
    pub const ALL: [FileType; 7] = [FileType::Dxf, FileType::Dwg, FileType::Dwt, FileType::Svg, FileType::Png, FileType::Jpeg, FileType::Pdf];

    /// The file extension, without the dot.
    pub fn ext(self) -> &'static str {
        match self {
            FileType::Dxf => "dxf",
            FileType::Dwg => "dwg",
            FileType::Dwt => "dwt",
            FileType::Svg => "svg",
            FileType::Png => "png",
            FileType::Jpeg => "jpg",
            FileType::Pdf => "pdf",
        }
    }

    /// The name the dialog shows (translated; the format names stay as they are).
    pub fn label(self) -> &'static str {
        match self {
            FileType::Dxf => crate::tl!("Drawing (DXF)"),
            FileType::Dwg => crate::tl!("Drawing (DWG)"),
            FileType::Dwt => crate::tl!("Drawing Template (DWT)"),
            FileType::Svg => "SVG",
            FileType::Png => "PNG",
            FileType::Jpeg => "JPEG",
            FileType::Pdf => "PDF",
        }
    }

    /// The type of an extension (`jpeg` is JPEG too).
    pub fn from_ext(ext: &str) -> Option<FileType> {
        let ext = ext.trim().trim_start_matches('.');
        FileType::ALL.into_iter().find(|t| t.ext().eq_ignore_ascii_case(ext) || (*t == FileType::Jpeg && ext.eq_ignore_ascii_case("jpeg")))
    }

    /// A drawing file whose version the dialog asks for (DXF, DWG).
    fn versioned(self) -> bool {
        matches!(self, FileType::Dxf | FileType::Dwg)
    }
}

/// The dialog's choices until Save.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveAsState {
    /// The drawing these choices describe; a switch must not apply them to another drawing.
    pub drawing_uid: Option<u64>,
    pub file_type: FileType,
    pub version: SaveVersion,
    pub binary: bool,
}

impl SaveAsState {
    /// The choices a drawing starts from: the default save format and version (File ▸ Default Save
    /// Format), for an opened drawing too, and the drawing's binary flag.
    pub fn for_app(app: &CadApp) -> SaveAsState {
        let st = app.session.state().ok();
        // The default save format and version, for an opened drawing too (#2199, #3213: AutoCAD's
        // Options > Open and Save > "Save as"); the dialog can change both.
        let file_type = match app.ui.save_format {
            SaveFormat::Dxf => FileType::Dxf,
            SaveFormat::Dwg => FileType::Dwg,
        };
        SaveAsState {
            drawing_uid: st.as_ref().map(|s| s.uid),
            file_type,
            version: SaveVersion::parse(&app.ui.save_version).unwrap_or_default(),
            binary: st.as_ref().is_some_and(|s| s.binary_dxf) && file_type == FileType::Dxf,
        }
    }

    /// The `saveas` parameters for `path`.
    pub fn params(&self, path: &str) -> Value {
        let mut p = json!({ "path": path });
        if self.file_type.versioned()
            && let Some(o) = p.as_object_mut()
        {
            o.insert("version".into(), json!(self.version.year()));
            if self.binary && self.file_type == FileType::Dxf {
                o.insert("binary".into(), json!(true));
            }
        }
        p
    }

    /// The file name the picker suggests: the drawing's name with the chosen extension.
    pub fn suggested_name(&self, title: &str) -> String {
        let stem = std::path::Path::new(title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.trim().is_empty());
        format!("{}.{}", stem.unwrap_or_else(|| "Drawing".into()), self.file_type.ext())
    }

    /// Binary is for DXF only.
    fn settle(&mut self) {
        if self.file_type != FileType::Dxf {
            self.binary = false;
        }
    }
}

/// Open the dialog for the active drawing.
pub fn open(app: &mut CadApp) {
    app.saveas = Some(SaveAsState::for_app(app));
    app.ui.dialog = Some("saveas".into());
}

/// `path` with the chosen type's extension: kept when the picker gave it (any case), added
/// otherwise (`plan.dwg` saved as DXF is `plan.dwg.dxf`), so the type chosen is the type written.
/// `.jpeg` is kept for `jpg`: both write JPEG.
pub(crate) fn with_extension(path: &str, ext: &str) -> String {
    let has = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext) || (ext.eq_ignore_ascii_case("jpg") && e.eq_ignore_ascii_case("jpeg")));
    if has { path.to_string() } else { format!("{path}.{ext}") }
}

/// Where a save to the picked `path` as `ext` writes: [`with_extension`]. The picker asked before
/// replacing `path`, not the file with the extension added, so when that is another file that
/// already exists it is refused (choose it in the picker to replace it) instead of replaced
/// without asking.
pub(crate) fn destination(path: &str, ext: &str) -> Result<String, String> {
    let target = with_extension(path, ext);
    if target != path && std::path::Path::new(&target).exists() {
        return Err(format!("{target} already exists: choose it in the file dialog to replace it, or give another name"));
    }
    Ok(target)
}

/// Ask the host where to save and run `saveas` with the dialog's choices, on the drawing that is
/// active now. `Some(true)` once saved, or once an asynchronous file dialog is shown (the save
/// happens when it answers, [`CadApp::pick_then`]); `Some(false)` when the picker was cancelled
/// or the save failed (the dialog stays); `None` without a picker (said on the command line).
pub fn save(app: &mut CadApp) -> Option<bool> {
    let st = app.saveas.clone().unwrap_or_else(|| SaveAsState::for_app(app));
    if st.drawing_uid != app.session.state().ok().map(|s| s.uid) {
        app.session.echo("SAVEAS: the active drawing changed; reopen Save As for this drawing.");
        return Some(false);
    }
    let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
    if app.services.pick_save.is_none() {
        app.session
            .echo(r#"SAVEAS: there is no file dialog here; run it with parameters, e.g. saveas {"path": "plan.dxf", "version": 2018}"#.to_string());
        return None;
    }
    let asynchronous = app.services.start_pick.is_some();
    let saved = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = saved.clone();
    let name = st.suggested_name(&title);
    let r = app.pick_then(crate::Pick::SaveAs(name), move |app, path| {
        let r = destination(&path, st.file_type.ext()).and_then(|p| {
            let params = st.params(&p);
            // Onto the drawing's own file, which another program changed: ask first.
            if app.hold_changed_save(&p, crate::save_changed::Save::SaveAs(params.clone())) {
                return Ok(Value::Null);
            }
            app.run("saveas", params)
        });
        if let Err(e) = &r {
            app.session.echo(e.clone());
        }
        flag.set(r.is_ok());
        r
    })?;
    Some(r.is_ok() && (asynchronous || saved.get()))
}

/// A dimmed, wrapping note.
fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(Tokens::get().text_dim)).wrap());
}

/// The Save As window: file type, version and binary DXF, then Save… (the picker) or Cancel. The
/// choices live in `app.saveas` until the window closes.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if app.saveas.is_none() {
        app.saveas = Some(SaveAsState::for_app(app));
    }
    let Some(mut st) = app.saveas.clone() else { return };
    if st.drawing_uid != app.session.state().ok().map(|s| s.uid) {
        app.saveas = None;
        *open = false;
        return;
    }
    let (mut save_clicked, mut cancel) = (false, false);
    egui::Window::new(crate::tl!("Save As"))
        .id(egui::Id::unique("saveas_dialog"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_max_width(440.0);
            egui::Grid::new("saveas_grid").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                // Each menu is named by its visible label, so a screen reader says the field, not
                // only the value picked.
                let type_label = ui.label(crate::tl!("File type"));
                let types = FileType::ALL.map(|ft| Entry::new(ft, ft.label()));
                let (rect, _) = ui.allocate_exact_size(vec2(260.0, ui.spacing().interact_size.y), egui::Sense::hover());
                crate::framework::select(crate::tl!("File type"), Bind::bound(&mut st.file_type), &types)
                    .id_salt("saveas_type")
                    .show_at(ui, rect)
                    .response
                    .labelled_by(type_label.id);
                ui.end_row();
                if st.file_type.versioned() {
                    let version_name = ui.label(crate::tl!("Version"));
                    let versions = SaveVersion::ALL.map(|v| Entry::new(v, version_label(v)));
                    let (rect, _) = ui.allocate_exact_size(vec2(260.0, ui.spacing().interact_size.y), egui::Sense::hover());
                    crate::framework::select(crate::tl!("Version"), Bind::bound(&mut st.version), &versions)
                        .id_salt("saveas_version")
                        .show_at(ui, rect)
                        .response
                        .labelled_by(version_name.id);
                    ui.end_row();
                }
                if st.file_type == FileType::Dxf {
                    ui.label("");
                    Checkbox::new(Bind::bound(&mut st.binary)).label(crate::tl!("Binary DXF")).show(ui);
                    ui.end_row();
                }
            });
            st.settle();
            if !st.file_type.versioned() && st.file_type != FileType::Dwt {
                note(ui, crate::tl!("An export of the drawing as shown: the drawing keeps its own file."));
            }
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    save_clicked = Button::new(crate::tl!("Save...")).show(ui).clicked();
                    cancel = Button::new(crate::tl!("Cancel")).show(ui).clicked();
                });
            });
        });
    app.saveas = Some(st.clone());
    // Closed once saved, or when there is no picker to ask (the command line says how to save).
    if cancel || (save_clicked && save(app) != Some(false)) {
        *open = false;
        // A picker that answers later may still be cancelled.
        if !cancel && let Some(pending) = &mut app.pending_pick {
            pending.not_done = Some(Box::new(move |app| reopen(app, st)));
        }
    }
    if !*open {
        app.saveas = None;
    }
}

/// Show the window again with the choices `st` after a picker that saved nothing, unless another
/// drawing or dialog has taken its place.
fn reopen(app: &mut CadApp, st: SaveAsState) {
    if app.ui.dialog.is_none() && st.drawing_uid == app.session.state().ok().map(|s| s.uid) {
        app.saveas = Some(st);
        app.ui.dialog = Some("saveas".into());
    }
}

/// A version's label: "AutoCAD 2018".
pub fn version_label(v: SaveVersion) -> String {
    format!("AutoCAD {}", v.year())
}

#[cfg(test)]
mod tests;
