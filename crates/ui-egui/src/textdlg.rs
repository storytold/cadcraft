//! Edit Text: the window behind the shortcut menu's Edit Text entry.
//!
//! TEXTEDIT already existed, but only as a command line: it put the caret in the command bar,
//! one line, no context, and the text under the cursor was out of sight. The window shows the
//! same edit over the drawing: the object's own text, its type and handle, and OK/Cancel. The
//! engine call is unchanged (`textedit` with a handle and the new text), so undo, locked layers
//! and the DXF round trip behave exactly as before. The double-click keeps its in-place editing
//! (#842); the window is the shortcut menu's way in.

use cadcraft_engine::doc::EntityKind;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use serde_json::json;

use crate::CadApp;

/// The text the window starts with, in the form the user edits: MText line breaks are `\P` in
/// the drawing and a newline here, and an empty dimension text means the measured value, shown
/// as `<>` the way the dimension itself does.
fn text_of(k: &EntityKind) -> Option<String> {
    match k {
        EntityKind::Text(t) => Some(t.value.clone()),
        EntityKind::AttDef(a) => Some(a.text.value.clone()),
        EntityKind::MText(t) => Some(t.contents.replace("\\P", "\n")),
        EntityKind::ArcText(t) => Some(t.value.clone()),
        EntityKind::Dimension(d) => Some(if d.text.is_empty() { "<>".to_string() } else { d.text.clone() }),
        _ => None,
    }
}

#[derive(Default, Clone)]
struct State {
    handle: String,
    kind: String,
    text: String,
    /// What the drawing holds now, to tell an edit from a no-op.
    original: String,
    /// The drawing the window was opened for: a handle means nothing once another drawing is
    /// active, and committing to it would edit an object the user never saw.
    uid: u64,
    message: String,
    /// Multiline text (MTEXT): plain Enter breaks the line. TEXT and ATTDEF are one line, and a
    /// line break typed there would be a space once saved.
    multiline: bool,
    /// The UI pass the window last showed in. A window that missed a pass was closed some other
    /// way (another dialog took its place), and its edit is not the user's any more.
    pass: u64,
    /// Isolates the text field's undo history across openings of this object.
    opened_at: u64,
}

/// Read the object the window is for. A handle that no longer exists, or an object that is not
/// text, leaves the window empty instead of failing: the drawing may have changed under it.
fn initial(app: &CadApp, hex: &str) -> State {
    let uid = app.session.state().map(|s| s.uid).unwrap_or_default();
    let mut st = State { handle: hex.to_string(), uid, ..Default::default() };
    let Some(h) = cadcraft_doc::Handle::parse_hex(hex) else { return st };
    let Ok(d) = app.session.doc() else { return st };
    let Some(e) = d.entity(h) else { return st };
    st.kind = e.kind.type_name().to_string();
    st.multiline = matches!(e.kind, EntityKind::MText(_));
    st.text = text_of(&e.kind).unwrap_or_default();
    st.original = st.text.clone();
    st
}

