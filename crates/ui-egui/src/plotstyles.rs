//! Plot Style Manager (STYLESMANAGER): the plot style tables the drawing can use (the user's
//! plot style folder, the drawing's own and the built-in ones), a table's styles in an editable
//! grid, the current layout's table and "Display plot styles" (in Model, Model's table), and
//! windows to create, rename and delete tables.
//!
//! The dialog reads the drawing and changes it only through STYLESMANAGER and PAGESETUP
//! (`app.run`), so every edit is scriptable. Changes to the drawing are undoable; changes to the
//! folder's files are written at once.

use egui::{RichText, vec2};
use serde_json::{Value, json};

use crate::{CadApp, Pick};
mod grid;
use crate::theme::Tokens;

/// Open the dockable palette for a typed or menu-invoked STYLESMANAGER (no parameters), with the plot style
/// folder read again so files added outside CADCraft show.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() || id != "stylesmanager" {
        return None;
    }
    let _ = app.run("stylesmanager", json!({ "action": "reload" }));
    if app.ui.start_tab || app.opening.busy() || app.session.docs.is_empty() {
        app.ui.dialog = Some("stylesmanager".into());
        return Some(Ok(Value::Null));
    }
    Some(crate::docking::command(app, false, &json!({"operation":"open","panel":"plotStyles"})))
}

/// Where a table made with "New..." from a plot style table menu is used.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Assign {
    /// The page setup of a layout, or of Model (`"Model"`): set at once with PAGESETUP.
    Page(String),
    /// The Plot dialog's settings, which it keeps until OK.
    PlotDialog,
}

/// Open the manager from a plot style table menu: on `table` (its Edit... button), or with the New
/// window open (`new_for`, its New... item), whose table is then used where `new_for` says.
/// Closing the manager brings back `back`, the dialog the menu is in.
pub(crate) fn open_from(app: &mut CadApp, ctx: &egui::Context, table: Option<&str>, new_for: Option<Assign>, back: Option<&str>) {
    let _ = app.run("stylesmanager", json!({ "action": "reload" }));
    if let Some(n) = table.filter(|n| !cadcraft_doc::no_plot_style_table(n)) {
        set_temp(ctx, "pstyle_sel", n.trim().to_string());
        // The drawing's table when it has one: the one the menu's layout plots with.
        set_temp(ctx, "pstyle_where", DRAWING.to_string());
    }
    if let Some(assign) = new_for {
        let has_folder = cadcraft_engine::cmd::plotstyle_folder::location().is_some();
        set_temp(ctx, POP, Pop::New(NewForm { folder: has_folder, assign: Some(assign), ..NewForm::default() }));
    }
    app.ui.dialog = Some(match back {
        Some(b) => format!("stylesmanager:{b}"),
        None => "stylesmanager".into(),
    });
}

/// The dialog to bring back when a manager opened beside `open` closes: a dialog open beside the
/// palette, or the one the manager already returns to (`stylesmanager:<dialog>`).
pub(crate) fn return_dialog(open: Option<&str>) -> Option<&str> {
    match open? {
        "stylesmanager" => None,
        d => Some(d.strip_prefix("stylesmanager:").unwrap_or(d)),
    }
}

/// The small window open over the manager, if any.
#[derive(Clone, Default)]
enum Pop {
    #[default]
    None,
    New(NewForm),
    Rename {
        from: String,
        to: String,
        /// The folder's file rather than the drawing's table.
        folder: bool,
        error: String,
    },
    Replace {
        name: String,
        text: String,
        drawing: u64,
    },
    Delete {
        drawing: u64,
        name: String,
        folder: bool,
    },
}

/// The New plot style table window's fields.
#[derive(Clone, Default)]
struct NewForm {
    name: String,
    named: bool,
    /// The table to start from; empty for one that keeps every object property.
    from: String,
    /// Where `from` is, when the manager's selected entry is the drawing's or the folder's: a
    /// name both hold is two tables.
    from_where: Option<&'static str>,
    description: String,
    folder: bool,
    error: String,
    focused: bool,
    /// Opened from a plot style table menu: where the new table is used.
    assign: Option<Assign>,
}

const POP: &str = "pstyle_pop";
/// Where the selected table is: a name can be both in the drawing and in the folder, and each is
/// its own entry.
const DRAWING: &str = "drawing";
const FOLDER: &str = "folder";
const BUILTIN: &str = "builtin";

fn temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str) -> Option<T> {
    ctx.data_mut(|d| d.get_temp::<T>(egui::Id::unique(id)))
}

fn set_temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str, v: T) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(id), v));
}

/// How often the open window reads the plot style folder again, in milliseconds.
const FOLDER_READ_MS: f64 = 2000.0;

/// Lineweights offered for a style, in millimetres.
const LINEWEIGHTS: [f64; 12] = [0.0, 0.09, 0.13, 0.18, 0.25, 0.3, 0.35, 0.5, 0.7, 1.0, 1.4, 2.11];

