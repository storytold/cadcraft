//! The Edit Block Definition dialog: BEDIT typed or started from a menu or the Tool Sets with no
//! block reference selected. It lists the drawing's blocks with a preview and description; a name
//! no block has yet starts a new block. OK runs BEDIT with that name; the dialog itself never
//! changes the drawing. In the Block Editor it switches to the block chosen, first asking whether
//! to save the changes not saved yet. JSON calls (`bedit {name}`) and a selected block reference
//! skip it.

use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer as _};
use craft::ui::layout_components::Row;
use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_engine::blockedit::CURRENT_DRAWING;
use cadcraft_engine::doc::{Drawing, EntityKind};
use cadcraft_geom::Vec2;
use cadcraft_render::DisplayList;
use craft::ui::buttons::Button;
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::text::TextField;
use egui::{Stroke, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::canvas::Xf;
use crate::theme::Tokens;

/// The dialog's state while it is open.
#[derive(Default)]
pub struct State {
    /// "Block to create or edit".
    pub name: String,
    /// Why the last OK failed, shown until the name changes.
    pub error: Option<String>,
    /// OK in the Block Editor with changes not saved: asking whether to save them first.
    pub ask_save: bool,
    /// The preview of the block named, for (drawing uid, revision, block name).
    preview: Option<((u64, u64, String), Arc<DisplayList>)>,
}

/// The blocks the dialog offers: named blocks that aren't external references, sorted by name.
pub fn editable_blocks(d: &Drawing) -> Vec<String> {
    let mut names: Vec<String> =
        d.blocks.values().filter(|b| !b.anonymous && !b.name.starts_with('*') && b.xref_path.is_none()).map(|b| b.name.clone()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    // The drawing itself comes first, as in AutoCAD.
    names.insert(0, CURRENT_DRAWING.to_string());
    names
}

/// Opening a drawing with authoring elements (a dynamic block's own drawing) asks whether to
/// open it in the Block Editor, as AutoCAD does: Yes edits the drawing itself in the Block
/// Editor, No opens it as usual, Cancel closes it again.
pub fn authoring_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let name = app
        .session
        .state()
        .ok()
        .and_then(|st| st.path.clone())
        .and_then(|p| std::path::Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned()))
        .unwrap_or_else(|| crate::i18n::t("This drawing").to_string());
    let mut choice: Option<&str> = None;
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("Open in Block Editor"),
        Dialog::new(crate::tl!("Open in Block Editor")).opened(Bind::bound(open)),
        |ui| {
            ui.set_max_width(420.0);
            Text::new(format!("{name} {}", crate::i18n::t("contains authoring elements. Open in Block Editor?"))).show(ui);
            ui.add_space(8.0);
            Row::new().show(ui, |ui, _| {
                if Button::new(crate::tl!("Yes")).show(ui).clicked() {
                    choice = Some("yes");
                }
                if Button::new(crate::tl!("No")).show(ui).clicked() {
                    choice = Some("no");
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    choice = Some("cancel");
                }
            });
        },
    );
    let Some(c) = choice else { return };
    *open = false;
    let r = match c {
        "yes" => app.run("bedit", json!({ "name": CURRENT_DRAWING })).map(|_| ()),
        "cancel" => app.run("close", Value::Null).map(|_| ()),
        _ => Ok(()),
    };
    if let Err(e) = r {
        app.session.echo(e);
    }
}

/// BEDIT typed or from a menu without parameters opens the dialog, unless exactly one block
/// reference is selected (it opens at once). In the Block Editor it starts on the block edited.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "bedit" | "be") || !params.is_null() {
        return None;
    }
    let st = app.session.state().ok()?;
    let selection = st.shown_selection();
    let refs = selection.iter().filter(|h| st.doc.entity(**h).is_some_and(|e| matches!(e.kind, EntityKind::Insert(_)))).count();
    if refs == 1 && selection.len() == 1 {
        return None;
    }
    // Start on the block last edited if it is still there, else the first one.
    let names = editable_blocks(&st.doc);
    let last = st.block_editor().map(str::to_string).unwrap_or_else(|| app.bedit.name.clone());
    let name = if names.iter().any(|n| n.eq_ignore_ascii_case(&last)) { last } else { names.first().cloned().unwrap_or_default() };
    app.bedit = State { name, ..State::default() };
    app.ui.dialog = Some("bedit".into());
    Some(Ok(Value::Null))
}

