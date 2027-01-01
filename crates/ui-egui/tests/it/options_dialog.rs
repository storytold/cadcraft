//! OPTIONS: the dialog opens only when typed or chosen from the menu; the JSON form reads and sets
//! the preferences; the user profile survives a restart (`profile_json` → `load_profile`).

use cadcraft_engine::Session;
use cadcraft_ui_egui::theme::Tokens;
use cadcraft_ui_egui::{CadApp, Services, menus, options};
use egui::Color32;
use serde_json::{Value, json};

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn painted_text(shapes: &[egui::epaint::ClippedShape]) -> String {
    fn collect(shape: &egui::Shape, text: &mut String) {
        match shape {
            egui::Shape::Text(s) => {
                text.push_str(s.galley.text());
                text.push('\n');
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
            _ => {}
        }
    }
    let mut text = String::new();
    shapes.iter().for_each(|s| collect(&s.shape, &mut text));
    text
}

/// Two frames (windows fade in), returning the painted text of the last.
fn render(app: &mut CadApp, ctx: &egui::Context) -> String {
    render_sized(app, ctx, egui::vec2(1600.0, 1000.0))
}

fn render_sized(app: &mut CadApp, ctx: &egui::Context, size: egui::Vec2) -> String {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
    let mut text = String::new();
    for _ in 0..2 {
        app.logic(ctx);
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        text = painted_text(&output.shapes);
        output.textures_delta.clear();
    }
    text
}

#[test]
fn typed_and_menu_open_the_dialog_json_never_does() {
    let mut a = app();
    menus::activate(&mut a, "options");
    assert_eq!(a.ui.dialog.as_deref(), Some("options"));
    for typed in ["OPTIONS", "op", "Preferences"] {
        a.ui.dialog = None;
        a.cmdline(typed);
        assert_eq!(a.ui.dialog.as_deref(), Some("options"), "{typed}");
    }
    a.ui.dialog = None;
    let all = a.run("options", json!({})).unwrap();
    assert!(a.ui.dialog.is_none(), "JSON calls never open dialogs");
    for key in ["theme", "saveFormat", "systemCursor", "modelBackground", "paperBackground", "snapMarkerSize", "OSMODE", "PICKBOX", "CURSORSIZE"] {
        assert!(all.get(key).is_some(), "{key} is reported");
    }
    a.cmdline(r#"options {"PICKBOX": 4}"#);
    assert!(a.ui.dialog.is_none());
    assert_eq!(a.session.settings.pickbox, 4.0);
    // Tools ▸ Options… is in the menu.
    let tools = menus::tree(&a).into_iter().find(|(m, _)| m == "Tools").map(|(_, e)| e).unwrap_or_default();
    assert!(tools.iter().any(|e| matches!(e, menus::Entry::Item { id, .. } if id == "options")));
}

#[test]
fn json_form_sets_interface_and_engine_preferences_all_or_nothing() {
    let mut a = app();
    let r = a
        .run(
            "options",
            json!({"theme": "light", "modelBackground": "#FFFFFF", "snapMarkerSize": 15, "systemCursor": true, "GRIPSIZE": 8, "PICKADD": 0}),
        )
        .unwrap();
    assert_eq!(r["theme"], "light");
    assert_eq!(r["modelBackground"], "#ffffff");
    assert_eq!(r["snapMarkerSize"], json!(15.0));
    assert_eq!(r["GRIPSIZE"], json!(8.0));
    assert_eq!(r["PICKADD"], json!(0));
    assert!(a.ui.system_cursor);

    // A bad interface value or engine name changes nothing.
    let before = a.run("options", json!({})).unwrap();
    for bad in [
        json!({"theme": "sepia", "PICKBOX": 9}),
        json!({"modelBackground": "#12345", "PICKBOX": 9}),
        json!({"modelBackground": 7}),
        json!({"snapMarkerSize": 400}),
        json!({"snapMarkerSize": f64::NAN}),
        json!({"historyLines": 99}),
        json!({"saveFormat": "dxf", "LUNITS": 4}),
        json!({"systemCursor": false, "PICKBOX": "big"}),
        json!("options"),
    ] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
        assert_eq!(a.run("options", json!({})).unwrap(), before, "{bad} changed nothing");
    }

    // null puts a colour back to the default; reset restores everything but the language.
    a.run("options", json!({"modelBackground": null, "interfaceLanguage": "uk"})).unwrap();
    assert_eq!(a.options.model_background, None);
    let r = a.run("options", json!({"reset": true})).unwrap();
    assert_eq!((r["theme"].clone(), r["GRIPSIZE"].clone(), r["snapMarkerSize"].clone()), (json!("dark"), json!(5.0), json!(11.0)));
    assert_eq!(r["interfaceLanguage"], "uk");
}

#[test]
fn profile_survives_a_restart_and_keeps_the_prefs_format() {
    let mut a = app();
    let prefs = a.prefs_json();
    a.run(
        "options",
        json!({"OSMODE": 7, "ORTHOMODE": 1, "AUTOSNAP": 37, "POLARANG": 45, "SNAPMODE": 1, "SNAPUNIT": [2, 2], "GRIDUNIT": [5, 5],
               "DYNMODE": 0, "DYNPIFORMAT": 1, "DYNPICOORDS": 1, "PICKBOX": 6, "APERTURE": 14, "GRIPSIZE": 9, "CURSORSIZE": 100,
               "PICKFIRST": 0, "PICKADD": 0, "QPMODE": 1, "systemCursor": true, "modelBackground": "#000000",
               "paperBackground": "#f0f0e8", "snapMarkerSize": 21}),
    )
    .unwrap();
    assert_eq!(a.prefs_json(), prefs, "the interface prefs keep their own key and format");
    let saved = a.profile_json();

    let mut b = app();
    b.load_profile(&saved);
    let (ra, rb) = (a.run("options", json!({})).unwrap(), b.run("options", json!({})).unwrap());
    assert_eq!(ra, rb);
    assert_eq!(rb["POLARANG"], json!(45.0));
    assert!(!b.session.settings.polarmode, "AUTOSNAP 37 is polar tracking off");
    assert!(b.ui.system_cursor);
}

#[test]
fn hostile_saved_profiles_are_ignored() {
    let defaults = app().run("options", json!({})).unwrap();
    for bad in [
        "".to_string(),
        "not json".into(),
        "[]".into(),
        r#"{"sysvars": "PICKBOX"}"#.into(),
        r#"{"sysvars": {"PICKBOX": "x", "LUNITS": 4, "FONTALT": "evil.ttf"}, "modelBackground": "red", "snapMarkerSize": -1}"#.into(),
        format!(r#"{{"sysvars": {{"PICKBOX": 5}}, "pad": "{}"}}"#, "x".repeat(options::MAX_PROFILE_BYTES)),
    ] {
        let mut b = app();
        b.load_profile(&bad);
        assert_eq!(b.run("options", json!({})).unwrap(), defaults, "{}", bad.get(..60).unwrap_or(&bad));
    }
}

#[test]
fn model_background_reaches_the_drawing_area_tokens() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let frame = |a: &mut CadApp| {
        let mut out = ctx.run_ui(Default::default(), |ui| a.ui(ui));
        out.textures_delta.clear();
    };
    frame(&mut a);
    assert_eq!(Tokens::get().canvas, Tokens::DARK.canvas);
    a.run("options", json!({"modelBackground": "#ffffff", "paperBackground": "#202020"})).unwrap();
    frame(&mut a);
    let t = Tokens::get();
    assert_eq!(t.canvas, Color32::WHITE);
    assert_eq!(t.paper, Color32::from_gray(0x20));
    assert!(cadcraft_ui_egui::theme::luminance(t.crosshair) < 0.5, "a dark crosshair on a white background");
    assert_ne!(t.grid_minor, Tokens::DARK.grid_minor);
    assert_eq!(t.chrome, Tokens::DARK.chrome, "the interface keeps its theme");
    a.run("options", json!({"reset": true})).unwrap();
    frame(&mut a);
    assert_eq!(Tokens::get(), Tokens::DARK);
}

#[test]
fn every_tab_renders() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    for (tab, label) in [
        ("display", "Crosshair size"),
        ("files", "Save new drawings as"),
        ("drafting", "Object snap aperture"),
        ("selection", "Pickbox size"),
        ("preferences", "Interface language"),
        ("profiles", "Reset to Defaults"),
    ] {
        a.ui.dialog = Some(format!("options:{tab}"));
        let text = render(&mut a, &ctx);
        assert!(text.contains(label), "{tab}: {text}");
        assert!(text.contains("User Preferences"), "the tab row shows");
    }
    // Unknown tabs show the first one.
    a.ui.dialog = Some("options:nope".into());
    assert!(render(&mut a, &ctx).contains("Crosshair size"));
    assert_eq!(options::PROFILE_KEY, "cadcraft.profile");
    let _: Value = serde_json::from_str(&a.profile_json()).unwrap();
}