/// A command to run after the dialog is drawn.
type Action = Option<(&'static str, Value)>;

/// The manager, shown as dialog `name`: `stylesmanager`, or `stylesmanager:<dialog>` when it was
/// opened from that dialog's plot style table menu ([`open_from`]), which comes back when it closes.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let action = egui::Window::new(crate::tl!("Plot Style Manager"))
        .id(egui::Id::unique("Plot Style Manager"))
        .open(open)
        .default_size(vec2(760., 460.))
        .resizable(true)
        .show(ctx, |ui| content(app, ctx, ui, false))
        .and_then(|r| r.inner)
        .flatten();
    finish(app, ctx, name, open, action);
}

pub fn panel(app: &mut CadApp, ui: &mut egui::Ui) {
    if app.ui.dialog.as_deref().is_some_and(|n| n.starts_with("stylesmanager")) {
        ui.label(crate::tl!("Editing plot styles in the dialog."));
        return;
    }
    let ctx = ui.ctx().clone();
    let action = egui::ScrollArea::vertical().id_salt("plot_panel").show(ui, |ui| content(app, &ctx, ui, true)).inner;
    finish(app, &ctx, "stylesmanager", &mut true, action);
}

fn finish(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool, mut action: Action) {
    if action.is_none() {
        action = pop_window(app, ctx);
    }
    if let Some((cmd, p)) = action {
        // Errors are echoed on the command line by `run`; the New and Rename windows also show them.
        if cmd == "plotstyle.import" {
            let ctx = ctx.clone();
            if app
                .pick_then(Pick::PlotStyleOpen, move |app, path| {
                    let result = app.run("stylesmanager", json!({"action":"load","where":DRAWING,"path":path,"confirmReplace":true}))?;
                    if let (Some(name), Some(text)) = (result["name"].as_str(), result["replacement"].as_str()) {
                        set_temp(
                            &ctx,
                            POP,
                            Pop::Replace {
                                name: name.to_owned(),
                                text: text.to_owned(),
                                drawing: app.session.state().map_err(|e| e.to_string())?.uid,
                            },
                        );
                    } else if let Some(name) = result["name"].as_str() {
                        ctx.data_mut(|d| d.remove_temp::<(String, String, String)>(egui::Id::unique("pstyle_desc")));
                        set_temp(&ctx, "pstyle_sel", name.to_owned());
                        set_temp(&ctx, "pstyle_where", DRAWING.to_owned());
                    }
                    Ok(result)
                })
                .is_none()
            {
                app.set_status(crate::tl!("No file picker available for import."));
            }
            return;
        }
        if cmd == "plotstyle.export" {
            let Some(name) = p["name"].as_str() else { return };
            if app
                .pick_then(Pick::PlotStyleSave(format!("{name}.json")), move |app, path| {
                    let mut args = p;
                    args["path"] = json!(path);
                    app.run("stylesmanager", args)
                })
                .is_none()
            {
                app.set_status(crate::tl!("No file picker available for export."));
            }
            return;
        }
        let r = app.run(cmd, p);
        match (temp::<Pop>(ctx, POP).unwrap_or_default(), r) {
            (Pop::New(mut f), Err(e)) => {
                f.error = e;
                set_temp(ctx, POP, Pop::New(f));
            }
            (Pop::Rename { from, to, folder, .. }, Err(e)) => set_temp(ctx, POP, Pop::Rename { from, to, folder, error: e }),
            (pop @ (Pop::New(_) | Pop::Rename { .. }), Ok(v)) => {
                let (mut folder, assign, renamed) = match pop {
                    Pop::New(f) => (f.folder, f.assign, None),
                    Pop::Rename { from, folder, .. } => (folder, None, Some(from)),
                    _ => (false, None, None),
                };
                if let Some(n) = v.get("name").and_then(Value::as_str) {
                    // A Plot dialog waiting for the manager follows its table's new name. The
                    // drawing's table is the one a name both hold plots with: a folder rename that
                    // leaves a table of the old name keeps Plot on it.
                    let gone = |f: &String| !folder || app.session.doc().is_ok_and(|d| cadcraft_doc::plot_style_table(d, f).is_none());
                    if let Some(from) = renamed.filter(gone) {
                        crate::managers::rename_plot_style_table(ctx, &from, n);
                    }
                    match assign {
                        // The layout takes a copy of a folder table: the manager then shows the
                        // drawing's copy, the one the layout plots with and edits must reach.
                        Some(Assign::Page(layout)) => {
                            if app.run("pagesetup", json!({ "layout": layout, "plotStyleTable": n })).is_ok() {
                                folder = false;
                            }
                        }
                        Some(Assign::PlotDialog) => crate::managers::set_plot_style_table(ctx, n),
                        None => {}
                    }
                    set_temp(ctx, "pstyle_sel", n.to_string());
                    set_temp(ctx, "pstyle_where", if folder { FOLDER } else { DRAWING }.to_string());
                }
                set_temp(ctx, POP, Pop::None);
            }
            (Pop::Replace { .. }, Ok(v)) => {
                if let Some(n) = v["name"].as_str() {
                    set_temp(ctx, "pstyle_sel", n.to_owned());
                    set_temp(ctx, "pstyle_where", DRAWING.to_owned());
                    ctx.data_mut(|d| d.remove_temp::<(String, String, String)>(egui::Id::unique("pstyle_desc")));
                }
                set_temp(ctx, POP, Pop::None);
            }
            (Pop::Delete { .. }, _) => set_temp(ctx, POP, Pop::None),
            _ => {}
        }
    }
    if !*open {
        if let Some(back) = name.strip_prefix("stylesmanager:") {
            app.ui.dialog = Some(back.to_string());
        }
        set_temp(ctx, POP, Pop::None);
    }
}

