//! The save questions and error notices shared by drawing and file operations.

use craft::ui::contract::{Bind, Props, ShowContainer};
use craft::ui::dialog::{Dialog, Prompt};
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

/// The pending CAD operation owns the question's lifetime. A close can immediately ask again
/// for the next drawing, and a save can ask a second, different question in the same pass.
/// Prompt returns indices in declaration order even when the platform reorders the buttons.
pub(crate) fn save_choice<T: Copy>(
    ui: &mut Ui,
    key: &'static str,
    drawing: u64,
    prompt: Prompt<'_>,
    choices: [(T, &'static str, DialogRole); 3],
) -> Option<T> {
    let answers = choices.map(|(_, label, role)| FooterButton::new(label, role));
    let prompt = prompt.automation_key(key).opened(Bind::given(true)).answers(answers);
    let picked = ui.push_id((key, drawing), |ui| prompt.show(ui)).inner.picked?;
    choices.get(picked).map(|&(choice, _, _)| choice)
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
