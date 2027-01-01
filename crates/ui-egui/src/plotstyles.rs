//! Plot Style Manager (STYLESMANAGER): the plot style tables the drawing can use (the user's
//! plot style folder, the drawing's own and the built-in ones), a table's styles in an editable
//! grid, the current layout's table and "Display plot styles" (in Model, Model's table), and
//! windows to create, rename and delete tables.
//!
//! The dialog reads the drawing and changes it only through STYLESMANAGER and PAGESETUP
//! (`app.run`), so every edit is scriptable. Changes to the drawing are undoable; changes to the
//! folder's files are written at once.

use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props, Show, ShowContainer};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::runtime::focus::Initial;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::text::TextField;
use egui::vec2;
use serde_json::{Value, json};

use crate::{CadApp, Pick};
mod grid;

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

/// A description being typed: the drawing it is typed in, the table's name and place, and the text.
type Draft = (egui::Id, String, String, String);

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
        set_temp(
            ctx,
            POP,
            Pop::New(NewForm { drawing: Some(crate::palettes::drawing_id(app)), folder: has_folder, assign: Some(assign), ..NewForm::default() }),
        );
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
        /// The drawing the window was opened in ([`crate::palettes::drawing_id`]).
        drawing: Option<egui::Id>,
        from: String,
        to: String,
        /// The folder's file rather than the drawing's table.
        folder: bool,
        error: String,
    },
    Replace {
        name: String,
        text: String,
        /// The drawing the question was asked in ([`crate::palettes::drawing_id`]): the Block
        /// Editor's copy of a drawing keeps its ID, and its tables, until BCLOSE.
        drawing: egui::Id,
        /// The drawing's table of that name when the question was asked: replacing a table that
        /// has changed since is not what was confirmed.
        existing: Option<cadcraft_doc::PlotStyleTable>,
    },
    Delete {
        /// The drawing the question was asked in ([`crate::palettes::drawing_id`]).
        drawing: egui::Id,
        name: String,
        folder: bool,
    },
}

/// The New plot style table window's fields.
#[derive(Clone, Default)]
struct NewForm {
    /// The drawing the window was opened in ([`crate::palettes::drawing_id`]).
    drawing: Option<egui::Id>,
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

/// Height of the style grid in the dialog, in points.
const DIALOG_GRID_HEIGHT: f32 = 330.0;

/// Lineweights offered for a style, in millimetres.
const LINEWEIGHTS: [f64; 12] = [0.0, 0.09, 0.13, 0.18, 0.25, 0.3, 0.35, 0.5, 0.7, 1.0, 1.4, 2.11];

/// A command to run after the dialog is drawn.
type Action = Option<(&'static str, Value)>;

/// The manager, shown as dialog `name`: `stylesmanager`, or `stylesmanager:<dialog>` when it was
/// opened from that dialog's plot style table menu ([`open_from`]), which comes back when it closes.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let mut action = None;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Plot Style Manager"),
        Dialog::new(crate::tl!("Plot Style Manager")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(760., 640.))),
        |ui| {
            action = content(app, ctx, ui, Some(DIALOG_GRID_HEIGHT));
        },
    );
    finish(app, ctx, name, open, action);
}