/// The New, Rename or Delete window over the manager; returns the command its button runs.
fn pop_window(app: &mut CadApp, ctx: &egui::Context) -> Action {
    let pop = temp::<Pop>(ctx, POP).unwrap_or_default();
    if matches!(pop, Pop::None) {
        return None;
    }
    let t = Tokens::get();
    let names = app.session.doc().map(cadcraft_doc::plot_style_table_names).unwrap_or_default();
    let kinds: Vec<(String, bool)> = app
        .session
        .doc()
        .map(|d| names.iter().filter_map(|n| cadcraft_doc::plot_style_table(d, n)).map(|x| (x.name.clone(), !x.is_color_dependent())).collect())
        .unwrap_or_default();
    let has_folder = cadcraft_engine::cmd::plotstyle_folder::location().is_some();
    let mut action: Action = None;
    let mut next = pop.clone();
    let mut close = false;
    let size = vec2(96.0, 22.0);
    let error = |ui: &mut egui::Ui, e: &str| {
        if !e.is_empty() {
            ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
        }
    };
    crate::modal::instant(ctx, egui::Id::unique("cc_pstyle_pop")).show(ctx, |ui| {
        ui.set_width(440.0);
        match &mut next {
            Pop::None => {}
            Pop::New(f) => {
                ui.label(RichText::new(crate::tl!("New plot style table")).strong());
                ui.add_space(6.0);
                egui::Grid::new("pstyle_new_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                    let l = ui.label(crate::tl!("Name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(240.0).hint_text("studio")).labelled_by(l.id);
                    if !f.focused {
                        r.request_focus();
                        f.focused = true;
                    }
                    ui.end_row();
                    ui.label(crate::tl!("Type"));
                    ui.vertical(|ui| {
                        if ui.radio_value(&mut f.named, false, crate::tl!("Color-dependent (.ctb): a style for each color")).changed()
                            | ui.radio_value(&mut f.named, true, crate::tl!("Named (.stb): styles that layers and objects name")).changed()
                        {
                            f.from.clear();
                            f.from_where = None;
                        }
                    });
                    ui.end_row();
                    let from_label = ui.label(crate::tl!("Start from"));
                    let empty = crate::tl!("No table: object properties").to_string();
                    let shown = if f.from.is_empty() { empty.clone() } else { f.from.clone() };
                    let from = egui::ComboBox::from_id_salt("pstyle_new_from").selected_text(shown).width(240.0).show_ui(ui, |ui| {
                        if ui.selectable_label(f.from.is_empty(), &empty).clicked() {
                            f.from.clear();
                            f.from_where = None;
                        }
                        for (n, named) in &kinds {
                            if *named == f.named && ui.selectable_label(f.from.eq_ignore_ascii_case(n), n).clicked() {
                                f.from = n.clone();
                                f.from_where = None;
                            }
                        }
                    });
                    from.response.labelled_by(from_label.id);
                    ui.end_row();
                    let l = ui.label(crate::tl!("Description"));
                    ui.add(egui::TextEdit::singleline(&mut f.description).desired_width(240.0)).labelled_by(l.id);
                    ui.end_row();
                    ui.label(crate::tl!("Save in"));
                    ui.vertical(|ui| {
                        ui.add_enabled_ui(has_folder, |ui| {
                            ui.radio_value(&mut f.folder, true, crate::tl!("Plot styles folder: every drawing can use it"));
                        });
                        ui.radio_value(&mut f.folder, false, crate::tl!("This drawing only"));
                    });
                    ui.end_row();
                });
                error(ui, &f.error);
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), size.y), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = !f.name.trim().is_empty();
                    let create = ui.add_enabled(ready, egui::Button::new(RichText::new(crate::tl!("Create")).color(t.text)).fill(t.accent).min_size(size));
                    let enter = ready && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if create.clicked() || enter {
                        let mut p = json!({
                            "action": "new",
                            "name": f.name.trim(),
                            "kind": if f.named { "named" } else { "colorDependent" },
                            "description": f.description.trim(),
                            "where": if f.folder && has_folder { "folder" } else { "drawing" },
                        });
                        if f.assign.is_some() {
                            // The table is used at once: a folder table can't take a name the
                            // drawing holds, as the drawing's table is the one used.
                            p["freeInDrawing"] = json!(true);
                        }
                        if !f.from.is_empty() {
                            p["from"] = json!(f.from);
                            if let Some(w) = f.from_where {
                                p["fromWhere"] = json!(w);
                            }
                        }
                        f.error.clear();
                        action = Some(("stylesmanager", p));
                    }
                    if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                        close = true;
                    }
                });
            }
            Pop::Rename { from, to, folder, error: e } => {
                ui.label(RichText::new(crate::tf!("Rename {name}", name = from.as_str())).strong());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let l = ui.label(crate::tl!("New name"));
                    let r = ui.add(egui::TextEdit::singleline(to).desired_width(260.0)).labelled_by(l.id);
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                });
                let what = if *folder {
                    crate::tl!("Only the file is renamed: drawings that keep a copy of the table keep its old name.")
                } else {
                    crate::tl!("This drawing's layouts that use the table follow the new name.")
                };
                ui.label(RichText::new(what).color(t.text_dim));
                error(ui, e);
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), size.y), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = !to.trim().is_empty();
                    let ok = ui.add_enabled(ready, egui::Button::new(RichText::new(crate::tl!("Rename")).color(t.text)).fill(t.accent).min_size(size));
                    if ok.clicked() || (ready && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        e.clear();
                        let place = if *folder { FOLDER } else { DRAWING };
                        let mut p = json!({ "action": "rename", "name": from, "to": to.trim(), "where": place });
                        // The Plot dialog waiting for the manager follows its folder table's new name,
                        // which must not be one the drawing holds. It stays on a drawing's table of
                        // the old name, and the folder rename then doesn't concern it.
                        let drawing_holds_it = app.session.doc().is_ok_and(|d| d.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(from.trim())));
                        let for_plot = *folder
                            && !drawing_holds_it
                            && app.ui.dialog.as_deref() == Some("stylesmanager:plot")
                            && crate::managers::plot_dialog_table(ctx).is_some_and(|t| t.trim().eq_ignore_ascii_case(from.trim()));
                        if for_plot {
                            p["freeInDrawing"] = json!(true);
                        }
                        action = Some(("stylesmanager", p));
                    }
                    if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                        close = true;
                    }
                });
            }
            Pop::Replace { name, text, drawing } => {
                if app.session.state().ok().map(|state| state.uid) != Some(*drawing) {
                    close = true;
                    return;
                }
                ui.label(format!("{} {}?", crate::tl!("Replace"), name));
                if ui.button(crate::tl!("Replace")).clicked() {
                    action = Some(("stylesmanager", json!({"action":"load","where":DRAWING,"text":text})));
                }
                if ui.button(crate::tl!("Cancel")).clicked() {
                    close = true;
                }
            }
            Pop::Delete { name, folder, drawing } => {
                if app.session.state().map(|state| state.uid).ok() != Some(*drawing) {
                    close = true;
                    return;
                }
                ui.label(RichText::new(crate::tf!("Delete {name}?", name = name.as_str())).strong());
                ui.add_space(4.0);
                let what = if *folder {
                    crate::tl!("The file is removed from the plot styles folder. Undo doesn't bring it back. Drawings that keep a copy of the table still plot with it.")
                } else {
                    crate::tl!("The table is removed from this drawing. Undo brings it back.")
                };
                ui.label(RichText::new(what).color(t.text_dim));
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), size.y), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new(crate::tl!("Delete")).color(t.text)).fill(t.accent).min_size(size)).clicked() {
                        action = Some(("stylesmanager", json!({ "action": "delete", "name": name, "where": if *folder { "folder" } else { "drawing" } })));
                    }
                    if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                        close = true;
                    }
                });
            }
        }
        if crate::framework::escape_pressed(ui.ctx()) {
            close = true;
        }
    });
    set_temp(ctx, POP, if close { Pop::None } else { next });
    action
}

