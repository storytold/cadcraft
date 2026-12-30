//! The save questions and error notices shared by drawing and file operations.

use craft::ui::contract::{Bind, LeastWidth, Props, Show, ShowContainer};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Stack;
use craft::ui::runtime::focus::Initial;
use craft::ui::sections::{DialogRole, FooterButton};
use egui::{Context, Id, Ui, UiBuilder};

/// A modal with no fade-in. An `egui::Modal` normally shows a frame late and then fades in over
/// `animation_time`: its area's first frame only measures it and draws nothing. An alert that
/// answers a key press or menu choice should be there at once, so on its first show this asks egui
/// to run the pass again with the measured size, and the first frame presented already draws it.
pub fn instant(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    if egui::AreaState::load(ctx, id).is_none() {
        ctx.request_discard("an instant modal's first show only measures it");
    }
    egui::Modal::new(id).area(egui::Modal::default_area(id).fade_in(false))
}

/// Content for a save confirmation dialog built with [`save_choice`].
pub(crate) struct SavePrompt {
    pub title: String,
    pub paragraphs: Vec<String>,
    pub note: Option<String>,
    pub width: Option<LeastWidth>,
}

/// The pending CAD operation owns the question's lifetime. A close can immediately ask again
/// for the next drawing, and a save can ask a second, different question in the same pass.
/// Enter never answers on its own (`close_on_enter(false)` and `Initial::Keep`), matching the
/// close prompt; Escape picks the `Cancel` choice.
pub(crate) fn save_choice<T: Copy>(
    ui: &mut Ui,
    key: &'static str,
    drawing: u64,
    prompt: SavePrompt,
    choices: [(T, &'static str, DialogRole); 3],
) -> Option<T> {
    let answers = choices.map(|(_, label, role)| FooterButton::new(label, role));
    let mut dialog = Dialog::prompt(prompt.title)
        .id_salt((key, drawing))
        .automation_key(key)
        .opened(Bind::given(true))
        .initial_focus(Initial::Keep)
        .close_on_enter(false)
        .buttons(answers);
    if let Some(width) = prompt.width {
        dialog = dialog.least_width(width);
    }
    let shown = dialog.show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            for paragraph in &prompt.paragraphs {
                Text::new(paragraph.clone()).show(ui);
            }
            if let Some(note) = &prompt.note {
                Text::new(note.clone()).shade(Shade::Muted).show(ui);
            }
        });
    });
    if shown.output.closed.is_some() {
        let cancel = choices.iter().find(|&&(_, _, role)| role == DialogRole::Cancel).map(|&(choice, _, _)| choice);
        return shown.output.picked.and_then(|at| choices.get(at)).map(|&(choice, _, _)| choice).or(cancel);
    }
    None
}

/// Error notices can run after the ordinary UI has unwound, with only the window context left.
/// Keep the drawing usable so that the user can save before restarting.
pub(crate) fn notice(ctx: &Context, canvas: Option<egui::Rect>, key: &'static str, title: &'static str, mut body: impl FnMut(&mut Ui)) -> bool {
    let mut ui = Ui::new(ctx.clone(), Id::unique(key), UiBuilder::new());
    let shown = Dialog::new(title)
        .automation_key(key)
        .theme(crate::framework::dialog_theme())
        .modeless()
        .initial_focus(craft::ui::runtime::focus::Initial::Keep)
        .first_place(canvas.unwrap_or_else(|| ctx.content_rect()).center_top(), egui::Align2::CENTER_TOP)
        .opened(Bind::given(true))
        .buttons([FooterButton::new(crate::tl!("Dismiss"), DialogRole::Cancel)])
        .show(&mut ui, |ui, _| body(ui));
    shown.output.closed.is_some()
}