/// The greyed-out width field, brought into its range, is no choice of the user's.
#[test]
fn showing_the_display_tab_over_a_narrow_drawing_keeps_the_command_line_width_automatic() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    a.ui.show_palettes = false;
    a.ui.show_toolsets = false;
    for docked in [false, true] {
        a.run("options", json!({ "dockCommandLine": docked })).unwrap();
        a.ui.dialog = None;
        render_sized(&mut a, &ctx, egui::vec2(340.0, 900.0));
        assert!(a.canvas.rect.unwrap().width() < 360.0, "narrower than the least width to set");
        a.ui.dialog = Some("options:display".into());
        for _ in 0..2 {
            assert!(render_sized(&mut a, &ctx, egui::vec2(340.0, 900.0)).contains("Automatic"));
        }
        assert_eq!(a.ui.cmdline_width, None, "docked: {docked}");
    }
}

#[test]
fn selection_highlight_settings_set_save_and_show_in_the_selection_tab() {
    let mut a = app();
    let r = a.run("options", json!({"selectionColor": "#FF8000", "SELECTIONEFFECT": 0, "SELECTIONPREVIEW": 1, "PREVIEWEFFECT": 1})).unwrap();
    assert_eq!((r["selectionColor"].clone(), r["SELECTIONEFFECT"].clone(), r["PREVIEWEFFECT"].clone()), (json!("#ff8000"), json!(0), json!(1)));
    // The colour reaches the drawing area's palette.
    cadcraft_ui_egui::theme::set_canvas(a.options.canvas());
    assert_eq!(Tokens::get().selection, Color32::from_rgb(0xff, 0x80, 0x00));
    for bad in [json!({"selectionColor": "orange"}), json!({"SELECTIONEFFECT": 3}), json!({"SELECTIONPREVIEW": 9})] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
    }

    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.options.selection_color, Some(Color32::from_rgb(0xff, 0x80, 0x00)));
    assert_eq!((b.session.settings.selectioneffect, b.session.settings.selectionpreview, b.session.settings.previeweffect), (0, 1, 1));
    a.run("options", json!({"selectionColor": null})).unwrap();
    assert_eq!(a.options.selection_color, None);
    cadcraft_ui_egui::theme::set_canvas(cadcraft_ui_egui::theme::Canvas::default());

    // The Selection tab is laid out as AutoCAD's.
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    a.cmdline("options");
    a.ui.dialog = Some("options:selection".into());
    let text = render(&mut a, &ctx);
    for label in [
        "Selection modes",
        "Object grouping",
        "Selection effect color",
        "Grips",
        "Show grips",
        "Object selection limit for display of grips",
        "Selection preview",
        "When a command is active",
        "When no command is active",
        "Visual Effect Settings...",
    ] {
        assert!(text.contains(label), "{label} missing from:\n{text}");
    }
    // HIGHLIGHT is typed, not offered (as in AutoCAD), so the highlight can't be switched off by
    // accident; the effects are in Visual Effect Settings, not on the tab.
    for label in ["Highlight selected objects", "Preview effect", "Dashed"] {
        assert!(!text.contains(label), "{label} offered");
    }
    // Visual Effect Settings: the preview and selection effects, the selection area and the
    // preview filter.
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_visual_effects"), true));
    let text = render(&mut a, &ctx);
    for label in [
        "Selection Preview Effect",
        "Dash",
        "Thicken",
        "Both",
        "Selected Objects Effect",
        "Dashed",
        "Selection color",
        "Selection Area Effect",
        "Indicate selection area",
        "Window selection color:",
        "Selection area opacity:",
        "Selection Preview Filter",
        "Objects on locked layers",
        "Hatches",
    ] {
        assert!(text.contains(label), "{label} missing from:\n{text}");
    }
}

