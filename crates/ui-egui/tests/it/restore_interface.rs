//! RESTOREINTERFACE (Cmd+Shift+F12) brings the menu bar and the default panels back from any
//! state, the Start page included, and leaves the drawing and the other preferences alone.

use cadcraft_engine::Session;
use cadcraft_ui_egui::control::{ControlRequest, Outcome};
use cadcraft_ui_egui::{CadApp, Services, UiState, docking, menus};
use egui::{Event, Key, Modifiers, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

/// The keys of the saved interface state that say which bars and panels show, and how.
const LAYOUT: [&str; 14] = [
    "docking",
    "showToolsets",
    "showPalettes",
    "showToolbar",
    "showFileTabs",
    "showStatusBar",
    "showCommandLine",
    "cmdlineWidth",
    "showViewcube",
    "showLayerList",
    "toolsetTab",
    "collapsedGroups",
    "hiddenTools",
    "inWindowMenu",
];

/// A window where the menus stay in the window (Windows, Linux), with two lines drawn and some
/// preferences that are not the defaults.
fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.set_native_menus(false);
    app.run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    app.run("line", json!({"points": [[0, 5], [10, 5]]})).unwrap();
    app.run("options", json!({"theme": "light", "interfaceScale": 1.25, "PICKBOX": 7, "selectionColor": "#ff0000"})).unwrap();
    app.ui.shortcuts.insert("line".into(), "Cmd+Shift+L".into());
    app.ui.history_lines = 5;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 760.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// Hide every bar and panel and rearrange what a user can rearrange.
fn hide_everything(h: &mut Harness<'_, CadApp>) {
    let app = h.state_mut();
    app.run("ui.dock", json!({"operation": "float", "panel": "layers", "rect": [300, 200, 300, 350]})).unwrap();
    app.run("ui.dock", json!({"operation": "close", "panel": "properties"})).unwrap();
    app.run("ui.dock", json!({"operation": "close", "panel": "toolSets"})).unwrap();
    app.run("ui.hidepalettes", Value::Null).unwrap();
    app.run("menubar", json!({"value": 0})).unwrap();
    app.run("toolbar", json!({"show": false})).unwrap();
    app.run("ui.toggle.filetabs", json!({"on": false})).unwrap();
    app.run("ui.toggle.statusbar", json!({"on": false})).unwrap();
    app.run("ui.toggle.cmdline", json!({"on": false})).unwrap();
    app.run("ui.toggle.viewcube", json!({"on": false})).unwrap();
    app.ui.cmdline_width = Some(1000.0);
    app.ui.hidden_tools = vec!["line".into()];
    app.ui.collapsed_groups = vec!["Draw".into()];
    app.ui.toolset_tab = "Modeling".into();
    h.run_steps(3);
    let ui = &h.state().ui;
    assert!(!ui.in_window_menu && !ui.show_toolbar && !ui.show_palettes && !ui.show_toolsets && !ui.show_command_line);
}

fn press(h: &mut Harness<'_, CadApp>) {
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F12);
    h.run_steps(4);
}

fn assert_restored(app: &CadApp) {
    let d = UiState::default();
    let ui = &app.ui;
    assert!(ui.in_window_menu, "the menu bar");
    assert!(ui.show_toolbar && ui.show_toolsets && ui.show_palettes && ui.show_file_tabs);
    assert!(ui.show_status_bar && ui.show_command_line && ui.show_viewcube);
    assert_eq!(ui.show_layer_list, d.show_layer_list);
    assert_eq!(ui.toolset_tab, d.toolset_tab);
    assert_eq!(ui.cmdline_width, d.cmdline_width);
    assert!(ui.hidden_tools.is_empty() && ui.collapsed_groups.is_empty());
    let expected = docking::default_workspace();
    assert_eq!(ui.docking.layout(), expected.layout());
    assert_eq!(ui.docking.hidden(), expected.hidden());
}

/// Everything saved with the interface that is not a bar or panel.
fn preferences(app: &CadApp) -> Value {
    let mut v = serde_json::to_value(&app.ui).unwrap();
    for key in LAYOUT {
        v.as_object_mut().unwrap().remove(key).unwrap_or_else(|| panic!("no interface state `{key}`"));
    }
    v
}