/// Plot Style Manager window; returns the command (`stylesmanager` or `pagesetup`) to run after drawing.
fn content(app: &mut CadApp, ctx: &egui::Context, ui: &mut egui::Ui, docked: bool) -> Action {
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        ui.label(crate::tl!("Open a drawing first."));
        return None;
    };
    let mut edits = Vec::new();
    // Read the folder again every 2 s while the window is open, so a file added, removed or
    // edited outside CADCraft shows without closing it.
    let now = crate::now_ms();
    match temp::<f64>(ctx, "pstyle_read_at") {
        Some(at) if now - at < FOLDER_READ_MS => {}
        Some(_) => {
            cadcraft_engine::cmd::plotstyle_folder::reload();
            set_temp(ctx, "pstyle_read_at", now);
        }
        // Opening the window has just read it.
        None => set_temp(ctx, "pstyle_read_at", now),
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(FOLDER_READ_MS as u64));
    let names = cadcraft_doc::plot_style_table_names(d);
    let space = app.session.layout_space();
    let layout = space.layout().and_then(|n| d.layout(n).map(|l| (n.to_string(), l.page.plot_style_table.clone(), l.page.show_plot_styles)));
    // In Model, the table Model remembers (its only page setting).
    let model_table = layout.is_none().then(|| d.model_page.as_ref().map(|m| m.plot_style_table.trim().to_string()).unwrap_or_default());
    // One entry per table and place: a name the drawing and the folder both have is listed twice.
    let entries: Vec<(String, &'static str)> = names
        .iter()
        .flat_map(|n| {
            let mut v = Vec::new();
            if d.plot_style_tables.iter().any(|x| x.name.eq_ignore_ascii_case(n)) {
                v.push((n.clone(), DRAWING));
            }
            if cadcraft_doc::plot_style_folder_table(n).is_some() {
                v.push((n.clone(), FOLDER));
            }
            if v.is_empty() {
                v.push((n.clone(), BUILTIN));
            }
            v
        })
        .collect();
    let wanted = temp::<String>(ctx, "pstyle_sel")
        .filter(|s| names.iter().any(|n| n.eq_ignore_ascii_case(s)))
        .or_else(|| layout.as_ref().map(|l| l.1.clone()).or_else(|| model_table.clone()).filter(|n| names.iter().any(|x| x.eq_ignore_ascii_case(n))))
        .or_else(|| names.first().cloned())
        .unwrap_or_default();
    let wanted_place = temp::<String>(ctx, "pstyle_where").unwrap_or_default();
    let (mut sel, mut place) = entries
        .iter()
        .find(|(n, w)| n.eq_ignore_ascii_case(&wanted) && *w == wanted_place)
        .or_else(|| entries.iter().find(|(n, _)| n.eq_ignore_ascii_case(&wanted)))
        .cloned()
        .unwrap_or((wanted, BUILTIN));
    let table = match place {
        DRAWING => d.plot_style_tables.iter().find(|x| x.name.eq_ignore_ascii_case(&sel)).cloned(),
        FOLDER => cadcraft_doc::plot_style_folder_table(&sel),
        _ => cadcraft_doc::plot_style_table(d, &sel),
    };
    let in_drawing = place == DRAWING;
    let in_folder = place == FOLDER;
    let also_in_folder = in_drawing && cadcraft_doc::plot_style_folder_table(&sel).is_some();
    let folder = cadcraft_engine::cmd::plotstyle_folder::location();
    let warnings = cadcraft_engine::cmd::plotstyle_folder::warnings();
    let source = |w: &str| match w {
        DRAWING => crate::tl!("drawing"),
        FOLDER => crate::tl!("folder"),
        _ => crate::tl!("built-in"),
    };
    // The description being typed belongs to one entry: a drawing table and a folder table can
    // share a name, so the draft is kept with both.
    let (shown_sel, shown_place) = (sel.clone(), place);
    let mut description = temp::<(String, String, String)>(ctx, "pstyle_desc")
        .filter(|(n, w, _)| n.eq_ignore_ascii_case(&sel) && *w == place)
        .map(|(_, _, v)| v)
        .unwrap_or_else(|| table.as_ref().map(|x| x.description.clone()).unwrap_or_default());
    let busy = !matches!(temp::<Pop>(ctx, POP).unwrap_or_default(), Pop::None);
    let linetypes: Vec<String> =
        d.linetypes.iter().map(|l| l.name.clone()).filter(|n| !n.eq_ignore_ascii_case("ByLayer") && !n.eq_ignore_ascii_case("ByBlock")).collect();
    let mut new_style = temp::<String>(ctx, "pstyle_new").unwrap_or_default();
    let mut open_folder: Option<String> = None;
    let mut action: Action = None;
    let set = |table: &str, style: Value| Some(("stylesmanager", json!({ "action": "set", "name": table, "style": style })));
    ui.scope(|ui| {
        ui.horizontal_wrapped(|ui| {
            let table_label = ui.label(crate::tl!("Plot style table"));
            let shown = format!("{sel}  ({})", source(place));
            let picker = egui::ComboBox::from_id_salt("pstyle_table").selected_text(shown).width(260.0).show_ui(ui, |ui| {
                for (n, w) in &entries {
                    let on = n.eq_ignore_ascii_case(&sel) && *w == place;
                    if ui.selectable_label(on, format!("{n}  ({})", source(w))).clicked() {
                        sel = n.clone();
                        place = w;
                    }
                }
            });
            picker.response.labelled_by(table_label.id);
            let named_sel = table.as_ref().is_some_and(|x| !x.is_color_dependent());
            if ui.add_enabled(!busy, egui::Button::new(crate::tl!("New..."))).clicked() {
                set_temp(
                    ctx,
                    POP,
                    Pop::New(NewForm { named: named_sel, from: sel.clone(), from_where: (place != BUILTIN).then_some(place), folder: folder.is_some(), ..NewForm::default() }),
                );
            }
            if ui.add_enabled(!busy && (in_folder || in_drawing), egui::Button::new(crate::tl!("Rename..."))).clicked() {
                set_temp(ctx, POP, Pop::Rename { from: sel.clone(), to: sel.clone(), folder: in_folder, error: String::new() });
            }
            if ui.add_enabled(!busy && (in_folder || in_drawing), egui::Button::new(crate::tl!("Delete..."))).clicked() && let Ok(state) = app.session.state() {
                    set_temp(ctx, POP, Pop::Delete { drawing: state.uid, name: sel.clone(), folder: in_folder });
            }
        });
        let where_text = if in_folder {
            crate::tl!("Saved in the plot styles folder. A layout that chooses it takes a copy into the drawing; later changes to the file don't reach that copy.")
        } else if also_in_folder {
            crate::tl!("Kept in this drawing, which plots with it. The plot styles folder has a file of the same name, listed apart.")
        } else if in_drawing {
            crate::tl!("Kept in this drawing only.")
        } else {
            crate::tl!("A built-in table: editing it keeps an edited copy in the drawing.")
        };
        ui.label(RichText::new(where_text).color(t.text_dim));
        ui.horizontal(|ui| {
            let l = ui.label(crate::tl!("Description"));
            let r = ui.add_enabled(table.is_some(), egui::TextEdit::singleline(&mut description).desired_width(ui.available_width().clamp(100.,420.))).labelled_by(l.id);
            let done = r.lost_focus() && table.as_ref().is_some_and(|x| x.description != description);
            if done {
                action = Some(("stylesmanager", json!({ "action": "set", "name": shown_sel, "description": description })));
            }
        });
        if let Some((name, current, show)) = &layout {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(crate::tf!(
                        "Layout {name}: {table}",
                        name = name,
                        table = if current.is_empty() { crate::i18n::t("None") } else { current.as_str() }
                    ))
                    .color(t.text_dim),
                );
                if ui.add_enabled(!current.eq_ignore_ascii_case(&sel), egui::Button::new(crate::tl!("Use for this layout"))).clicked() {
                    action = Some(("pagesetup", json!({ "layout": name, "plotStyleTable": sel })));
                }
                let mut s = *show;
                if ui.checkbox(&mut s, crate::tl!("Display plot styles")).changed() {
                    action = Some(("pagesetup", json!({ "layout": name, "displayPlotStyles": s })));
                }
            });
        }
        if let Some(current) = &model_table {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(crate::tf!("Model: {table}", table = if current.is_empty() { crate::i18n::t("None") } else { current.as_str() }))
                        .color(t.text_dim),
                );
                if ui.add_enabled(!current.eq_ignore_ascii_case(&sel), egui::Button::new(crate::tl!("Use for Model"))).clicked() {
                    action = Some(("pagesetup", json!({ "layout": "Model", "plotStyleTable": sel })));
                }
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!busy,egui::Button::new(crate::tl!("Import JSON into drawing..."))).clicked(){
                action=Some(("plotstyle.import",Value::Null));
            }
            if ui.add_enabled(!busy && table.is_some(),egui::Button::new(crate::tl!("Export JSON..."))).clicked(){
                let args = json!({"action":"save","name":shown_sel,"where":shown_place});
                action=Some(("plotstyle.export",args));
            }
        });
        let Some(table) = &table else {
            ui.label(crate::tl!("No plot style tables."));
            return;
        };
        let named = !table.is_color_dependent();
        if docked {
            if let Ok(doc) = app.session.state() {
                edits = grid::show(ui, table, &linetypes, d, (doc.uid, doc.revision), shown_place);
            }
        } else {
            egui::ScrollArea::vertical().id_salt("pstyle_rows").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("pstyle_grid").striped(true).num_columns(if named { 7 } else { 6 }).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                    for h in [
                        crate::tl!("Plot style"),
                        crate::tl!("Color"),
                        crate::tl!("Grayscale"),
                        crate::tl!("Screening"),
                        crate::tl!("Linetype"),
                        crate::tl!("Lineweight"),
                    ] {
                        ui.label(RichText::new(h).strong());
                    }
                    if named {
                        ui.label("");
                    }
                    ui.end_row();
                    for st in &table.styles {
                        let style = |k: &str, v: Value| json!({ "name": st.name, k: v });
                        ui.label(&st.name);
                        ui.horizontal(|ui| {
                            let mut object = st.color.is_none();
                            if ui.checkbox(&mut object, crate::tl!("Object")).changed() {
                                action = set(&table.name, style("color", if object { Value::Null } else { json!("#000000") }));
                            }
                            if let Some(c) = st.color {
                                let mut rgb = [c.0, c.1, c.2];
                                if ui.color_edit_button_srgb(&mut rgb).changed() {
                                    action = set(&table.name, style("color", json!(cadcraft_color::Rgb(rgb[0], rgb[1], rgb[2]).hex())));
                                }
                            }
                        });
                        // Each cell is named by its column and its style, as a screen reader needs both.
                        let cell = |column: &str| format!("{column} {}", st.name);
                        let mut gray = st.grayscale;
                        if ui.checkbox(&mut gray, "").accessible_name(cell(crate::tl!("Grayscale"))).changed() {
                            action = set(&table.name, style("grayscale", json!(gray)));
                        }
                        let mut screen = st.screening.min(100);
                        if ui.add(egui::DragValue::new(&mut screen).range(0..=100).suffix(" %")).accessible_name(cell(crate::tl!("Screening"))).changed() {
                            action = set(&table.name, style("screening", json!(screen)));
                        }
                        let lt = st.linetype.clone().unwrap_or_else(|| crate::tl!("Use object linetype").to_string());
                        let linetype = egui::ComboBox::from_id_salt(("pstyle_lt", &st.name)).selected_text(lt).width(140.0).show_ui(ui, |ui| {
                            if ui.selectable_label(st.linetype.is_none(), crate::tl!("Use object linetype")).clicked() {
                                action = set(&table.name, style("linetype", Value::Null));
                            }
                            for n in &linetypes {
                                if ui.selectable_label(st.linetype.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(n)), n).clicked() {
                                    action = set(&table.name, style("linetype", json!(n)));
                                }
                            }
                        });
                        linetype.response.accessible_name(cell(crate::tl!("Linetype")));
                        let lw = st
                            .lineweight
                            .map(|w| format!("{:.2} mm", f64::from(w) / 100.0))
                            .unwrap_or_else(|| crate::tl!("Use object lineweight").to_string());
                        let lineweight = egui::ComboBox::from_id_salt(("pstyle_lw", &st.name)).selected_text(lw).width(140.0).show_ui(ui, |ui| {
                            if ui.selectable_label(st.lineweight.is_none(), crate::tl!("Use object lineweight")).clicked() {
                                action = set(&table.name, style("lineweight", Value::Null));
                            }
                            for mm in LINEWEIGHTS {
                                let hundredths = (mm * 100.0).round() as u16;
                                if ui.selectable_label(st.lineweight == Some(hundredths), format!("{mm:.2} mm")).clicked() {
                                    action = set(&table.name, style("lineweight", json!(mm)));
                                }
                            }
                        });
                        lineweight.response.accessible_name(cell(crate::tl!("Lineweight")));
                        if named {
                            let normal = st.name.eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE);
                            if ui.add_enabled(!normal, egui::Button::new(crate::tl!("Remove"))).clicked() {
                                action = Some(("stylesmanager", json!({ "action": "set", "name": table.name, "removeStyle": st.name })));
                            }
                        }
                        ui.end_row();
                    }
                });
            });
        }
        if named {
            ui.separator();
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("New style"));
                ui.add(egui::TextEdit::singleline(&mut new_style).desired_width(160.0)).labelled_by(label.id);
                if ui.add_enabled(!new_style.trim().is_empty(), egui::Button::new(crate::tl!("Add"))).clicked() {
                    action = set(&table.name, json!({ "name": new_style.trim() }));
                    new_style.clear();
                }
            });
        }
        ui.separator();
        match &folder {
            Some(f) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(crate::tl!("Plot styles folder:")).color(t.text_faint));
                    ui.add(egui::Label::new(RichText::new(f).color(t.text_faint).monospace()).selectable(true));
                });
                if app.services.open_folder.is_some() && ui.button(crate::tl!("Open folder")).clicked() {
                    open_folder = Some(f.clone());
                }
            }
            None => {
                ui.label(RichText::new(crate::tl!("There is no plot styles folder here: tables are kept in the drawing.")).color(t.text_faint));
            }
        }
        for w in &warnings {
            ui.label(RichText::new(crate::tf!("Skipped: {why}", why = w.as_str())).color(t.text_faint));
        }
    });
    // A draft typed for the entry shown this frame stays with that entry; another one chosen
    // now starts from its own table's description next frame.
    if sel == shown_sel && place == shown_place {
        set_temp(ctx, "pstyle_desc", (sel.clone(), place.to_string(), description));
    } else {
        ctx.data_mut(|d| d.remove_temp::<(String, String, String)>(egui::Id::unique("pstyle_desc")));
    }
    set_temp(ctx, "pstyle_sel", sel);
    set_temp(ctx, "pstyle_where", place.to_string());
    // The grid's and the description's edits work on the selected entry's place.
    if shown_place != BUILTIN
        && let Some(("stylesmanager", p)) = &mut action
        && p.get("action").and_then(Value::as_str) == Some("set")
    {
        p["where"] = json!(shown_place);
    }
    set_temp(ctx, "pstyle_new", new_style);
    if let Some(dir) = open_folder
        && let Some(Err(e)) = app.services.open_folder.as_ref().map(|open| open(&dir))
    {
        app.set_status(crate::tf!("Can't open the plot styles folder: {why}", why = e.to_string()).to_string());
    }
    if !edits.is_empty() {
        let mut batch = json!({"action":"set","name":shown_sel});
        let mut styles = Vec::new();
        for edit in edits {
            if let Some(style) = edit.get("style") {
                styles.push(style.clone());
            }
            if let Some(name) = edit.get("removeStyle") {
                batch["removeStyle"] = name.clone();
            }
        }
        batch["styles"] = json!(styles);
        if shown_place != BUILTIN {
            batch["where"] = json!(shown_place);
        }
        let _ = app.run("stylesmanager", batch);
    }
    action
}