/// Visual Effect Settings: each preview and selection effect choice sets its variable.
#[test]
fn the_visual_effect_choices_set_their_variables() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let mut a = app();
    a.cmdline("options");
    a.ui.dialog = Some("options:selection".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_visual_effects"), true));
    h.run_steps(2);
    for (label, v) in [("Thicken", 1), ("Both", 2), ("Dash", 0)] {
        h.get_by_label(label).click();
        h.run_steps(2);
        assert_eq!(h.state().session.settings.previeweffect, v, "{label}");
    }
    for (label, v) in [("Dashed", 0), ("Selection color", 1), ("Dashed", 0)] {
        h.get_by_label(label).click();
        h.run_steps(2);
        assert_eq!(h.state().session.settings.selectioneffect, v, "{label}");
    }
}

/// Options ▸ User Preferences: the wheel zoom speed and direction apply at once, stay after Close,
/// come back after a restart and go back to the defaults with Reset.
#[test]
fn zoom_settings_on_user_preferences_apply_at_once_and_survive_a_restart() {
    use egui::accesskit::{Action, ActionData, ActionRequest, Role};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut a = app();
    let usual = a.session.wheel_zoom_factor(40.0);
    a.ui.dialog = Some("options:preferences".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(3);
    let (target_node, target_tree) = h.get_by_role_and_label(Role::SpinButton, "Mouse wheel zoom speed").accesskit_node().locate();
    h.event(egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::SetValue,
        target_node,
        target_tree,
        data: Some(ActionData::NumericValue(20.0)),
    }));
    h.run_steps(2);
    let slower = h.state().session.wheel_zoom_factor(40.0);
    assert!(slower > 1.0 && slower < usual, "a smaller step: {slower}");
    h.get_by_label("Reverse wheel zoom direction").click();
    h.run_steps(2);
    let chosen = h.state().session.wheel_zoom_factor(40.0);
    assert!(chosen < 1.0, "reversed: {chosen}");

    let options = h.get_by_role_and_label(Role::Dialog, "Options");
    options
        .get_all_by_role_and_label(Role::Button, "Close")
        .find(|button| button.rect().is_positive() && button.rect().top() > options.rect().center().y)
        .unwrap()
        .click();
    h.run_steps(2);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(h.state().session.wheel_zoom_factor(40.0), chosen, "Close keeps the change");

    let mut b = app();
    b.load_profile(&h.state().profile_json());
    assert_eq!(b.session.wheel_zoom_factor(40.0), chosen, "after a restart");

    h.state_mut().ui.dialog = Some("options:profiles".into());
    h.run_steps(3);
    h.get_by_label("Reset to Defaults").click();
    h.run_steps(2);
    assert_eq!(h.state().session.wheel_zoom_factor(40.0), usual);
}