/// A field added to the saved interface state must be named as a bar or panel (restored) or as a
/// preference (kept).
#[test]
fn every_saved_interface_field_is_classified() {
    const KEPT: [&str; 16] = [
        "interfaceLanguage",
        "systemCursor",
        "propertiesAll",
        "startTab",
        "dialog",
        "historyLines",
        "shortcuts",
        "theme",
        "animations",
        "saveFormat",
        "saveVersion",
        "recentFiles",
        "hatchPatterns",
        "lastLispDir",
        "lastPgpDir",
        "systemTitleBar",
    ];
    let v = serde_json::to_value(UiState::default()).unwrap();
    let mut fields: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    let mut named: Vec<&str> = LAYOUT.iter().chain(&KEPT).copied().collect();
    fields.sort_unstable();
    named.sort_unstable();
    assert_eq!(fields, named);
}

fn entities(app: &CadApp) -> usize {
    app.session.doc().unwrap().model.iter().count()
}

#[test]
fn the_key_brings_everything_back_and_leaves_the_rest() {
    let mut h = harness();
    hide_everything(&mut h);
    let drawing = h.state().session.doc().unwrap().clone();
    let (before, profile) = (preferences(h.state()), h.state().profile_json());
    press(&mut h);
    assert_restored(h.state());
    assert_eq!(preferences(h.state()), before);
    assert_eq!(h.state().profile_json(), profile);
    assert_eq!(h.state().session.doc().unwrap(), &drawing);
    assert!(h.state().session.log.iter().any(|l| l.starts_with("Restore requested")), "{:?}", h.state().session.log);
    // Undo still reaches the lines drawn before: the restore added no step and dropped none.
    h.state_mut().run("u", json!({})).unwrap();
    assert_eq!(entities(h.state()), 1);
}

#[test]
fn the_key_works_on_the_start_page_and_stays_there() {
    let mut h = harness();
    hide_everything(&mut h);
    h.state_mut().run("ui.start", Value::Null).unwrap();
    h.run_steps(3);
    assert!(h.state().ui.start_tab);
    press(&mut h);
    assert_restored(h.state());
    assert!(h.state().ui.start_tab, "restoring the interface leaves the Start page open");
    assert_eq!(entities(h.state()), 2);
}

#[test]
fn the_key_works_with_no_drawing_open() {
    let mut h = harness();
    hide_everything(&mut h);
    h.state_mut().run("closeall", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.state().session.docs.is_empty());
    press(&mut h);
    assert_restored(h.state());
}

#[test]
fn the_key_works_while_a_field_has_the_keyboard_and_keeps_a_running_command() {
    let mut h = harness();
    h.state_mut().start("line");
    h.state_mut().run("ui.panel.quickcalc", Value::Null).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::TabPanel, "QuickCalc").get_all_by_role(Role::TextInput).next().unwrap().click();
    h.run_steps(3);
    h.state_mut().run("ui.toggle.toolbar", json!({"on": false})).unwrap();
    assert!(h.ctx.text_edit_focused(), "no text field has the keyboard");
    press(&mut h);
    assert!(h.state().ui.show_toolbar);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
}

#[test]
fn the_menu_item_keeps_a_running_command() {
    let mut h = harness();
    h.state_mut().start("line");
    h.state_mut().run("ui.toggle.toolbar", json!({"on": false})).unwrap();
    menus::activate(h.state_mut(), "restoreinterface");
    h.run_steps(3);
    assert!(h.state().ui.show_toolbar);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
}

#[test]
fn typed_and_automated_runs_restore_and_say_what_they_did() {
    let mut h = harness();
    hide_everything(&mut h);
    h.state_mut().cmdline("RestoreInterface");
    h.run_steps(3);
    assert_restored(h.state());

    hide_everything(&mut h);
    let ctx = h.ctx.clone();
    let (req, _pending) = ControlRequest::new("engine.execute", json!({"command": "restoreinterface"}));
    let Outcome::Done(reply) = cadcraft_ui_egui::control::handle(h.state_mut(), &ctx, &req) else { panic!("no reply") };
    let text = reply.to_string();
    assert!(text.contains("Restore requested") && text.contains("unchanged"), "{text}");
    assert_restored(h.state());
}

