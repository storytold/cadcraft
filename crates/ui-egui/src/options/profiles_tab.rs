//! Options ▸ Profiles: the named profiles ([`super::profiles`]), driven through
//! `options.profile`, and the preferences as JSON.

use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, ButtonOutput, ToggleButton};
use craft::ui::contract::{Bind, Props, Show, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::focus::{self, FocusRequest, FocusTarget};
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use serde_json::{Value, json};

use super::profiles::{COMMAND, display_name, file_name};
use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// What the tab asks for, done after the dialog is drawn.
pub(super) enum Action {
    /// Run `options.profile` with these parameters.
    Run(Value),
    /// Export this profile to a file the host's picker chooses.
    Export(String),
    /// Import a profile file the host's picker chooses.
    Import,
}

/// The question below the list, answered before anything happens.
#[derive(Clone)]
enum Ask {
    /// The name of a new profile with the current settings.
    New(String),
    /// The selected profile's new name.
    Rename(String),
    /// Whether to delete the selected profile.
    Delete,
}

/// The tab's own state (egui temp data).
#[derive(Clone, Default)]
struct State {
    selected: Option<String>,
    ask: Option<Ask>,
    /// The button that asked, which takes the keyboard back.
    opener: Option<egui::Id>,
    /// The question takes the keyboard once it is drawn.
    focus_ask: bool,
    /// The selected profile's row takes the keyboard: the button used is no longer there to.
    focus_list: bool,
    /// What the last action did (`true`: an error).
    message: Option<(String, bool)>,
}

const STATE: &str = "cc_options_profiles";
const BUTTON_WIDTH: f32 = 190.0;

fn load(ctx: &egui::Context) -> State {
    ctx.data(|d| d.get_temp(egui::Id::unique(STATE))).unwrap_or_default()
}

fn store(ctx: &egui::Context, st: State) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(STATE), st));
}

/// The Profiles tab; what it asks for goes to `action`.
pub(super) fn profiles(app: &CadApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let ctx = ui.ctx().clone();
    let mut st = load(&ctx);
    let names = app.profiles.names();
    let current = &app.profiles.current;
    // The profile a question was about can be renamed or deleted by automation meanwhile.
    if st.selected.as_ref().is_some_and(|s| !names.contains(s)) {
        st.selected = None;
        if !matches!(st.ask, None | Some(Ask::New(_))) {
            st.ask = None;
            st.focus_list = true;
        }
    }
    let sel = st.selected.clone().filter(|s| names.contains(s)).unwrap_or_else(|| current.clone());
    if st.ask.is_some() && !crate::framework::overlay_open(app, &ctx) && crate::framework::take_fresh_escape(&ctx) {
        answered(&ctx, &mut st);
    }
    ui.horizontal(|ui| {
        Text::new(crate::tl!("Current profile:")).shade(Shade::Muted).show(ui);
        Text::new(display_name(current).to_string()).role(TypeRole::BodyStrong).show(ui);
    });
    ui.add_space(4.0);
    Text::new(crate::tl!("Profiles:")).show(ui);
    ui.horizontal_top(|ui| {
        list(ui, &names, current, &sel, &mut st);
        ui.vertical(|ui| buttons(app, ui, &sel, &mut st, action));
    });
    question(app, ui, &sel, &mut st, action);
    if let Some((text, error)) = &st.message {
        ui.add_space(4.0);
        let text = Text::new(text.clone());
        let shown = if *error { text.tone(Tone::Warn) } else { text.shade(Shade::Muted) }.show(ui);
        let live = if *error { egui::accesskit::Live::Assertive } else { egui::accesskit::Live::Polite };
        ctx.accesskit_node_builder(shown.id, |node| node.set_live(live));
    }
    ui.add_space(6.0);
    Text::new(crate::tl!(
        "CADCraft keeps these preferences, object snap modes and drafting toggles for your user account and restores them when it starts."
    ))
    .show(ui);
    super::dialog::hint(ui, crate::tl!("Profiles leave the interface language, the panels and the drawing as they are."));
    super::dialog::hint(ui, crate::tl!("Reset keeps the interface language."));
    store(&ctx, st);
}