#[cfg(test)]
mod rgb_tests {
    use super::*;
    use cadcraft_color::{Color, Rgb};
    use cadcraft_doc::EntityKind;
    use cadcraft_doc::{Common, Line, Space};
    use cadcraft_geom::Vec3;

    #[test]
    fn exact_rgb_style_reaches_the_preview_and_export() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        for (x, rgb) in [(0., Rgb(52, 120, 182)), (20., Rgb(52, 120, 183))] {
            app.session
                .doc_mut()
                .unwrap()
                .add(
                    &Space::Model,
                    Common { color: Color::True(rgb), ..Default::default() },
                    EntityKind::Line(Line { a: Vec3::new(x, 0., 0.), b: Vec3::new(x + 10., 10., 0.) }),
                )
                .unwrap();
        }
        let (_, names) = grid::drawing_colors(app.session.doc().unwrap());
        assert!(names.contains("#3478B6") && names.contains("#3478B7"));
        let table = cadcraft_doc::DEFAULT_CTB;
        use egui_kittest::kittest::Queryable;
        route(&mut app, "stylesmanager", &Value::Null).unwrap().unwrap();
        assert!(app.ui.docking.layout().contains(&crate::docking::Panel::PlotStyles));
        let mut h = egui_kittest::Harness::builder().with_accessibility_check(false).with_size(egui::vec2(1600., 800.)).build_ui_state(
            |ui, app: &mut CadApp| {
                set_temp(ui.ctx(), "pstyle_sel", cadcraft_doc::DEFAULT_CTB.to_owned());
                panel(app, ui);
            },
            app,
        );
        h.get_by_label("Show only used colors").click();
        h.run();
        h.get_by_label("Grayscale #3478B6").click();
        h.run();
        let app = h.state_mut();
        let edited = cadcraft_doc::plot_style_table(app.session.doc().unwrap(), table).unwrap();
        assert!(edited.by_name("#3478B6").unwrap().grayscale);
        assert!(edited.by_name("#3478B7").is_none());
        app.run(
            "stylesmanager",
            json!({"action":"set","name":table,"style":{"name":"#3478B6","color":"#bf1460","grayscale":false,"lineweight":1.0}}),
        )
        .unwrap();
        let d = app.session.doc().unwrap();
        let preview = cadcraft_io::plotter::plot(d, &Space::Model, &json!({"output":"png","plotStyleTable":table,"resolution":100})).unwrap();
        assert!(image::load_from_memory(&preview).unwrap().into_rgb8().pixels().any(|p| p.0 == [191, 20, 96]));
        let pdf = cadcraft_io::plotter::plot(d, &Space::Model, &json!({"output":"pdf","plotStyleTable":table,"lineweights":true})).unwrap();
        let (printed, _) = cadcraft_io::pdf_read::read_json(&pdf, &json!({})).unwrap();
        let (_, colors) = grid::drawing_colors(&printed);
        assert!(colors.contains("#BF1460") && colors.contains("#3478B7"), "{colors:?}");
        let bytes = cadcraft_io::plotter::plot(d, &Space::Model, &json!({"output":"svg","plotStyleTable":table})).unwrap();
        let svg = String::from_utf8(bytes).unwrap().to_lowercase();
        assert!(svg.contains("#bf1460") && svg.contains("#3478b7") && !svg.contains("#3478b6"), "{svg}");
        let layout = Space::Paper(d.layouts[0].name.clone());
        app.session
            .doc_mut()
            .unwrap()
            .add(
                &layout,
                Common { color: Color::True(Rgb(52, 120, 182)), ..Default::default() },
                EntityKind::Line(Line { a: Vec3::new(20., 20., 0.), b: Vec3::new(40., 40., 0.) }),
            )
            .unwrap();
        app.session.doc_mut().unwrap().layouts[0].page.show_plot_styles = false;
        let bytes = cadcraft_io::plotter::plot(app.session.doc().unwrap(), &layout, &json!({"output":"svg","plotStyleTable":table})).unwrap();
        let svg = String::from_utf8(bytes).unwrap().to_lowercase();
        assert!(svg.contains("#3478b6") && !svg.contains("#bf1460"), "{svg}");

        app.session.doc_mut().unwrap().layouts[0].page.show_plot_styles = true;
        let bytes = cadcraft_io::plotter::plot(app.session.doc().unwrap(), &layout, &json!({"output":"svg","plotStyleTable":table})).unwrap();
        let svg = String::from_utf8(bytes).unwrap().to_lowercase();
        assert!(svg.contains("#bf1460") && !svg.contains("#3478b6"), "{svg}");
        app.run("stylesmanager", json!({"action":"set","name":table,"removeStyle":"#3478b6"})).unwrap();
        let restored = cadcraft_doc::plot_style_table(app.session.doc().unwrap(), table).unwrap();
        assert_eq!(restored.styles.len(), cadcraft_doc::CTB_STYLES);
    }
}