pub fn panel(app: &mut CadApp, ui: &mut egui::Ui) {
    if app.ui.dialog.as_deref().is_some_and(|n| n.starts_with("stylesmanager")) {
        Text::new(crate::tl!("Editing plot styles in the dialog.")).show(ui);
        return;
    }
    let ctx = ui.ctx().clone();
    let action = egui::ScrollArea::vertical().id_salt("plot_panel").show(ui, |ui| content(app, &ctx, ui, None)).inner;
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
                                drawing: crate::palettes::drawing_id(app),
                                existing: drawing_table(app, name),
                            },
                        );
                    } else if let Some(name) = result["name"].as_str() {
                        ctx.data_mut(|d| d.remove::<Draft>(egui::Id::unique("pstyle_desc")));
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
            (Pop::Rename { drawing, from, to, folder, .. }, Err(e)) => set_temp(ctx, POP, Pop::Rename { drawing, from, to, folder, error: e }),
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
                    ctx.data_mut(|d| d.remove::<Draft>(egui::Id::unique("pstyle_desc")));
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

/// The drawing's own table called `name` (case-insensitive), not a built-in or folder one.
fn drawing_table(app: &CadApp, name: &str) -> Option<cadcraft_doc::PlotStyleTable> {
    app.session.doc().ok()?.plot_style_tables.iter().find(|t| t.name.eq_ignore_ascii_case(name)).cloned()
}

/// The New, Rename or Delete window over the manager. Keep the submitted form until
/// the manager has run its command, so an error can reopen it with the fields intact.
fn pop_window(app: &mut CadApp, ctx: &egui::Context) -> Action {
    let mut next = temp::<Pop>(ctx, POP).unwrap_or_default();
    // A table can be created or renamed only in the drawing where the prompt opened.
    let here = crate::palettes::drawing_id(app);
    if matches!(&next, Pop::New(NewForm { drawing, .. }) | Pop::Rename { drawing, .. } if *drawing != Some(here)) {
        set_temp(ctx, POP, Pop::None);
        return None;
    }
    // Confirmation belongs to the drawing and table displayed when the prompt opened.
    if let Pop::Delete { drawing, .. } | Pop::Replace { drawing, .. } = &next
        && (*drawing != here || matches!(&next, Pop::Replace { name, existing, .. } if drawing_table(app, name) != *existing))
    {
        set_temp(ctx, POP, Pop::None);
        return None;
    }
    let (title, label, role, ready) = match &next {
        Pop::Replace { name, .. } => (format!("{} {}?", crate::tl!("Replace"), name), crate::tl!("Replace"), DialogRole::Destructive, true),
        Pop::None => return None,
        Pop::New(f) => (crate::tl!("New plot style table").to_string(), crate::tl!("Create"), DialogRole::Accept, !f.name.trim().is_empty()),
        Pop::Rename { from, to, .. } => {
            (crate::tf!("Rename {name}", name = from.as_str()), crate::tl!("Rename"), DialogRole::Accept, !to.trim().is_empty())
        }
        Pop::Delete { name, .. } => (crate::tf!("Delete {name}?", name = name.as_str()), crate::tl!("Delete"), DialogRole::Destructive, true),
    };
    let has_folder = cadcraft_engine::cmd::plotstyle_folder::location().is_some();
    // A type change switches the source list immediately, without looking up tables
    // again each time the dialog measures its fields.
    let mut sources: [Vec<_>; 2] = std::array::from_fn(|_| vec![Entry::new(String::new(), crate::tl!("No table: object properties"))]);
    if matches!(next, Pop::New(_))
        && let Ok(doc) = app.session.doc()
    {
        for name in cadcraft_doc::plot_style_table_names(doc) {
            if let Some(table) = cadcraft_doc::plot_style_table(doc, &name) {
                let named = !table.is_color_dependent();
                sources[usize::from(named)].push(Entry::new(table.name.clone(), table.name));
            }
        }
    }
    let mut host = egui::Ui::new(ctx.clone(), egui::Id::unique("cc_pstyle_pop"), egui::UiBuilder::new());
    let editing = role == DialogRole::Accept;
    let enabled = std::cell::Cell::new(ready);
    let shown = Dialog::prompt(title)
        .initial_focus(if editing { Initial::Field } else { Initial::Keep })
        .opened(Bind::given(true))
        .close_on_enter(editing && ready)
        .buttons([FooterButton::new(label, role).enabled(ready), FooterButton::new(crate::tl!("Cancel"), DialogRole::Cancel)])
        .settle_buttons(|_, buttons| buttons[0].set_enabled(enabled.get()))
        .show(&mut host, |ui, _| {
            let error = match &mut next {
                Pop::None | Pop::Replace { .. } => return,
                Pop::New(f) => {
                    new_table_fields(ui, &sources, f, has_folder);
                    enabled.set(!f.name.trim().is_empty());
                    &f.error
                }
                Pop::Rename { to, folder, error, .. } => {
                    Field::new(crate::tl!("New name")).show(ui, |ui, _| {
                        TextField::new(crate::tl!("New name"), Bind::bound(to)).limit(None).width_chars(30).keeps_on_escape().show(ui);
                    });
                    enabled.set(!to.trim().is_empty());
                    let what = if *folder {
                        crate::tl!("Only the file is renamed: drawings that keep a copy of the table keep its old name.")
                    } else {
                        crate::tl!("This drawing's layouts that use the table follow the new name.")
                    };
                    Text::new(what).shade(Shade::Muted).show(ui);
                    &*error
                }
                Pop::Delete { folder, .. } => {
                    let what = if *folder {
                        crate::tl!("The file is removed from the plot styles folder. Undo doesn't bring it back. Drawings that keep a copy of the table still plot with it.")
                    } else {
                        crate::tl!("The table is removed from this drawing. Undo brings it back.")
                    };
                    Text::new(what).shade(Shade::Muted).show(ui);
                    return;
                }
            };
            if !error.is_empty() {
                Text::new(error.clone()).tone(craft::theme::variant::Tone::Bad).show(ui);
            }
        });
    let action = if shown.output.picked == Some(0) && enabled.get() {
        table_action(app, ctx, &mut next, has_folder)
    } else {
        if shown.output.closed.is_some() {
            next = Pop::None;
        }
        None
    };
    set_temp(ctx, POP, next);
    action
}

fn new_table_fields(ui: &mut egui::Ui, sources: &[Vec<Entry<String>>; 2], f: &mut NewForm, has_folder: bool) {
    FieldGroup::new(crate::tl!("New plot style table")).show(ui, |ui, _| {
        Field::new(crate::tl!("Name")).show(ui, |ui, _| {
            TextField::new(crate::tl!("Name"), Bind::bound(&mut f.name)).limit(None).width_chars(28).placeholder("studio").keeps_on_escape().show(ui);
        });
        Field::new(crate::tl!("Type")).show(ui, |ui, _| {
            let group = RadioGroup::new(crate::tl!("Type"), Bind::bound(&mut f.named)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Radio::new(false).label(crate::tl!("Color-dependent (.ctb): a style for each color")).show(ui);
                    Radio::new(true).label(crate::tl!("Named (.stb): styles that layers and objects name")).show(ui);
                });
            });
            if group.output.response.changed() {
                f.from.clear();
                f.from_where = None;
            }
        });
        Field::new(crate::tl!("Start from")).show(ui, |ui, _| {
            let entries = &sources[usize::from(f.named)];
            let from = f.from.clone();
            let selected = crate::framework::select(crate::tl!("Start from"), Bind::bound(&mut f.from), entries).unlisted_label(from).show(ui);
            if selected.events.committed().is_some() {
                f.from_where = None;
            }
        });
        Field::new(crate::tl!("Description")).show(ui, |ui, _| {
            TextField::new(crate::tl!("Description"), Bind::bound(&mut f.description)).limit(None).width_chars(28).keeps_on_escape().show(ui);
        });
        Field::new(crate::tl!("Save in")).show(ui, |ui, _| {
            RadioGroup::new(crate::tl!("Save in"), Bind::bound(&mut f.folder)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Radio::new(true).label(crate::tl!("Plot styles folder: every drawing can use it")).enabled(has_folder).show(ui);
                    Radio::new(false).label(crate::tl!("This drawing only")).show(ui);
                });
            });
        });
    });
}