#[test]
fn reset_brings_back_hidden_menu_bar_toolbar_and_status_bar() {
    // #1240: with the in-window menu bar, the toolbar and the status bar hidden, OPTIONS ▸ Reset
    // to Defaults (typed, or from the right-click menu) is the way back.
    let mut a = app();
    let d = cadcraft_ui_egui::UiState::default();
    a.ui.in_window_menu = !d.in_window_menu;
    a.ui.show_toolbar = false;
    a.ui.show_status_bar = false;
    a.ui.show_command_line = false;
    a.ui.show_palettes = false;
    a.run("options", json!({"reset": true})).unwrap();
    assert_eq!(a.ui.in_window_menu, d.in_window_menu);
    assert_eq!(a.ui.show_toolbar, d.show_toolbar);
    assert_eq!(a.ui.show_status_bar, d.show_status_bar);
    assert_eq!(a.ui.show_command_line, d.show_command_line);
    assert_eq!(a.ui.show_palettes, d.show_palettes);
}

#[test]
fn zoom_on_open_is_a_keyboard_setting_kept_with_the_profile() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut a = app();
    a.ui.dialog = Some("options:files".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(3);
    let label = "Zoom to model extents on open";
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled(), Some(Toggled::False));
    let previous = "Automatic save file location";
    h.get_by_role_and_label(Role::TextInput, previous).focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::TextInput, previous).accesskit_node().is_focused());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().is_focused());
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled(), Some(Toggled::True));
    if let Ok(directory) = std::env::var("CRAFT_UI_VISUAL_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(format!("{directory}/cad-zoom-on-open.png")).unwrap();
    }
    let mut restored = app();
    restored.load_profile(&h.state().profile_json());
    assert_eq!(restored.run("options", json!({})).unwrap()["ZOOMONOPEN"], 1);
    assert!(restored.run("options", json!({"ZOOMONOPEN": 2})).is_err());
}

