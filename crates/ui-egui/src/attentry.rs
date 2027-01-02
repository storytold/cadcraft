//! Edit Attributes: INSERT asks for its attribute values in one dialog when ATTDIA is 1
//! ([`cadcraft_engine::Session::attribute_entry`]). OK answers INSERT's prompts in turn, Cancel
//! cancels the command; values typed at the command line still work, and the dialog goes away
//! after the first one. The draft, the window and its fields belong to the drawing and command
//! that asked for them, so an INSERT started after a cancel starts again from its own defaults
//! and takes no confirmation meant for the dialog it replaced.

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props, Show as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::vec2;

use crate::CadApp;

/// The values being edited, for the drawing and command that asked for them.
#[derive(Clone)]
struct State {
    /// The drawing and the command instance ([`cadcraft_engine::AttribEntry`]): a draft made for
    /// one command is never used by another, even for the same block.
    drawing: u64,
    command: u64,
    block: String,
    values: Vec<String>,
    /// Request the first field when this command’s controls have been laid out.
    needs_focus: bool,
    /// When this owner's dialog appeared ([`egui::InputState::time`]): it takes no answer before
    /// it has been drawn once, so a click or key meant for the dialog it replaced cannot confirm
    /// values nobody has seen.
    shown_at: f64,
}

impl State {
    /// Whether this draft is the one `entry` asks for.
    fn owns(&self, entry: &cadcraft_engine::AttribEntry) -> bool {
        self.drawing == entry.drawing && self.command == entry.command && self.block == entry.block && self.values.len() == entry.rows.len()
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("attentry_state")
}

/// The dialog's window id, with the drawing and command it belongs to: the window and every
/// widget in it are new for a replacement command, so a press on the old dialog's OK never ends
/// on the new one, and no focus, keyboard or scroll state carries over.
fn window_id(entry: &cadcraft_engine::AttribEntry) -> egui::Id {
    egui::Id::unique(("Edit Attributes", entry.drawing, entry.command))
}

enum Done {
    No,
    Ok,
    Cancel,
}

/// An attribute's prompt in the interface language. The tag shows unchanged when the prompt is empty or
/// matches it exactly: a stored prompt doesn't say whether ATTDEF supplied it or the author did.
pub(crate) fn prompt_label<'a>(tag: &'a str, prompt: &'a str) -> &'a str {
    if prompt.is_empty() || prompt == tag { tag } else { crate::i18n::t(prompt) }
}

/// Show the dialog while INSERT waits for attribute values with ATTDIA 1.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    let Some(entry) = app.session.attribute_entry() else {
        ctx.data_mut(|d| d.remove::<State>(state_id()));
        return;
    };
    let now = ctx.input(|i| i.time);
    let mut st = match ctx.data_mut(|d| d.get_temp::<State>(state_id())).filter(|s| s.owns(&entry)) {
        Some(st) => st,
        None => {
            // A command (or drawing) replaced the dialog between frames. Nothing queued for the old
            // one — a click or key waiting in the app's synthetic input — is the replacement's: its
            // dialog has not been drawn yet, and its own defaults are what OK submits.
            app.synthetic.clear();
            State {
                drawing: entry.drawing,
                command: entry.command,
                block: entry.block.clone(),
                values: entry.rows.iter().map(|r| r.default.clone()).collect(),
                needs_focus: true,
                shown_at: now,
            }
        }
    };
    // No answer before the dialog has been drawn for this owner: whatever was confirmed was
    // confirmed at the dialog this one replaced.
    let fresh = st.shown_at == now;
    let escape_blocked = crate::framework::editor_escape_blocked(app, ctx);
    let mut done = Done::No;
    let dialog = Dialog::new(crate::tl!("Edit Attributes"))
        .opened(Bind::given(true))
        .closable(false)
        .least_width(craft::ui::contract::LeastWidth::Points(352));
    let window = crate::dialogs::placed_tool(ctx, window_id(&entry), dialog, |ui| {
        ui.horizontal(|ui| {
            Text::new(crate::tl!("Block name:")).show(ui);
            Text::new(entry.block.to_string()).role(TypeRole::BodyStrong).show(ui);
        });
        crate::dialogs::rule(ui);
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("attentry_grid").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                for (i, (row, value)) in entry.rows.iter().zip(st.values.iter_mut()).enumerate() {
                    let shown = prompt_label(&row.tag, &row.prompt);
                    let label = Text::new(shown.to_owned()).show(ui).on_hover_text(crate::tf!("Tag: {tag}", tag = row.tag));
                    let mut field = TextField::new(shown.to_owned(), Bind::bound(value))
                        .id(egui::Id::unique(("attentry_value", entry.drawing, entry.command, i)))
                        .width_chars(25)
                        .limit(None)
                        .submits();
                    if i == 0 && st.needs_focus && !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
                        field = field.request_focus(FocusRequest::Take);
                        st.needs_focus = false;
                    }
                    let resp = field.show(ui);
                    resp.response.labelled_by(label.id);
                    // Enter in a field is OK, the dialog's default button.
                    if resp.submitted {
                        done = Done::Ok;
                    }
                    ui.end_row();
                }
            });
        });
        crate::dialogs::rule(ui);
        ui.horizontal(|ui| {
            if Button::new(crate::tl!("OK")).show(ui).clicked() {
                done = Done::Ok;
            }
            if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                done = Done::Cancel;
            }
            Text::new(crate::tl!("Values typed at the command line work too")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        });
    });
    // An Esc while a shortcut is being recorded is ignored by `placed_tool`; one a modal or popup
    // has, or one that arrives with the dialog, is not a cancel. The one that cancels is used up.
    if window.escaped && !fresh && !escape_blocked {
        crate::framework::take_fresh_escape(ctx);
        done = Done::Cancel;
    }
    if fresh {
        done = Done::No;
    }
    match done {
        Done::No => {
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
        Done::Ok => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            for a in entry.answers(&st.values) {
                if app.session.input(cadcraft_engine::Input::Text(a)).is_err() {
                    break;
                }
            }
        }
        Done::Cancel => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            app.session.cancel();
        }
    }
}