/// A later MENUBAR or TOOLBAR still applies on top of the restore.
#[test]
fn a_bar_hidden_after_the_restore_stays_hidden() {
    let mut h = harness();
    h.state_mut().session.execute("restoreinterface", &json!({})).unwrap();
    h.state_mut().session.execute("toolbar", &json!({"show": false})).unwrap();
    h.run_steps(2);
    assert!(!h.state().ui.show_toolbar && h.state().ui.in_window_menu);
}

#[test]
fn no_other_command_can_take_the_key() {
    let mut h = harness();
    for set in [json!({"line": "Cmd+Shift+F12"}), json!({"restoreinterface": "F4"}), json!({"restoreinterface": ""})] {
        assert!(h.state_mut().run("ui.shortcuts", json!({"set": set})).is_err(), "{set}");
    }
    // A key saved for another command before this one was reserved is dropped on load.
    h.state_mut().ui.shortcuts.insert("circle".into(), "Cmd+Shift+F12".into());
    h.state_mut().run("ui.toggle.toolbar", json!({"on": false})).unwrap();
    press(&mut h);
    assert!(h.state().ui.show_toolbar);
    assert!(h.state().session.running.is_none(), "the key ran the other command");
}

#[test]
fn the_chord_with_alt_stays_the_users_to_assign() {
    let mut h = harness();
    h.state_mut().run("ui.shortcuts", json!({"set": {"circle": "Cmd+Shift+Alt+F12"}})).unwrap();
    h.state_mut().run("ui.toggle.toolbar", json!({"on": false})).unwrap();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT, Key::F12);
    h.run_steps(4);
    assert!(!h.state().ui.show_toolbar);
    assert_eq!(h.state().session.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
}

/// The dedicated key leaves the chord with Alt alone, so the shortcut table must too: nobody gave
/// it a command here, and a press must not restore anything.
#[test]
fn the_chord_with_alt_and_no_command_restores_nothing() {
    let mut h = harness();
    hide_everything(&mut h);
    let before = preferences(h.state());
    let log = h.state().session.log.len();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT, Key::F12);
    h.run_steps(4);
    assert!(!h.state().ui.show_toolbar && !h.state().ui.show_status_bar);
    assert_eq!(preferences(h.state()), before);
    assert_eq!(h.state().session.log.len(), log, "{:?}", h.state().session.log);
}

/// A script starts MENUBAR before the window has applied the restore: the default the prompt shows
/// is the bar the window ends up with (hidden, where the platform has its own menu bar).
#[test]
fn menubar_started_right_after_a_restore_offers_the_bar_the_window_shows() {
    let mut h = harness();
    h.state_mut().set_native_menus(true);
    h.state_mut().ui.in_window_menu = false;
    h.run_steps(2);
    h.state_mut().session.script("restoreinterface\nmenubar").unwrap();
    h.run_steps(3);
    assert!(!h.state().ui.in_window_menu);
    let prompt = h.state().session.current_prompt().expect("MENUBAR is prompting");
    assert_eq!(prompt.default.as_deref(), Some("0"));
}

/// The same through the control channel: `cmdline.script` ends at the MENUBAR prompt and its reply
/// names the default the window committed, not the one before the restore was applied.
#[test]
fn a_script_reply_at_the_menubar_prompt_shows_the_restored_default() {
    let mut h = harness();
    h.state_mut().set_native_menus(true);
    h.state_mut().ui.in_window_menu = false;
    h.run_steps(2);
    let ctx = h.ctx.clone();
    let (req, _pending) = ControlRequest::new("cmdline.script", json!({"text": "restoreinterface\nmenubar"}));
    let Outcome::Done(reply) = cadcraft_ui_egui::control::handle(h.state_mut(), &ctx, &req) else { panic!("no reply") };
    let prompt = reply["result"]["state"]["prompt"].as_str().unwrap_or_default().to_string();
    assert!(!h.state().ui.in_window_menu);
    assert!(prompt.contains("MENUBAR") && prompt.contains("<0>"), "{reply}");
}

