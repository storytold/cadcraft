//! The Buttons section of the 3D Mouse dialog: one row per device button with a searchable command
//! picker and a reset, and a reset for the whole table. It edits a copy of the settings; the
//! dialog sends the result through `ui.spacemouse`, which validates it.

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show};
use craft::ui::display::{Shade, Text};
use craft::ui::style::TypeRole;
use egui::Ui;
use serde_json::Value;

use super::bindings::{self, Binding, Buttons, MAX_BUTTONS};
use super::{Settings, State};
use crate::theme::Tokens;

/// What the picker returned this frame.
enum Pick {
    Keep,
    Clear,
    Command(&'static str),
}

/// Draws the section; true when `settings.buttons` was edited.
pub(super) fn section(ui: &mut Ui, state: &State, settings: &mut Settings) -> bool {
    Text::new(crate::tl!("Buttons")).role(TypeRole::BodyStrong).show(ui);
    // The two default buttons, any button the device has reported and any that is bound.
    let last = settings.buttons.keys().copied().chain([2, state.highest_button]).max().unwrap_or(2).min(MAX_BUTTONS);
    let defaults = bindings::default_buttons();
    let entries = choices(ui.ctx());
    let mut changed = false;
    egui::ScrollArea::vertical().max_height(280.0).id_salt("spacemouse_buttons").show(ui, |ui| {
        for index in 1..=last {
            changed |= row(ui, state, &mut settings.buttons, &defaults, index, &entries);
        }
    });
    if Button::new(crate::tl!("Reset all bindings")).enabled(settings.buttons != defaults).show(ui).clicked() {
        settings.buttons = defaults;
        changed = true;
    }
    changed
}

fn row(ui: &mut Ui, state: &State, buttons: &mut Buttons, defaults: &Buttons, index: u8, entries: &[Entry<Option<&'static str>>]) -> bool {
    let held = state.held & (1u32 << (index - 1)) != 0;
    let name = crate::tf!("Button {n}", n = index);
    let current = buttons.get(&index).cloned();
    let mut changed = false;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(72.0, ui.spacing().interact_size.y), egui::Sense::hover());
        if held {
            ui.painter().rect_filled(rect, 0.0, Tokens::get().select_bg);
        }
        let label = Text::new(name.clone()).role(if held { TypeRole::BodyStrong } else { TypeRole::Body }).show_at(ui, rect);
        match picker(ui, index, name, label.id, current.as_ref(), entries) {
            Pick::Keep => {}
            Pick::Clear => {
                buttons.remove(&index);
                changed = true;
            }
            Pick::Command(id) => {
                // Keep the parameters when the same command is picked again.
                let params = current.as_ref().filter(|b| b.command == id).map_or(Value::Null, |b| b.params.clone());
                buttons.insert(index, Binding::with_params(id, params));
                changed = true;
            }
        }
        if Button::new(crate::tl!("Reset"))
            .enabled(buttons.get(&index) != defaults.get(&index))
            .tooltip(crate::tl!("Restore this button's default"))
            .show(ui)
            .clicked()
        {
            match defaults.get(&index) {
                Some(binding) => buttons.insert(index, binding.clone()),
                None => buttons.remove(&index),
            };
            changed = true;
        }
    });
    if let Some(binding) = buttons.get(&index).filter(|b| !b.params.is_null()) {
        let text: String = binding.params.to_string().chars().take(64).collect();
        ui.horizontal(|ui| {
            ui.add_space(78.0);
            Text::new(text).shade(Shade::Muted).show(ui).on_hover_text(crate::tl!("Parameters, set through the ui.spacemouse control method"));
        });
    }
    changed
}

/// Match command IDs and both names, keeping the closed face short. Cached per UI language so
/// opening the dialog does not reformat every bindable command on every pass.
fn choices(ctx: &egui::Context) -> std::sync::Arc<Vec<Entry<Option<&'static str>>>> {
    let lang = crate::i18n::current_language();
    let id = egui::Id::unique("spacemouse_command_choices");
    if let Some((cached_lang, list)) = ctx.data(|d| d.get_temp::<(&'static str, std::sync::Arc<Vec<Entry<Option<&'static str>>>>)>(id))
        && cached_lang == lang
    {
        return list;
    }
    let mut entries = vec![Entry::new(None, crate::tl!("None"))];
    for &(id, english) in bindings::bindable_commands() {
        let translated = crate::i18n::t(english);
        let short = format!("{translated} ({id})");
        let full = if translated == english { short.clone() } else { format!("{short} · {english}") };
        entries.push(Entry::new(Some(id), full).closed_label(short));
    }
    let entries = std::sync::Arc::new(entries);
    ctx.data_mut(|d| d.insert_temp(id, (lang, entries.clone())));
    entries
}

fn picker(ui: &mut Ui, index: u8, name: String, label: egui::Id, current: Option<&Binding>, entries: &[Entry<Option<&'static str>>]) -> Pick {
    let selected = current.and_then(|binding| bindings::bindable_commands().iter().find(|(id, _)| binding.command == *id).map(|&(id, _)| id));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(260.0, ui.spacing().interact_size.y), egui::Sense::hover());
    let pick = crate::framework::select(name, Bind::given(selected), entries)
        .id_salt(("spacemouse_button", index))
        .searchable()
        .search_label(crate::tl!("Search commands"))
        .show_at(ui, rect);
    pick.response.labelled_by(label);
    match pick.events.committed() {
        Some(Some(id)) => Pick::Command(id),
        Some(None) => Pick::Clear,
        None => Pick::Keep,
    }
}