/// The profiles, the current one in bold.
fn list(ui: &mut egui::Ui, names: &[String], current: &str, sel: &str, st: &mut State) {
    let live = live_pass(ui);
    egui::Frame::NONE.fill(Tokens::get().field).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
        ui.set_width(340.0);
        ui.set_min_height(200.0);
        egui::ScrollArea::vertical().id_salt("cc_opt_profiles").max_height(200.0).show(ui, |ui| {
            ui.vertical(|ui| {
                for name in names {
                    let role = if name == current { TypeRole::BodyStrong } else { TypeRole::Body };
                    let mut row = ToggleButton::new(display_name(name).to_string(), Bind::given(name == sel))
                        .id_salt(("profile", name))
                        .role(role)
                        .size(craft::theme::ControlSize::Sm)
                        .sizing(Sizing::Content);
                    if name == sel && live && std::mem::take(&mut st.focus_list) {
                        row = row.request_focus(FocusRequest::Take);
                    }
                    if row.show(ui).clicks > 0 {
                        st.selected = Some(name.clone());
                        st.ask = None;
                        st.message = None;
                    }
                }
            });
        });
    });
}

/// Whether this pass registers focus stops: a sizing pass does not.
fn live_pass(ui: &egui::Ui) -> bool {
    !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx())
}

/// What can be done with the selected profile `sel`.
fn buttons(app: &CadApp, ui: &mut egui::Ui, sel: &str, st: &mut State, action: &mut Option<Action>) {
    ui.set_width(BUTTON_WIDTH);
    let other = sel != app.profiles.current;
    let button = |ui: &mut egui::Ui, label: &str, enabled: bool| -> ButtonOutput { Button::new(label.to_string()).enabled(enabled).show(ui) };
    let ask = |st: &mut State, out: &ButtonOutput, ask: Ask| {
        *st = State { selected: Some(sel.to_string()), ask: Some(ask), opener: Some(out.response.id), focus_ask: true, ..State::default() };
    };
    if button(ui, crate::tl!("Set Current"), other).clicked() {
        *action = Some(Action::Run(json!({"action": "set", "name": sel})));
        st.focus_list = true;
    }
    let out = button(ui, crate::tl!("Save as New Profile..."), true);
    if out.clicked() {
        ask(st, &out, Ask::New(String::new()));
    }
    let out = button(ui, crate::tl!("Rename..."), true);
    if out.clicked() {
        ask(st, &out, Ask::Rename(display_name(sel).to_string()));
    }
    let out = button(ui, crate::tl!("Delete..."), other);
    if out.clicked() {
        ask(st, &out, Ask::Delete);
    }
    if app.services.pick_save_file.is_some() && button(ui, crate::tl!("Export..."), true).clicked() {
        *action = Some(Action::Export(sel.to_string()));
    }
    if app.services.pick_file.is_some() && button(ui, crate::tl!("Import..."), true).clicked() {
        *action = Some(Action::Import);
    }
    if button(ui, crate::tl!("Reset to Defaults"), true).clicked() {
        *action = Some(Action::Run(json!({"action": "reset", "name": sel})));
    }
    if button(ui, crate::tl!("Copy as JSON"), true).clicked() {
        ui.ctx().copy_text(serde_json::to_string_pretty(&super::report(app)).unwrap_or_default());
    }
}

/// The question is over: the keyboard goes back to the button that asked it.
fn answered(ctx: &egui::Context, st: &mut State) {
    st.ask = None;
    st.focus_ask = false;
    if let Some(opener) = st.opener.take() {
        focus::request(ctx, FocusTarget::Id(opener));
    }
}

