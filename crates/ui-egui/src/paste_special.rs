//! Paste Special (Edit menu, PASTESPEC): a window with what can be made from the clipboard. The
//! choice starts the command, which asks for the insertion point.

use cadcraft_engine::cmd::{PasteAs, paste_formats, pasted_text_lines, table};
use egui::{Key, Modifiers, RichText, vec2};
use serde_json::Value;

use crate::CadApp;
use crate::clipboard::TooLarge;
use crate::i18n::count;
use crate::theme::Tokens;

pub(crate) const COMMAND: &str = "pastespec";

/// One choice of the window.
struct Row {
    kind: PasteAs,
    /// What it makes.
    about: String,
}

/// The open window.
pub(crate) struct State {
    /// The drawing it was opened in (`DocState::uid`).
    uid: u64,
    /// The text and the picture the system clipboard held.
    text: String,
    picture: Option<egui::ColorImage>,
    /// The copy the objects are of ([`cadcraft_engine::Session::paste_expects`]).
    serial: Option<u64>,
    rows: Vec<Row>,
    chosen: usize,
    /// Why each thing on the clipboard that isn't offered is not, or why a choice did not start.
    notes: Vec<String>,
    /// The chosen row takes the keyboard in the next frame: at first, and after an arrow key.
    focus: bool,
    /// Cancel had the keyboard in the last frame: Enter is then its own.
    on_cancel: bool,
    /// Opened in this very frame by the command that an Enter may just have submitted: that Enter is
    /// not the window's. Cleared by the first frame the window is shown in.
    fresh: bool,
}

/// Chosen from a menu, by its shortcut, or typed: the system clipboard is read first. JSON calls
/// run as they are.
pub(crate) fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // With no drawing open the engine says so.
    if id != COMMAND || !params.is_null() || app.session.doc().is_err() {
        return None;
    }
    if !crate::clipboard::defer(app, COMMAND, None) {
        open(app, String::new(), None, false);
        // The Enter that submitted the command (typed, or to repeat it) is still in this frame's input.
        if let Some(state) = &mut app.paste_special {
            state.fresh = true;
        }
    }
    Some(Ok(Value::Null))
}

/// Open the window for `text` and `picture` from the system clipboard, and the copied objects. The first row is chosen, or
/// with `objects` (they are what the system clipboard holds, whatever is beside them) the objects.
pub(crate) fn open(app: &mut CadApp, text: String, picture: Option<Result<egui::ColorImage, TooLarge>>, objects: bool) {
    let Ok(uid) = app.session.state().map(|s| s.uid) else { return };
    let mut notes = Vec::new();
    let held = picture.is_some();
    let picture = picture.and_then(Result::ok).filter(|p| crate::clipboard::fits(p.size));
    if held && picture.is_none() {
        notes.push(crate::tl!("The picture on the clipboard is too large to paste.").to_string());
    }
    if !text.trim().is_empty()
        && let Err(why) = pasted_text_lines(&text)
    {
        notes.push(crate::tf!("The clipboard's text can't be pasted as text: {reason}.", reason = why));
    }
    if let Some(why) = table::tsv_over_limit(&text) {
        notes.push(crate::tf!("The clipboard's cells can't be pasted as a table: {reason}.", reason = why));
    }
    let rows: Vec<Row> = paste_formats(&app.session, Some(&text), picture.is_some())
        .into_iter()
        .map(|kind| Row { kind, about: about(app, kind, &text, picture.as_ref()) })
        .collect();
    let chosen = rows.iter().position(|r| objects && r.kind == PasteAs::Objects).unwrap_or(0);
    let serial = app.session.clipboard_source.as_ref().map(|c| c.serial);
    app.paste_special = Some(State { uid, text, picture, serial, rows, chosen, notes, focus: true, on_cancel: false, fresh: false });
}

fn label(kind: PasteAs) -> &'static str {
    match kind {
        PasteAs::Table => crate::tl!("Table"),
        PasteAs::MText => crate::tl!("Multiline Text"),
        PasteAs::Text => crate::tl!("Single Line Text"),
        PasteAs::Image => crate::tl!("Picture"),
        PasteAs::Objects => crate::tl!("Drawing Objects"),
        PasteAs::Block => crate::tl!("Block"),
        PasteAs::Original => crate::tl!("Drawing Objects at Original Coordinates"),
    }
}

/// What the choice `kind` makes of this clipboard.
fn about(app: &CadApp, kind: PasteAs, text: &str, picture: Option<&egui::ColorImage>) -> String {
    let objects = app.session.clipboard.len() as u64;
    match kind {
        PasteAs::Table => {
            let cells = table::parse_tsv(text).unwrap_or_default();
            crate::tf!("A table of {rows} × {columns} cells", rows = cells.len(), columns = cells.first().map_or(0, Vec::len))
        }
        PasteAs::MText | PasteAs::Text => {
            let lines = pasted_text_lines(text).unwrap_or_default();
            if kind == PasteAs::MText {
                count(lines.len() as u64, "One text object with {n} line", "One text object with {n} lines")
            } else {
                count(lines.iter().filter(|l| !l.is_empty()).count() as u64, "{n} text object", "{n} text objects, one for each line")
            }
        }
        PasteAs::Image => {
            let [w, h] = picture.map_or([0, 0], |p| p.size);
            crate::tf!("A picture of {width} × {height} pixels, kept in the drawing", width = w, height = h)
        }
        PasteAs::Objects => count(objects, "{n} object, as it was copied", "{n} objects, as they were copied"),
        PasteAs::Block => count(objects, "One block with the {n} object", "One block with the {n} objects"),
        PasteAs::Original => count(objects, "{n} object, where it was in its drawing", "{n} objects, where they were in their drawing"),
    }
}