/// The preview of block `name` in `d`, built once per drawing revision.
fn preview(app: &mut CadApp, name: &str) -> Option<Arc<DisplayList>> {
    let st = app.session.state().ok()?;
    let key = (st.uid, st.revision, name.to_string());
    if let Some((k, list)) = &app.bedit.preview
        && *k == key
    {
        return Some(list.clone());
    }
    // The drawing itself shows its model space.
    let entities = if name.eq_ignore_ascii_case(CURRENT_DRAWING) { &st.doc.model } else { &st.doc.block(name)?.entities };
    let rough = cadcraft_render::build_entities(&st.doc, entities.iter().map(|e| e.as_ref()), &cadcraft_render::Options::default());
    let size = rough.bounds.width().max(rough.bounds.height());
    // About half a pixel of the preview's 200 points.
    let opts = cadcraft_render::Options { tolerance: (size / 400.0).max(1e-9), ..Default::default() };
    let list =
        Arc::new(if rough.bounds.is_empty() { rough } else { cadcraft_render::build_entities(&st.doc, entities.iter().map(|e| e.as_ref()), &opts) });
    app.bedit.preview = Some((key, list.clone()));
    Some(list)
}

/// Draw `list` fitted into `rect`, or `note` when there is nothing to draw. The note is in
/// `canvas_ink`, which follows the model background it sits on (`text_dim` follows the panels).
fn draw_preview(ui: &mut egui::Ui, list: Option<&DisplayList>, note: &str) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(220.0, 170.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, t.canvas);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    match list.filter(|l| !l.bounds.is_empty() && !l.prims.is_empty()) {
        Some(l) => {
            let b = l.bounds;
            let inner = rect.shrink(12.0);
            let (w, h) = (b.width().max(1e-9), b.height().max(1e-9));
            let scale = (f64::from(inner.width()) / w).min(f64::from(inner.height()) / h);
            let xf = Xf { rect, center: Vec2::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0), scale, twist: 0.0 };
            crate::canvas::draw_list(&p, &xf, l, Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b()), crate::gpu::Weights::Off);
        }
        None => {
            p.text(rect.center(), egui::Align2::CENTER_CENTER, note, crate::theme::small(), t.canvas_ink);
        }
    }
}

/// The Edit Block Definition window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let Ok(d) = app.session.state().map(|st| st.doc.clone()) else {
        *open = false;
        return;
    };
    let names = editable_blocks(&d);
    let typed = app.bedit.name.trim().to_string();
    let existing = names.iter().find(|n| **n == typed).or_else(|| names.iter().find(|n| n.eq_ignore_ascii_case(&typed))).cloned();
    let list = existing.as_deref().and_then(|n| preview(app, n));
    let description = existing.as_deref().and_then(|n| d.block(n)).map(|b| b.description.clone()).unwrap_or_default();
    let (mut ok, mut cancel) = (false, false);
    if app.bedit.ask_save {
        save_question(app, ctx, open);
        return;
    }
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("Edit Block Definition"),
        Dialog::new(crate::tl!("Edit Block Definition")).opened(Bind::bound(open)),
        |ui| {
            let name_label = Text::new(crate::tl!("Block to create or edit")).show(ui);
            let edit = TextField::new(crate::tl!("Block to create or edit"), Bind::bound(&mut app.bedit.name))
                .limit(None)
                .width_chars(54)
                .keeps_on_escape()
                .submits()
                .show(ui);
            edit.response.labelled_by(name_label.id);
            if edit.events.value().is_some() {
                app.bedit.error = None;
            }
            if edit.submitted {
                ok = true;
            }
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                egui::Frame::new().fill(t.field).stroke(Stroke::new(1.0, t.border)).corner_radius(4.0).inner_margin(4.0).show(ui, |ui| {
                    ui.set_min_size(vec2(222.0, 250.0));
                    egui::ScrollArea::vertical().id_salt("bedit-blocks").max_height(250.0).min_scrolled_height(250.0).show(ui, |ui| {
                        ui.set_width(222.0);
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                            for n in &names {
                                let row = crate::dialogs::choice(ui, n, existing.as_deref() == Some(n.as_str()), false);
                                if row.clicks > 0 {
                                    app.bedit.name = n.clone();
                                    app.bedit.error = None;
                                }
                                if row.clicks == 2 {
                                    ok = true;
                                }
                            }
                        });
                    });
                });
                ui.vertical(|ui| {
                    Text::new(crate::tl!("Preview")).shade(Shade::Muted).show(ui);
                    let note = if typed.is_empty() {
                        String::new()
                    } else if existing.is_none() {
                        crate::tl!("New block").to_string()
                    } else {
                        String::new()
                    };
                    draw_preview(ui, list.as_deref(), &note);
                    ui.add_space(4.0);
                    Text::new(crate::tl!("Description")).shade(Shade::Muted).show(ui);
                    let text = if description.is_empty() { "—".to_string() } else { description.clone() };
                    Text::new(text).show(ui);
                });
            });
            if let Some(e) = &app.bedit.error {
                Text::new(e.to_string()).tone(Tone::Warn).show(ui);
            }
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                        cancel = true;
                    }
                    if Button::new(crate::tl!("OK")).enabled(!typed.is_empty()).show(ui).clicked() {
                        ok = true;
                    }
                });
            });
        },
    );
    if cancel || (ok && confirm(app)) {
        *open = false;
    }
}