/// The same for Window > Restore Interface chosen through the control channel while MENUBAR is
/// still prompting: the reply names the default the window committed.
#[test]
fn a_menu_invoke_reply_at_the_menubar_prompt_shows_the_restored_default() {
    let mut h = harness();
    h.state_mut().set_native_menus(true);
    h.state_mut().ui.in_window_menu = true;
    h.run_steps(2);
    h.state_mut().session.script("menubar").unwrap();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    let (req, _pending) = ControlRequest::new("ui.menu.invoke", json!({"command": "restoreinterface"}));
    let Outcome::Done(reply) = cadcraft_ui_egui::control::handle(h.state_mut(), &ctx, &req) else { panic!("no reply") };
    let prompt = reply["result"]["prompt"].as_str().unwrap_or_default().to_string();
    assert!(!h.state().ui.in_window_menu);
    assert!(prompt.contains("MENUBAR") && prompt.contains("<0>"), "{reply}");
}

/// Palettes opened on request are not part of the default arrangement, so restoring closes them.
/// The list is the dock's own, so a palette added later is covered.
#[test]
fn the_key_closes_every_palette_opened_on_request() {
    let mut h = harness();
    for panel in docking::Panel::ON_DEMAND {
        h.state_mut().run("ui.dock", json!({"operation": "open", "panel": panel})).unwrap();
        h.run_steps(3);
        assert!(h.state().ui.docking.layout().contains(panel), "{panel:?} opened");
    }
    press(&mut h);
    assert_restored(h.state());
}

/// Each layer as the drawing area shows it: name, on, frozen.
fn layer_states(app: &CadApp) -> Vec<(String, bool, bool)> {
    app.session.shown_doc().unwrap().layers.iter().map(|l| (l.name.clone(), l.on, l.frozen)).collect()
}

/// Browse Layers is a window on a running command: restoring leaves both open, and Esc still ends
/// the walk and takes the window with it.
#[test]
fn the_key_leaves_browse_layers_open_and_it_still_closes() {
    let mut h = harness();
    for (name, on) in [("shown", true), ("off", false)] {
        h.state_mut().run("layer.new", json!({"name": name})).unwrap();
        h.state_mut().run("layer.set", json!({"name": name, "on": on})).unwrap();
    }
    hide_everything(&mut h);
    let drawing = h.state().session.doc().unwrap().clone();
    let before = layer_states(h.state());
    h.state_mut().run("laywalk", Value::Null).unwrap();
    h.run_steps(4);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    let walking = layer_states(h.state());
    assert_ne!(walking, before, "the walk is showing one layer");
    press(&mut h);
    assert_restored(h.state());
    assert_eq!(layer_states(h.state()), walking);
    assert!(h.state().lay_walk.is_some() && h.state().session.layer_walk().is_some());
    assert_eq!(h.state().ui.dialog.as_deref(), Some("laywalk"));
    for _ in 0..3 {
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    let app = h.state();
    assert!(app.lay_walk.is_none() && app.session.running.is_none() && app.ui.dialog.is_none());
    assert_eq!(layer_states(app), before);
    assert_eq!(app.session.doc().unwrap(), &drawing);
}

#[test]
fn the_report_is_one_history_entry_per_line() {
    let mut h = harness();
    press(&mut h);
    let log = &h.state().session.log;
    assert!(log.iter().any(|l| l.starts_with("The drawing, undo history")), "{log:?}");
    assert!(log.iter().all(|l| !l.contains('\n')), "{log:?}");
}

#[test]
fn a_bare_function_key_is_not_the_restore_key() {
    let mut h = harness();
    h.state_mut().run("ui.toggle.toolbar", json!({"on": false})).unwrap();
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.key_press(Key::F12);
    h.run_steps(4);
    assert!(!h.state().ui.show_toolbar);
}