#[test]
fn the_open_and_save_tab_sets_what_proxy_objects_become_through_the_options_command() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    a.ui.dialog = Some("options:files".into());
    let text = render(&mut a, &ctx);
    assert!(text.contains("Proxy objects of opened drawings") && text.contains("Stay as they were read"), "{text}");
    // The choice is the profile variable the OPTIONS JSON form sets, so a script does the same.
    a.run("options", json!({"PROXYOBJECTSIMPORT": 2})).unwrap();
    assert_eq!(a.session.settings.proxy_objects_import, 2);
    assert!(render(&mut a, &ctx).contains("Become blocks"));
    // It is kept with the profile.
    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.session.settings.proxy_objects_import, 2);
    assert!(a.run("options", json!({"PROXYOBJECTSIMPORT": 3})).is_err(), "a value out of range is refused");
}

/// The filtered settings list should take less space, with Close still visible.
#[test]
fn filtering_all_settings_fits_the_dialog_to_the_list() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

    let mut a = app();
    a.ui.dialog = Some("options:advanced".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            a,
        );
    let height = |h: &Harness<'_, CadApp>| {
        let dialog = h.get_by_role_and_label(Role::Dialog, "Options");
        let rect = dialog.rect();
        let close = dialog
            .get_all_by_role_and_label(Role::Button, "Close")
            .find(|button| button.rect().is_positive() && button.rect().top() > rect.center().y)
            .expect("visible footer");
        assert!(rect.contains_rect(close.rect()));
        assert!(rect.bottom() - close.rect().bottom() < close.rect().height(), "space below Close");
        rect.height()
    };
    h.run_steps(4);
    let full = height(&h);
    h.get_by_role_and_label(Role::TextInput, "Filter").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Filter").type_text("pickbox");
    h.run_steps(4);
    let filtered = height(&h);
    assert!(filtered < full);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.run_steps(4);
    assert!(height(&h) > filtered);
}