/// In the Block Editor with changes not saved: whether to save them before switching to the
/// block chosen. Yes saves, No discards, Cancel goes back to the list.
fn save_question(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let current = app.session.state().ok().and_then(|st| st.block_editor().map(str::to_string)).unwrap_or_default();
    let mut answer: Option<Option<bool>> = None;
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("Edit Block Definition"),
        Dialog::new(crate::tl!("Edit Block Definition")).opened(Bind::given(true)).closable(false),
        |ui| {
            ui.set_max_width(420.0);
            Text::new(crate::tf!("Save changes to block \"{name}\"?", name = current)).show(ui);
            ui.add_space(8.0);
            Row::new().show(ui, |ui, _| {
                if Button::new(crate::tl!("Yes")).show(ui).clicked() {
                    answer = Some(Some(true));
                }
                if Button::new(crate::tl!("No")).show(ui).clicked() {
                    answer = Some(Some(false));
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    answer = Some(None);
                }
            });
        },
    );
    // Closing the question (⌘W) is its Cancel: back to the list.
    if !*open {
        *open = true;
        answer = Some(None);
    }
    let Some(answer) = answer else { return };
    app.bedit.ask_save = false;
    if let Some(save) = answer
        && run(app, Some(save))
    {
        *open = false;
    }
}

/// OK: open the Block Editor on the name given (a new name starts a new block). In the Block
/// Editor with changes not saved, it asks first whether to save them. Returns whether it opened;
/// if not, the dialog shows why (or asks) and stays open.
pub fn confirm(app: &mut CadApp) -> bool {
    let name = app.bedit.name.trim().to_string();
    if name.is_empty() {
        return false;
    }
    let ask = app.session.state().is_ok_and(|st| st.block_unsaved() && !st.edits_block(&name));
    if ask {
        // A block it can't switch to is refused before the question, which would trap the user.
        if let Err(e) = app.run("bedit", json!({ "name": name, "create": true, "check": true })) {
            app.bedit.error = Some(e);
            return false;
        }
        app.bedit.ask_save = true;
        return false;
    }
    run(app, None)
}

/// Run BEDIT on the name given, saving (`Some(true)`) or discarding (`Some(false)`) the Block
/// Editor's changes not saved yet. Returns whether it went through; if not, the dialog shows why.
fn run(app: &mut CadApp, save: Option<bool>) -> bool {
    let name = app.bedit.name.trim().to_string();
    let mut p = json!({ "name": name, "create": true });
    if let (Some(save), Some(o)) = (save, p.as_object_mut()) {
        o.insert("save".into(), json!(save));
    }
    match app.run("bedit", p) {
        Ok(_) => true,
        Err(e) => {
            app.bedit.error = Some(e);
            false
        }
    }
}