enum Action {
    Paste,
    Cancel,
}

/// The window, while it is open. Cancel is what Escape does.
pub(crate) fn prompt(app: &mut CadApp, ctx: &egui::Context) {
    let Some(state) = &mut app.paste_special else { return };
    // Its drawing was closed, or another one is shown (a control request): the choice is void.
    if app.session.state().ok().map(|s| s.uid) != Some(state.uid) {
        app.paste_special = None;
        return;
    }
    let mut action = None;
    // Enter accepts from any row, so it must not press the row first. Cancel has its own Enter.
    let took = !state.rows.is_empty() && !state.on_cancel && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    // The Enter that opened the window (on a build that cannot read the clipboard first) was for the command line.
    let enter = took && !state.fresh;
    state.fresh = false;
    crate::modal::instant(ctx, egui::Id::unique("cc_paste_special")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(crate::tl!("Paste Special")).strong());
        ui.add_space(4.0);
        if state.rows.is_empty() {
            let none = if crate::clipboard::ON_DEMAND {
                crate::tl!("There is nothing on the clipboard to paste into the drawing.")
            } else {
                // The page can't read the system clipboard: what is there is not known.
                crate::tl!("Only objects copied in this window can be chosen here. Use Ctrl+V to paste text and pictures from the clipboard.")
            };
            let r = ui.label(none);
            ui.ctx().accesskit_node_builder(r.id, |node| node.set_live(egui::accesskit::Live::Polite));
        } else {
            ui.label(crate::tl!("Paste the clipboard as:"));
            ui.add_space(4.0);
            if rows(ui, state, enter) {
                action = Some(Action::Paste);
            }
        }
        for note in &state.notes {
            ui.add_space(4.0);
            let r = ui.colored_label(Tokens::get().warn, note);
            ui.ctx().accesskit_node_builder(r.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = vec2(84.0, 24.0);
            let none = state.rows.is_empty();
            if !none && ui.add(egui::Button::new(crate::tl!("OK")).min_size(size)).clicked() {
                action = Some(Action::Paste);
            }
            let cancel = ui.add(egui::Button::new(if none { crate::tl!("Close") } else { crate::tl!("Cancel") }).min_size(size));
            if none && std::mem::take(&mut state.focus) {
                cancel.request_focus();
            }
            state.on_cancel = cancel.has_focus();
            if cancel.clicked() {
                action = Some(Action::Cancel);
            }
        });
        // Where the keyboard is now: a Tab key in the same frame may have moved it to Cancel, which `on_cancel`
        // (from the layout above) knows and the last frame did not.
        if enter {
            action = Some(if state.on_cancel { Action::Cancel } else { Action::Paste });
        }
        if crate::framework::escape_pressed(ui.ctx()) {
            action = Some(Action::Cancel);
        }
    });
    let Some(action) = action else { return };
    ctx.request_repaint();
    let Some(mut state) = app.paste_special.take() else { return };
    if let Action::Paste = action
        && let Err(why) = start(app, &state)
    {
        state.notes = vec![why];
        state.focus = true;
        app.paste_special = Some(state);
    }
}

/// The choices, one tab stop each; the up and down arrows choose too. `true` when a double-click
/// accepted one.
fn rows(ui: &mut egui::Ui, state: &mut State, enter: bool) -> bool {
    let mut accepted = false;
    let step = ui.input(|i| i32::from(i.key_pressed(Key::ArrowDown)) - i32::from(i.key_pressed(Key::ArrowUp)));
    let mut focused = None;
    let moving = state.focus;
    for (i, row) in state.rows.iter().enumerate() {
        let r = ui.radio(state.chosen == i, label(row.kind));
        crate::control::record_widget(ui, &r, label(row.kind), "radio", Some(state.chosen == i));
        ui.ctx().accesskit_node_builder(r.id, |node| node.set_description(row.about.clone()));
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        if r.has_focus() {
            focused = Some(i);
        }
        if state.focus && state.chosen == i {
            state.focus = false;
            r.request_focus();
        }
        // A row an arrow key left a moment ago can still have the keyboard: the choice has moved on.
        if r.clicked() || (enter && !moving && r.has_focus()) {
            state.chosen = i;
        }
        accepted |= r.double_clicked();
        let under = egui::Frame::new().inner_margin(egui::Margin { left: 24, bottom: 6, ..egui::Margin::ZERO });
        under.show(ui, |ui| ui.label(RichText::new(&row.about).color(Tokens::get().text_dim)));
    }
    if let Some(at) = focused.filter(|_| step != 0) {
        state.chosen = if step > 0 { (at + 1).min(state.rows.len() - 1) } else { at.saturating_sub(1) };
        state.focus = true;
        // A row that has just taken the keyboard does not hold the arrows yet: egui would move on as well.
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        ui.ctx().request_repaint();
    }
    accepted
}

/// Start the command for the choice.
fn start(app: &mut CadApp, state: &State) -> Result<(), String> {
    let Some(row) = state.rows.get(state.chosen) else { return Ok(()) };
    let png = match (row.kind, &state.picture) {
        (PasteAs::Image, Some(p)) => {
            crate::clipboard::png_of(p).ok_or_else(|| crate::tl!("The picture on the clipboard is too large to paste.").to_string())?
        }
        _ => Vec::new(),
    };
    app.cmd.buffer.clear();
    // Only the objects the window told about are pasted.
    app.session.paste_expects = state.serial.filter(|_| matches!(row.kind, PasteAs::Objects | PasteAs::Block | PasteAs::Original));
    let done = app.session.start_paste_special(row.kind, &state.text, &png);
    app.session.paste_expects = None;
    done.map_err(|e| e.to_string())
}