/// With the suite's `AI-MCP` flag the AI Agents tab is the shared Agents page (folders and the
/// closed-app choice, no switch of its own); without it, one line pointing to the launcher.
#[test]
fn the_ai_agents_tab_shows_the_launchers_switch() {
    use cadcraft_ui_egui::agents::Agents;
    use craft::automation::agents::{AgentLink, AgentSwitch};
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut a = app();
    a.ui.dialog = Some("options:agents".into());
    a.agents = Agents::new(AgentLink::new(None, "CADCraft test"), AgentSwitch::fixed(false, true), None);
    let text = render(&mut a, &ctx);
    assert!(text.contains("ArtCraft Launcher") && !text.contains("Folder agents can save to"), "{text}");
    a.agents = Agents::new(AgentLink::new(None, "CADCraft test"), AgentSwitch::fixed(true, false), None);
    let text = render(&mut a, &ctx);
    for shown in ["Control Port", "Folder agents can open from", "Folder agents can save to", "is closed"] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    assert!(!text.contains("Allow Agent Control"), "the launcher's switch decides: {text}");
}

#[test]
fn browsing_options_and_language_lists_with_arrows_does_not_apply_until_commit() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let mut a = app();
    a.ui.dialog = Some("options:display".into());
    let initial_scale = a.options.interface_scale;
    let initial_theme = a.ui.theme;
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(5);

    // Open Interface scale, step with Down arrow, verify highlight moved without applying before commit, then Escape.
    let initial_scale_text = h.get_by_role_and_label(Role::ComboBox, "Interface scale").value();
    h.get_by_role_and_label(Role::ComboBox, "Interface scale").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(
        h.get_by_role_and_label(Role::ComboBox, "Interface scale").value(),
        initial_scale_text,
        "Down arrow in open scale list moves the highlighted entry"
    );
    assert_eq!(h.state().options.interface_scale, initial_scale, "Down arrow in open scale list must not apply yet");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().options.interface_scale, initial_scale, "Escape keeps original scale");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Interface scale").value(), initial_scale_text, "Escape restores shown scale");

    // Reopen Interface scale, step Down and commit with Enter.
    h.get_by_role_and_label(Role::ComboBox, "Interface scale").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(
        h.get_by_role_and_label(Role::ComboBox, "Interface scale").value(),
        initial_scale_text,
        "Down arrow moves highlighted scale before Enter"
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_ne!(h.state().options.interface_scale, initial_scale, "Enter commits the highlighted scale");

    // Open Interface theme (default Dark, last of [System, Light, Dark]), step Up, verify highlight
    // moved without applying before commit, then commit with Enter.
    let initial_theme_text = h.get_by_role_and_label(Role::ComboBox, "Interface theme").value();
    h.get_by_role_and_label(Role::ComboBox, "Interface theme").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_ne!(
        h.get_by_role_and_label(Role::ComboBox, "Interface theme").value(),
        initial_theme_text,
        "Up arrow in open theme list moves the highlighted entry"
    );
    assert_eq!(h.state().ui.theme, initial_theme, "Up arrow in open theme list must not apply yet");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_ne!(h.state().ui.theme, initial_theme, "Enter commits the highlighted theme");

    // Standalone Interface Language window: Down arrow moves highlight without switching language before commit.
    let initial_lang = h.state().ui.interface_language;
    h.state_mut().ui.dialog = Some("language".into());
    h.run_steps(5);
    let initial_lang_text = h.get_by_role_and_label(Role::ComboBox, "Interface language").value();
    h.get_by_role_and_label(Role::ComboBox, "Interface language").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(
        h.get_by_role_and_label(Role::ComboBox, "Interface language").value(),
        initial_lang_text,
        "Down arrow in Interface Language window moves the highlighted entry"
    );
    assert_eq!(h.state().ui.interface_language, initial_lang, "Down arrow in Interface Language window must not apply yet");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.interface_language, initial_lang, "Escape keeps original language");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Interface language").value(), initial_lang_text, "Escape restores shown language");

    // Reopen Interface language, step Down and commit with Enter.
    h.get_by_role_and_label(Role::ComboBox, "Interface language").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(
        h.get_by_role_and_label(Role::ComboBox, "Interface language").value(),
        initial_lang_text,
        "Down arrow moves highlighted language before Enter"
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_ne!(h.state().ui.interface_language, initial_lang, "Enter commits the highlighted language");
}