/// The Edit Text window for `spec`, which is `textedit:<hex handle>` so the handle survives the
/// dialog dispatch without a new field in the saved UI state.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, spec: &str, open: &mut bool) {
    let hex = spec.strip_prefix("textedit:").unwrap_or_default().to_string();
    let sid = egui::Id::unique("textedit_state").with(&hex);
    let cached: Option<State> = ctx.data_mut(|d| d.get_temp(sid));
    let pass = ctx.cumulative_pass_nr();
    let mut st = match cached {
        // Shown in the last pass: the same window, still open.
        Some(s) if s.pass.saturating_add(1) >= pass => s,
        // Closed without passing through here: start from the drawing again, with a fresh field.
        _ => State { opened_at: pass, ..initial(app, &hex) },
    };
    st.pass = pass;
    // The window's own close button and the two buttons below all decide the same thing, so the
    // decision stays in a local until the window is gone: `open` is borrowed for the title bar.
    let mut keep = *open;
    let mut commit = false;
    let mut cancel = false;
    // The field's undo history is keyed by drawing and handle: two edits on the same drawing
    // must not share a Ctrl+Z trail, and neither must an edit on two different drawings.
    let field = egui::Id::unique("textedit_field").with(st.uid).with(&st.handle);
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Edit Text"),
        Dialog::new(crate::tl!("Edit Text")).least_width(craft::ui::contract::LeastWidth::Points(426)).opened(Bind::bound(&mut keep)).resizable(true),
        |ui| {
            ui.set_min_width(440.0_f32.min(ui.available_width()));
            let head = format!("{} · {}", crate::i18n::t(&st.kind), st.handle);
            Text::new(head.to_string()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            let mut edit = TextField::new(crate::tl!("Text"), Bind::bound(&mut st.text))
                .id(field)
                .edit_target(st.opened_at)
                .limit(None)
                .sizing(Sizing::FillWidth)
                .placeholder(crate::tl!("Text"))
                .keeps_on_escape()
                .submits();
            if st.multiline {
                edit = edit.lines(3).max_lines(12);
            }
            let width = ui.available_width();
            let height = if st.multiline {
                edit.measure_in(ui, craft::behavior::Proposal::Size(egui::vec2(width, f32::INFINITY))).y
            } else {
                ui.spacing().interact_size.y
            };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            if edit.show_at(ui, rect).submitted {
                commit = true;
            }
            Row::new().show(ui, |ui, _| {
                if Button::new(crate::tl!("OK")).show(ui).clicked() {
                    commit = true;
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    cancel = true;
                }
                let shortcut = if ui.ctx().os().is_mac() { crate::tl!("Cmd+Enter to apply") } else { crate::tl!("Ctrl+Enter to apply") };
                Text::new(shortcut).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            });
            if !st.message.is_empty() {
                Text::new(st.message.clone()).tone(craft::theme::variant::Tone::Warn).role(TypeRole::Caption).show(ui);
            }
        },
    );
    if cancel {
        keep = false;
    }
    if commit {
        // Typing and undoing back to the same text is not an edit: closing without a command
        // keeps the undo stack honest.
        if st.text == st.original {
            keep = false;
        } else if app.session.state().map(|s| s.uid).ok() != Some(st.uid) {
            // The drawing switched while the window sat open: the handle now names another
            // drawing's object, so the commit is refused and the user reopens on the drawing
            // they meant to edit.
            st.message = crate::tl!("The drawing changed. Close the window and open it again.").to_string();
        } else {
            let params = json!({ "handles": [st.handle.clone()], "text": st.text });
            match app.run("textedit", params) {
                Ok(_) => {
                    st.original = st.text.clone();
                    keep = false;
                }
                Err(e) => st.message = e,
            }
        }
    }
    *open = keep;
    // The state lives exactly as long as the window does: a closed window leaves nothing
    // behind, so reopening it reads the drawing's text instead of an edit the user cancelled.
    if keep {
        ctx.data_mut(|d| d.insert_temp(sid, st));
    } else {
        ctx.data_mut(|d| d.remove_temp::<State>(sid));
    }
}

#[test]
fn text_dialog_macos_multiline_shortcut_applies() {
    use egui_kittest::kittest::Queryable;
    let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
    let note = app.run("mtext", json!({"at":[0,0],"text":"Notes","height":1})).unwrap();
    app.ui.dialog = Some(format!("textedit:{}", note["handle"].as_str().unwrap()));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(900.0, 600.0))
        .build_ui_state(|ui, app: &mut CadApp| crate::dialogs::show(app, ui.ctx()), app);
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    h.run_steps(9);
    h.get_by_label("Text").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Text").is_focused());
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().ui.dialog.is_some(), "plain Enter adds a line");
    assert!(h.get_by_label("Text").is_focused());
    h.get_by_label("Cmd+Enter to apply");
    h.key_press_modifiers(egui::Modifiers { command: true, mac_cmd: true, ..Default::default() }, egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none(), "the advertised shortcut submits the draft");
}
