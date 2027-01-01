//! Layout from Template (Insert ▸ Layout, and a layout tab's From Template...): pick a template or
//! drawing file, tick the layouts wanted when it has several, and `layout.template` adds them.

use craft::behavior::Mixed;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use egui::{RichText, vec2};
use serde_json::{Value, json};

use crate::theme::Tokens;
use crate::{CadApp, Pick};

const COMMAND: &str = "layout.template";

/// A layout the file has, as `layout.template {list: true}` reports it.
pub struct Row {
    pub name: String,
    /// Its sheet and viewports, and the name it gets here if its own is taken.
    pub about: String,
    pub on: bool,
}

/// The file chosen, while the window asks which of its layouts to add.
pub struct State {
    /// The drawing they go into (`DocState::uid`).
    uid: u64,
    path: String,
    file: String,
    rows: Vec<Row>,
    error: Option<String>,
    /// The first frame gives the window the keyboard.
    focused: bool,
}

/// Chosen from a menu or typed without parameters: the host's file dialog first. Where there is
/// none, the engine asks for the file on the command line; JSON calls run as they are.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // In the Block Editor the engine says why not, without a file to pick first.
    if id != COMMAND || !params.is_null() || app.session.state().is_ok_and(|st| st.block_editor().is_some()) {
        return None;
    }
    if app.services.no_file_system {
        // The web's picker opens what it is given as a drawing of its own.
        let hint = crate::tl!("Layout from Template needs a file system; it is not available in the browser.");
        app.session.echo(hint.to_string());
        app.set_status(hint);
        return Some(Ok(Value::Null));
    }
    // As any command from a menu: one that is running ends.
    if app.services.pick_open.is_some() && app.pending_pick.is_none() && app.session.prompting() {
        app.session.cancel();
    }
    app.pick_then(Pick::Open, |app, path| {
        // One begun while the dialog was open stays.
        if app.session.prompting() {
            return Err(crate::tl!("Another command started while the file dialog was open; choose Layout from Template again.").to_string());
        }
        let done = choose(app, path);
        if let Err(e) = &done {
            app.session.echo(e.clone());
        }
        done
    })
}

/// Add the layout of the file at `path`, or ask which when it has several.
fn choose(app: &mut CadApp, path: String) -> Result<Value, String> {
    let r = app.run(COMMAND, json!({ "path": path, "list": true }))?;
    let rows = rows_of(&r);
    if let [only] = rows.as_slice() {
        let name = only.name.clone();
        return add(app, &path, &[name]);
    }
    let uid = app.session.state().map_err(|e| e.to_string())?.uid;
    app.layout_template = Some(State { uid, path, file: text(&r, "file"), rows, error: None, focused: false });
    Ok(Value::Null)
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The rows of the window for a listing `r` of the file's layouts.
pub fn rows_of(r: &Value) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    // The command adds every layout of a name, each once, and is asked for names: a damaged file with
    // several of one name gets one row for them, which says so.
    let mut at: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut same: Vec<u64> = Vec::new();
    for l in r.get("layouts").and_then(Value::as_array).into_iter().flatten() {
        let (name, given) = (text(l, "name"), text(l, "as"));
        if let Some(i) = at.get(&name) {
            same[*i] += 1;
            continue;
        }
        let size = |k: &str| l.get(k).and_then(Value::as_f64).map(|v| (v * 10.0).round() / 10.0).unwrap_or_default();
        let viewports = l.get("viewports").and_then(Value::as_u64).unwrap_or_default();
        // A paper's name says its size.
        let paper = Some(text(l, "paper")).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("{} × {} mm", size("width"), size("height")));
        let mut about = vec![paper, crate::i18n::count(viewports, "{n} viewport", "{n} viewports")];
        if given != name {
            about.push(crate::tf!("added as {name}", name = given));
        }
        at.insert(name.clone(), rows.len());
        same.push(1);
        rows.push(Row { name, about: about.join(", "), on: rows.is_empty() });
    }
    for (row, n) in rows.iter_mut().zip(same).filter(|(_, n)| *n > 1) {
        row.about = format!("{}, {}", row.about, crate::i18n::count(n, "{n} layout of this name", "{n} layouts of this name"));
    }
    rows
}

/// Add the layouts and open the first of them.
fn add(app: &mut CadApp, path: &str, names: &[String]) -> Result<Value, String> {
    let r = app.run(COMMAND, json!({ "path": path, "layouts": names }))?;
    if let Some(first) = r.pointer("/layouts/0/name").and_then(Value::as_str) {
        app.run("layout.set", json!({ "name": first }))?;
    }
    Ok(r)
}

enum Action {
    Add,
    Cancel,
}

/// The window, while a file with several layouts waits for an answer. Cancel is what Escape does.
pub fn prompt(app: &mut CadApp, ctx: &egui::Context) {
    let Some(state) = &mut app.layout_template else { return };
    // Its drawing was closed, or another one is shown (a control request): the question is void.
    if app.session.state().ok().map(|s| s.uid) != Some(state.uid) {
        app.layout_template = None;
        return;
    }
    let t = Tokens::get();
    let mut action = None;
    crate::modal::instant(ctx, egui::Id::unique("cc_layout_template")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(crate::tl!("Layout from Template")).strong());
        ui.add_space(4.0);
        ui.label(crate::tf!("Layouts to add from {file}:", file = state.file));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            for row in &mut state.rows {
                let check = Checkbox::new(Bind::bound(&mut row.on)).label(row.name.clone()).show(ui).response;
                if !state.focused {
                    state.focused = true;
                    check.request_focus();
                }
                // Tab reaches rows below the fold.
                if check.gained_focus() {
                    check.scroll_to_me(None);
                }
                let under = egui::Frame::new().inner_margin(egui::Margin { left: 24, bottom: 4, ..egui::Margin::ZERO });
                under.show(ui, |ui| ui.label(RichText::new(&row.about).color(t.text_dim)));
            }
        });
        ui.add_space(4.0);
        let all = state.rows.iter().all(|r| r.on);
        let some = !all && state.rows.iter().any(|r| r.on);
        let mut every = if some { Mixed::Mixed } else { Mixed::Same(all) };
        if Checkbox::new(Bind::bound_mixed(&mut every)).label(crate::tl!("Select all")).show(ui).response.changed() {
            state.rows.iter_mut().for_each(|r| r.on = !all);
        }
        if let Some(e) = &state.error {
            ui.add_space(4.0);
            ui.colored_label(t.warn, e);
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Both buttons keep one size, whatever their labels.
            let button = |ui: &mut egui::Ui, mut button: Button<'_>| {
                let width = button.measure_in(ui, craft::behavior::Proposal::Ideal).x.max(84.0);
                let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), egui::Sense::hover());
                button.show_at(ui, rect).clicked()
            };
            if button(ui, Button::new(crate::tl!("OK")).enabled(all || some)) {
                action = Some(Action::Add);
            }
            if button(ui, Button::new(crate::tl!("Cancel"))) {
                action = Some(Action::Cancel);
            }
        });
        if crate::framework::escape_pressed(ui.ctx()) {
            action = Some(Action::Cancel);
        }
    });
    let Some(action) = action else { return };
    ctx.request_repaint();
    let Some(mut state) = app.layout_template.take() else { return };
    if let Action::Add = action {
        let names: Vec<String> = state.rows.iter().filter(|r| r.on).map(|r| r.name.clone()).collect();
        if let Err(e) = add(app, &state.path, &names) {
            state.error = Some(e);
            app.layout_template = Some(state);
        }
    }
}