fn table_action(app: &CadApp, ctx: &egui::Context, form: &mut Pop, has_folder: bool) -> Action {
    let params = match form {
        Pop::None => return None,
        Pop::New(f) => {
            let mut p = json!({
                "action": "new",
                "name": f.name.trim(),
                "kind": if f.named { "named" } else { "colorDependent" },
                "description": f.description.trim(),
                "where": if f.folder && has_folder { FOLDER } else { DRAWING },
            });
            if f.assign.is_some() {
                // The table is used at once. A folder table can't take a name the drawing holds.
                p["freeInDrawing"] = json!(true);
            }
            if !f.from.is_empty() {
                p["from"] = json!(f.from);
                if let Some(w) = f.from_where {
                    p["fromWhere"] = json!(w);
                }
            }
            f.error.clear();
            p
        }
        Pop::Rename { from, to, folder, error, .. } => {
            error.clear();
            let place = if *folder { FOLDER } else { DRAWING };
            let mut p = json!({ "action": "rename", "name": from, "to": to.trim(), "where": place });
            // The Plot dialog follows its folder table's new name unless the drawing
            // holds a table of the old name. In that case it stays on the drawing's table.
            let drawing_holds_it = app.session.doc().is_ok_and(|d| d.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(from.trim())));
            let for_plot = *folder
                && !drawing_holds_it
                && matches!(app.ui.dialog.as_deref(), Some("stylesmanager:plot" | "stylesmanager:exportpdf"))
                && crate::managers::plot_dialog_table(ctx).is_some_and(|t| t.trim().eq_ignore_ascii_case(from.trim()));
            if for_plot {
                p["freeInDrawing"] = json!(true);
            }
            p
        }
        Pop::Replace { text, .. } => json!({"action":"load","where":DRAWING,"text":text}),
        Pop::Delete { name, folder, .. } => json!({ "action": "delete", "name": name, "where": if *folder { FOLDER } else { DRAWING } }),
    };
    Some(("stylesmanager", params))
}