/// The name being typed for a new or renamed profile, or whether to delete one.
fn question(app: &CadApp, ui: &mut egui::Ui, sel: &str, st: &mut State, action: &mut Option<Action>) {
    let Some(mut ask) = st.ask.take() else { return };
    let take_focus = live_pass(ui) && std::mem::take(&mut st.focus_ask);
    let ctx = ui.ctx().clone();
    let (mut ok, mut cancel) = (false, false);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let caption = match &mut ask {
            Ask::New(name) => Some((crate::tl!("New profile name:"), name)),
            Ask::Rename(name) => Some((crate::tl!("New name:"), name)),
            Ask::Delete => None,
        };
        if let Some((caption, name)) = caption {
            let label = Text::new(caption).show(ui);
            let field_id = egui::Id::unique("cc_opt_profile_name");
            let mut field = TextField::new(caption, Bind::bound(&mut *name))
                .id(field_id)
                .limit(super::profiles::MAX_NAME)
                .width_chars(28)
                .select_on_focus()
                .submits();
            if take_focus {
                field = field.request_focus(FocusRequest::Take);
            }
            let edit = field.show(ui);
            edit.response.labelled_by(label.id);
            let ready = !name.trim().is_empty();
            ok = Button::new(crate::tl!("OK")).enabled(ready).show(ui).clicked() || (ready && edit.submitted);
            cancel = Button::new(crate::tl!("Cancel")).show(ui).clicked();
            // The field takes its own Escape; here it means Cancel.
            cancel |= edit.escaped || crate::framework::field_escaped(&ctx, field_id);
        } else {
            let text = Text::new(crate::tf!("Delete the profile \"{name}\"?", name = display_name(sel))).show(ui);
            ctx.accesskit_node_builder(text.id, |node| node.set_live(egui::accesskit::Live::Polite));
            ok = Button::new(crate::tl!("Delete Profile")).show(ui).clicked();
            // Enter must not delete what one key press asked for.
            let mut no = Button::new(crate::tl!("Cancel"));
            if take_focus {
                no = no.request_focus(FocusRequest::Take);
            }
            cancel = no.show(ui).clicked();
        }
    });
    if cancel {
        return answered(&ctx, st);
    }
    if !ok {
        st.ask = Some(ask);
        return;
    }
    let params = match &ask {
        Ask::Delete => json!({"action": "delete", "name": sel}),
        Ask::New(name) | Ask::Rename(name) => {
            // A name that is taken is asked for again rather than lost.
            let renaming = matches!(ask, Ask::Rename(_));
            if let Some(taken) = app.profiles.find(name).filter(|n| !renaming || n != sel) {
                st.message = Some((crate::tf!("There is already a profile named \"{name}\".", name = display_name(&taken)), true));
                st.ask = Some(ask);
                st.focus_ask = true;
                return;
            }
            if renaming { json!({"action": "rename", "name": sel, "newName": name}) } else { json!({"action": "add", "name": name}) }
        }
    };
    *action = Some(Action::Run(params));
    answered(&ctx, st);
    // Delete is off for the profile selected next.
    st.focus_list = matches!(ask, Ask::Delete);
}

/// Do what the tab asked for. Export and Import ask for the file first, with the host's file
/// dialog (which may answer in a later frame, [`CadApp::pick_then_open`]).
pub(super) fn run(app: &mut CadApp, ctx: &egui::Context, action: Action) {
    let (pick, params) = match action {
        Action::Run(params) => return command(app, ctx, params),
        Action::Export(name) => (Pick::ProfileSave(file_name(display_name(&name))), json!({"action": "export", "name": name})),
        Action::Import => (Pick::ProfileOpen, json!({"action": "import"})),
    };
    let ctx = ctx.clone();
    // A dialog that can't be shown says so in the status bar.
    let _ = app.pick_then_open(pick, move |app, path| {
        let mut params = params;
        params["path"] = json!(path);
        command(app, &ctx, params);
        Ok(Value::Null)
    });
}

/// Run `options.profile` and keep what came of it for the tab to show.
fn command(app: &mut CadApp, ctx: &egui::Context, params: Value) {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let (what, name, new_name) = (text(&params, "action"), text(&params, "name"), text(&params, "newName"));
    let mut st = load(ctx);
    match app.run(COMMAND, params) {
        Ok(reply) => {
            let shown = display_name(&name);
            let mut message = match what.as_str() {
                "set" => crate::tf!("\"{name}\" is now the current profile.", name = shown),
                "add" => crate::tf!("\"{name}\" was added.", name = name.trim()),
                "rename" => crate::tf!("\"{name}\" is now \"{new}\".", name = shown, new = new_name.trim()),
                "delete" => crate::tf!("\"{name}\" was deleted.", name = shown),
                "reset" => crate::tf!("\"{name}\" is back to the defaults.", name = shown),
                "export" => crate::tf!("Exported to {path}", path = text(&reply, "path")),
                _ => crate::tf!("Imported as \"{name}\"", name = text(&reply, "name")),
            };
            st.selected = match what.as_str() {
                "add" => Some(name.trim().to_string()),
                "rename" => Some(new_name.trim().to_string()),
                "import" => Some(text(&reply, "name")),
                "delete" => None,
                _ => Some(name),
            };
            let ignored: Vec<&str> = reply.get("ignored").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            if !ignored.is_empty() {
                message.push(' ');
                message.push_str(&left_out(&ignored));
            }
            st.message = Some((message, false));
        }
        Err(e) => st.message = Some((e.strip_prefix("options.profile: ").unwrap_or(&e).to_string(), true)),
    }
    store(ctx, st);
}

/// The settings that could not be used, the first few by name.
fn left_out(names: &[&str]) -> String {
    const SHOWN: usize = 4;
    let mut list = names.iter().take(SHOWN).copied().collect::<Vec<_>>().join(", ");
    if names.len() > SHOWN {
        list.push_str(", ...");
    }
    crate::tf!("Settings left out: {names}", names = list)
}