#[test]
fn escape_in_live_options_number_fields_restores_previous_setting_and_arrows_use_step() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let mut a = app();
    a.ui.dialog = Some("options:display".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(5);

    // Command line history: typing applies live, Escape restores the previous value.
    let history_before = h.state().ui.history_lines;
    let typed_history = if history_before == 12 { 15 } else { 12 };
    h.get_by_role_and_label(Role::SpinButton, "Command line history").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(typed_history.to_string()));
    h.run_steps(3);
    assert_eq!(h.state().ui.history_lines, typed_history, "typing updates history lines live");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.history_lines, history_before, "Escape restores previous history lines");

    // Crosshair size (SliderField): dragging the slider applies live, Escape while dragging restores the previous value.
    let crosshair_before = h.state().session.settings.cursorsize;
    let slider_rect = h.get_by_role_and_label(Role::Slider, "Crosshair size").rect();
    let mid = slider_rect.center();
    let dragged = egui::pos2((mid.x + 20.0).min(slider_rect.right() - 2.0), mid.y);
    h.event(egui::Event::PointerMoved(mid));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: mid, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(dragged));
    h.run_steps(2);
    assert_ne!(h.state().session.settings.cursorsize, crosshair_before, "dragging Crosshair size slider updates CURSORSIZE live");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: dragged, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(h.state().session.settings.cursorsize, crosshair_before, "Escape during slider drag restores previous CURSORSIZE");

    // Preferences tab: Largest array steps by 1000 on Up and restores on Escape.
    h.state_mut().ui.dialog = Some("options:preferences".into());
    h.run_steps(5);
    let max_before = h.state().session.settings.maxarray;
    h.get_by_role_and_label(Role::SpinButton, "Largest array").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().session.settings.maxarray, max_before + 1000, "Up steps Largest array by 1000");

    let after_step = h.state().session.settings.maxarray;
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("250000".into()));
    h.run_steps(3);
    assert_eq!(h.state().session.settings.maxarray, 250_000, "typing updates Largest array live");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.settings.maxarray, after_step, "Escape restores previous Largest array");

    // Right-Click Customization: Longer click duration steps by 10 on Up and restores on Escape.
    h.state_mut().run("options", json!({ "timeSensitiveRightClick": true })).unwrap();
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_right_click"), true));
    h.run_steps(5);
    let ms_before = h.state().options.right_click_hold_ms;
    h.get_by_role_and_label(Role::SpinButton, "Longer click duration:").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().options.right_click_hold_ms, ms_before + 10, "Up steps Longer click duration by 10 ms");

    let ms_after_step = h.state().options.right_click_hold_ms;
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("400".into()));
    h.run_steps(3);
    assert_eq!(h.state().options.right_click_hold_ms, 400, "typing updates Longer click duration live");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().options.right_click_hold_ms, ms_after_step, "Escape restores previous Longer click duration");
}

/// The open Options window on a screen of `size`, and what the tests below look at in it.
mod window {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::{CadApp, app};

    pub const TABS: [&str; 10] =
        ["Files", "Display", "Open and Save", "Drafting", "Dimensions", "Selection", "User Preferences", "Profiles", "All settings", "AI Agents"];