/// Plot Style Manager window; returns the command (`stylesmanager` or `pagesetup`) to run after drawing.
/// `grid_height`: the height of the style grid when the window around it has none of its own (the
/// dialog: a grid that took all the height it is offered would grow the window each frame).
fn content(app: &mut CadApp, ctx: &egui::Context, ui: &mut egui::Ui, grid_height: Option<f32>) -> Action {
    let Ok(d) = app.session.doc() else {
        Text::new(crate::tl!("Open a drawing first.")).show(ui);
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
    // share a name, and so can the tables of two drawings, so the draft is kept with all three.
    // It goes on from a built-in table to the copy the first edit keeps in the drawing (a drag in
    // the grid leaves the field focused), unless that copy's description is a different one.
    let drawing = crate::palettes::drawing_id(app);
    let (shown_sel, shown_place) = (sel.clone(), place);
    let mut description = temp::<Draft>(ctx, "pstyle_desc")
        .filter(|(of, n, w, _)| {
            let copied = || {
                *w == BUILTIN
                    && place == DRAWING
                    && table.as_ref().zip(cadcraft_doc::PlotStyleTable::builtin(&sel)).is_some_and(|(x, b)| x.description == b.description)
            };
            *of == drawing && n.eq_ignore_ascii_case(&sel) && (*w == place || copied())
        })
        .map(|(_, _, _, v)| v)
        .unwrap_or_else(|| table.as_ref().map(|x| x.description.clone()).unwrap_or_default());
    let busy = !matches!(temp::<Pop>(ctx, POP).unwrap_or_default(), Pop::None);
    let linetypes: Vec<String> =
        d.linetypes.iter().map(|l| l.name.clone()).filter(|n| !n.eq_ignore_ascii_case("ByLayer") && !n.eq_ignore_ascii_case("ByBlock")).collect();
    let mut new_style = temp::<(egui::Id, String)>(ctx, "pstyle_new").filter(|(of, _)| *of == drawing).map(|(_, v)| v).unwrap_or_default();
    let mut open_folder: Option<String> = None;
    let mut action: Action = None;
    let set = |table: &str, style: Value| Some(("stylesmanager", json!({ "action": "set", "name": table, "style": style })));
    ui.scope(|ui| {
        Row::new().wrap(true).show(ui,|ui,_| {
                let table_label = Text::new(crate::tl!("Plot style table")).show(ui);
                let shown = format!("{sel}  ({})", source(place));
                let choices = entries.iter().map(|(n, w)| Entry::new((n.clone(), *w), format!("{n}  ({})", source(w)))).collect::<Vec<_>>();
                let picker = if grid_height.is_none() {
                    crate::framework::show_palette_select(ui, "plot_style_table", |ui, epoch| {
                        crate::framework::select(crate::tl!("Plot style table"), Bind::given((sel.clone(), place)), &choices)
                            .id_salt(("plot_style_table", epoch))
                            .unlisted_label(shown.clone())
                            .show(ui)
                    })
                } else {
                    crate::framework::select(crate::tl!("Plot style table"), Bind::given((sel.clone(), place)), &choices)
                        .unlisted_label(shown)
                        .show(ui)
                };
                if let Some((n, w)) = picker.events.committed() {
                    sel = n.clone();
                    place = *w;
                }
                if !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
                    picker.response.labelled_by(table_label.id);
                }
                let named_sel = table.as_ref().is_some_and(|x| !x.is_color_dependent());
                if Button::new(crate::tl!("New...")).enabled(!busy).show(ui).clicked() {
                    set_temp(
                        ctx,
                        POP,
                        Pop::New(NewForm {
                            drawing: Some(drawing),
                            named: named_sel,
                            from: sel.clone(),
                            from_where: (place != BUILTIN).then_some(place),
                            folder: folder.is_some(),
                            ..NewForm::default()
                        }),
                    );
                }
                if Button::new(crate::tl!("Rename...")).enabled(!busy && (in_folder || in_drawing)).show(ui).clicked() {
                    set_temp(ctx, POP, Pop::Rename { drawing: Some(drawing), from: sel.clone(), to: sel.clone(), folder: in_folder, error: String::new() });
                }
                if Button::new(crate::tl!("Delete...")).enabled(!busy && (in_folder || in_drawing)).show(ui).clicked()
                    && app.session.state().is_ok()
                {
                    set_temp(ctx, POP, Pop::Delete { drawing, name: sel.clone(), folder: in_folder });
                }
            });
            let where_text = if in_folder {
                crate::tl!(
                    "Saved in the plot styles folder. A layout that chooses it takes a copy into the drawing; later changes to the file don't reach that copy."
                )
            } else if also_in_folder {
                crate::tl!("Kept in this drawing, which plots with it. The plot styles folder has a file of the same name, listed apart.")
            } else if in_drawing {
                crate::tl!("Kept in this drawing only.")
            } else {
                crate::tl!("A built-in table: editing it keeps an edited copy in the drawing.")
            };
            Text::new(where_text.to_string()).shade(Shade::Muted).show(ui);
            Row::new().show(ui,|ui,_| {
                let l = Text::new(crate::tl!("Description")).show(ui);
                let r = TextField::new(crate::tl!("Description"), Bind::bound(&mut description))
                    .limit(None)
                    .width_chars(49)
                    .id_salt(("plot_description", drawing, &shown_sel, in_folder))
                    .submits()
                    .enabled(table.is_some())
                    .show(ui);
                r.response.labelled_by(l.id);
                let done = r.events.committed().is_some()
                    && sel == shown_sel
                    && place == shown_place
                    && table.as_ref().is_some_and(|x| x.description != description);
                if done {
                    action = Some(("stylesmanager", json!({ "action": "set", "name": sel, "description": description })));
                }
            });
            if let Some((name, current, show)) = &layout {
                Row::new().show(ui,|ui,_| {
                    Text::new(crate::tf!(
                            "Layout {name}: {table}",
                            name = name,
                            table = if current.is_empty() { crate::i18n::t("None") } else { current.as_str() }
                        )).shade(Shade::Muted).show(ui);
                    if Button::new(crate::tl!("Use for this layout")).enabled(!current.eq_ignore_ascii_case(&sel)).show(ui).clicked() {
                        action = Some(("pagesetup", json!({ "layout": name, "plotStyleTable": sel })));
                    }
                    let mut s = *show;
                    if Checkbox::new(Bind::bound(&mut s)).label(crate::tl!("Display plot styles")).show(ui).response.changed() {
                        action = Some(("pagesetup", json!({ "layout": name, "displayPlotStyles": s })));
                    }
                });
            }
            if let Some(current) = &model_table {
                Row::new().show(ui,|ui,_| {
                    Text::new(crate::tf!(
                            "Model: {table}",
                            table = if current.is_empty() { crate::i18n::t("None") } else { current.as_str() }
                        )).shade(Shade::Muted).show(ui);
                    if Button::new(crate::tl!("Use for Model")).enabled(!current.eq_ignore_ascii_case(&sel)).show(ui).clicked() {
                        action = Some(("pagesetup", json!({ "layout": "Model", "plotStyleTable": sel })));
                    }
                });
            }
            crate::dialogs::rule(ui);
        Row::new().wrap(true).show(ui,|ui,_| {
            if Button::new(crate::tl!("Import JSON into drawing...")).enabled(!busy).show(ui).clicked(){
                action=Some(("plotstyle.import",Value::Null));
            }
            if Button::new(crate::tl!("Export JSON...")).enabled(!busy && table.is_some()).show(ui).clicked(){
                let args = json!({"action":"save","name":shown_sel,"where":shown_place});
                action=Some(("plotstyle.export",args));
            }
        });
        let Some(table) = &table else {
            Text::new(crate::tl!("No plot style tables.")).show(ui);
            return;
        };
        let named = !table.is_color_dependent();
        // The same editor in the dialog and in the dock: it also lists the exact colours the
        // drawing uses that the table has no entry for yet. Its widgets, and what is picked in them
        // but not yet applied, belong to this drawing and to the folder or not: two drawings, or a
        // drawing and the folder, can have tables and styles of the same names. A built-in table and
        // the drawing's copy of it are never listed together and share them, as the first edit makes
        // that copy while a value may still be being typed or dragged.
        if let Ok(doc) = app.session.state() {
            // Keep the folder and the new-style row visible when the dialog is
            // resized or the table controls wrap. The dock sizes its own grid.
            let height = grid_height.map(|limit| {
                let footer = 96.0 + if named { 40.0 } else { 0.0 } + if app.services.open_folder.is_some() { 30.0 } else { 0.0 };
                (ui.clip_rect().bottom() - ui.cursor().top() - footer).clamp(120.0, limit)
            });
            let key = (doc.uid, doc.revision);
            edits = ui.push_id((drawing, in_folder), |ui| grid::show(ui, table, &linetypes, d, key, in_folder, height)).inner;
        }
        if named {
            crate::dialogs::rule(ui);
            Row::new().show(ui,|ui,_| {
                let label = Text::new(crate::tl!("New style")).show(ui);
                TextField::new(crate::tl!("New style"),Bind::bound(&mut new_style)).id_salt(("pstyle_new_edit", drawing)).limit(None).width_chars(20).show(ui).response.labelled_by(label.id);
                if Button::new(crate::tl!("Add")).enabled(!new_style.trim().is_empty()).show(ui).clicked() {
                    action = set(&table.name, json!({ "name": new_style.trim() }));
                    new_style.clear();
                }
            });
        }
        crate::dialogs::rule(ui);
        match &folder {
            Some(f) => {
                Row::new().wrap(true).show(ui,|ui,_| {
                    Text::new(crate::tl!("Plot styles folder:")).shade(Shade::Faint).show(ui);
                    craft::ui::text::SelectableText::new(crate::tl!("Plot styles folder:"), f).mono().show(ui);
                });
                if app.services.open_folder.is_some() && Button::new(crate::tl!("Open folder")).show(ui).clicked() {
                    open_folder = Some(f.clone());
                }
            }
            None => {
                Text::new(crate::tl!("There is no plot styles folder here: tables are kept in the drawing.")).shade(Shade::Faint).show(ui);
            }
        }
        for w in &warnings {
            Text::new(crate::tf!("Skipped: {why}", why = w.as_str())).shade(Shade::Faint).show(ui);
        }
    });
    // A draft typed for the entry shown this frame stays with that entry; another one chosen
    // now starts from its own table's description next frame.
    if sel == shown_sel && place == shown_place {
        set_temp(ctx, "pstyle_desc", (drawing, sel.clone(), place.to_string(), description));
    } else {
        ctx.data_mut(|d| d.remove::<Draft>(egui::Id::unique("pstyle_desc")));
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
    set_temp(ctx, "pstyle_new", (drawing, new_style));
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
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_accessibility_check(false)
            .with_size(egui::vec2(1600., 800.))
            .build_ui_state(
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
