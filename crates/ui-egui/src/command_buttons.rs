//! User command buttons, including commands defined by a drawing's loaded LISP routines.
//! Preferences keep names, never executable expressions; only an explicit invocation starts one.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CadApp, theme::Tokens};

pub const COMMAND: &str = "ui.commandbuttons";
pub const INVOKE: &str = "ui.commandbuttons.invoke";
pub const DIALOG: &str = "command-buttons";
const MAX_BUTTONS: usize = 64;
const MAX_TEXT: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandButton {
    pub label: String,
    pub command: String,
}

impl CommandButton {
    fn checked(mut self) -> Result<Self, String> {
        self.label = self.label.trim().to_owned();
        self.command = self.command.trim().to_owned();
        if self.label.is_empty() || self.label.len() > MAX_TEXT || self.label.chars().any(char::is_control) {
            return Err(crate::tl!("A button needs a label of at most 64 bytes, without control characters.").into());
        }
        // A single command name cannot inject expressions, script lines or prompt answers.
        if self.command.is_empty() || self.command.len() > MAX_TEXT || !self.command.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err(crate::tl!("Enter a single command name, not an expression or a script.").into());
        }
        Ok(self)
    }
}

fn parse(value: &Value) -> Result<Vec<CommandButton>, String> {
    let rows = value.as_array().ok_or("buttons must be a list")?;
    if rows.len() > MAX_BUTTONS {
        return Err(crate::tl!("At most 64 command buttons can be kept.").into());
    }
    rows.iter().map(|row| serde_json::from_value::<CommandButton>(row.clone()).map_err(|e| e.to_string())?.checked()).collect()
}

/// A malformed preference never removes the user's existing buttons.
pub fn restore(app: &mut CadApp, value: &Value) {
    if let Ok(buttons) = parse(value) {
        app.command_buttons = buttons;
    }
}

fn available(name: &str, routines: &[String]) -> bool {
    let lower = name.to_ascii_lowercase();
    cadcraft_engine::find_command(&lower).is_some() || crate::menus::is_ui_command(&lower) || routines.iter().any(|c| c.eq_ignore_ascii_case(name))
}

pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        COMMAND => Some(configure(app, params)),
        INVOKE => Some(invoke(app, params)),
        _ => None,
    }
}

fn configure(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    if params.is_null() {
        app.ui.dialog = Some(DIALOG.into());
    } else {
        let object = params.as_object().ok_or("expected {buttons?: [{label, command}]}")?;
        if let Some(value) = object.get("buttons") {
            app.command_buttons = parse(value)?;
        }
    }
    Ok(json!({"buttons": app.command_buttons}))
}

fn invoke(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    let index = params.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or("index must be a button index")?;
    let button = app.command_buttons.get(index).ok_or("no command button at this index")?.clone();
    if !available(&button.command, &app.session.lisp_commands()) {
        return Err(crate::tf!("{command}: command is not available in this drawing; load its routine first.", command = button.command));
    }
    app.try_start(&button.command)?;
    Ok(json!({"command": button.command}))
}

/// The user strip follows standard toolbar visibility.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    if app.command_buttons.is_empty() || !app.ui.show_toolbar {
        return;
    }
    let mut clicked = None;
    let routines = app.session.lisp_commands();
    egui::Panel::top("user-command-buttons").frame(egui::Frame::NONE.fill(Tokens::get().chrome)).show(ui, |ui| {
        egui::ScrollArea::horizontal().id_salt("user-command-buttons-scroll").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (index, button) in app.command_buttons.iter().enumerate() {
                    let enabled = available(&button.command, &routines);
                    let response = ui.add_enabled(enabled, egui::Button::new(&button.label).min_size(ui.spacing().interact_size));
                    crate::control::record_widget(ui, &response, &button.label, "button", None);
                    let tip = if enabled {
                        button.command.clone()
                    } else {
                        format!("{}: {}", button.command, crate::tl!("Load its routine in this drawing first."))
                    };
                    if response.on_disabled_hover_text(&tip).on_hover_text(&tip).clicked() {
                        clicked = Some(index);
                    }
                }
            });
        });
    });
    if let Some(index) = clicked {
        let _ = app.run(INVOKE, json!({"index": index}));
    }
}

#[derive(Clone, Default)]
struct Editor {
    buttons: Vec<CommandButton>,
    label: String,
    command: String,
    error: String,
}

pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let id = egui::Id::unique("command-buttons-editor");
    let mut edit = ctx.data_mut(|d| d.get_temp::<Editor>(id)).unwrap_or_else(|| Editor { buttons: app.command_buttons.clone(), ..Editor::default() });
    let mut close = false;
    egui::Window::new(crate::tl!("Command Buttons")).id(egui::Id::unique(DIALOG)).open(open).show(ctx, |ui| {
        ui.label(crate::tl!("Buttons start a command by name. Load custom routines in each drawing."));
        let mut remove = None;
        let mut shift = None;
        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            for (index, button) in edit.buttons.iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} ({})", button.label, button.command));
                        if ui.add_enabled(index > 0, egui::Button::new(crate::tl!("Move up"))).clicked() {
                            shift = index.checked_sub(1).map(|other| (index, other));
                        }
                        if ui.add_enabled(index + 1 < edit.buttons.len(), egui::Button::new(crate::tl!("Move down"))).clicked() {
                            shift = Some((index, index + 1));
                        }
                        if ui.button(crate::tl!("Remove")).clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
        });
        if let Some((index, other)) = shift {
            edit.buttons.swap(index, other);
        }
        if let Some(index) = remove {
            edit.buttons.remove(index);
        }
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Label"));
            ui.add(egui::TextEdit::singleline(&mut edit.label).char_limit(MAX_TEXT)).labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Command"));
            ui.add(egui::TextEdit::singleline(&mut edit.command).char_limit(MAX_TEXT)).labelled_by(label.id);
        });
        if ui.add_enabled(edit.buttons.len() < MAX_BUTTONS, egui::Button::new(crate::tl!("Add"))).clicked() {
            match (CommandButton { label: edit.label.clone(), command: edit.command.clone() }).checked() {
                Ok(button) => {
                    edit.buttons.push(button);
                    edit.label.clear();
                    edit.command.clear();
                    edit.error.clear();
                }
                Err(error) => edit.error = error,
            }
        }
        if !edit.error.is_empty() {
            ui.label(&edit.error);
        }
        ui.horizontal(|ui| {
            if ui.button(crate::tl!("OK")).clicked() {
                match app.run(COMMAND, json!({"buttons": edit.buttons})) {
                    Ok(_) => close = true,
                    Err(error) => edit.error = error,
                }
            }
            close |= ui.button(crate::tl!("Cancel")).clicked();
        });
    });
    if close || crate::framework::escape_pressed(ctx) {
        *open = false;
    }
    ctx.data_mut(|d| {
        if *open {
            d.insert_temp(id, edit);
        } else {
            d.remove::<Editor>(id);
        }
    });
}