    pub fn open(size: egui::Vec2) -> Harness<'static, CadApp> {
        let mut a = app();
        a.ui.dialog = Some("options".into());
        let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(size).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
        h.run_steps(6);
        h
    }

    pub fn turn_to(h: &mut Harness<'_, CadApp>, tab: &str) {
        h.get_by_role_and_label(Role::Dialog, "Options").get_by_role_and_label(Role::Tab, tab).click();
        h.run_steps(6);
    }

    pub fn rect(h: &Harness<'_, CadApp>) -> egui::Rect {
        h.get_by_role_and_label(Role::Dialog, "Options").rect()
    }

    /// The first tab and the Close button of the action row.
    pub fn tab_and_close(h: &Harness<'_, CadApp>) -> (egui::Rect, egui::Rect) {
        let dialog = h.get_by_role_and_label(Role::Dialog, "Options");
        let middle = dialog.rect().center().y;
        let tab = dialog.get_by_role_and_label(Role::Tab, TABS[0]).rect();
        let close = dialog.get_all_by_role_and_label(Role::Button, "Close").find(|b| b.rect().top() > middle).expect("the Close button");
        (tab, close.rect())
    }
}

/// #5604: the window, its tabs and its Close button stay in place from tab to tab, also on a low
/// screen, where the window stays on the screen.
#[test]
fn options_keeps_its_place_and_size_on_every_tab() {
    for size in [egui::vec2(1280.0, 1000.0), egui::vec2(1280.0, 480.0)] {
        let mut h = window::open(size);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let (before, (tab_before, close_before)) = (window::rect(&h), window::tab_and_close(&h));
        assert!(screen.contains_rect(before), "{before:?} runs off {screen:?}");
        assert!(before.contains_rect(tab_before) && before.contains_rect(close_before), "{tab_before:?} or {close_before:?} outside {before:?}");
        let same = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 0.5;
        for tab in window::TABS {
            window::turn_to(&mut h, tab);
            let (now, (first, close)) = (window::rect(&h), window::tab_and_close(&h));
            assert!(same(now.min, before.min) && same(now.max, before.max), "{tab} at {size:?}: {before:?} -> {now:?}");
            assert!(same(first.min, tab_before.min), "{tab} at {size:?}: the tabs move, {tab_before:?} -> {first:?}");
            assert!(same(close.min, close_before.min), "{tab} at {size:?}: Close moves, {close_before:?} -> {close:?}");
        }
    }
}

/// #5604: on a low screen a long page scrolls to its end between the tabs and the action row.
#[test]
fn a_long_options_page_scrolls_between_the_tabs_and_close_on_a_low_screen() {
    use egui_kittest::kittest::Queryable;

    let mut h = window::open(egui::vec2(1280.0, 480.0));
    window::turn_to(&mut h, "Dimensions");
    let last = "Forget defaults for new drawings";
    h.get_by_label(last).scroll_to_me();
    h.run_steps(10);
    let (tab, close) = window::tab_and_close(&h);
    let last = h.get_by_label(last).rect();
    assert!(window::rect(&h).contains_rect(tab), "the tabs scroll away: {tab:?}");
    assert!(last.top() >= tab.bottom() && last.bottom() <= close.top(), "{last:?} is not between {tab:?} and {close:?}");
}

/// #5604: the window can still be made taller by its edge, and keeps that height on the other tabs.
#[test]
fn options_keeps_the_height_the_user_gives_it() {
    let mut h = window::open(egui::vec2(1280.0, 1000.0));
    let before = window::rect(&h);
    let (_, close_before) = window::tab_and_close(&h);
    let from = before.center_bottom() - egui::vec2(0.0, 2.0);
    let to = from + egui::vec2(0.0, 60.0);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let moved = egui::Event::PointerMoved;
    for event in [moved(from), button(from, true), moved(from.lerp(to, 0.5)), moved(to), button(to, false)] {
        h.event(event);
        h.run_steps(2);
    }
    let taller = window::rect(&h);
    assert!(taller.height() > before.height() + 30.0, "{before:?} -> {taller:?}");
    assert!(window::tab_and_close(&h).1.top() > close_before.top() + 30.0, "the action row follows the edge");
    window::turn_to(&mut h, "Profiles");
    let other = window::rect(&h);
    assert!((other.min - taller.min).length() < 0.5 && (other.max - taller.max).length() < 0.5, "{taller:?} -> {other:?}");
}
