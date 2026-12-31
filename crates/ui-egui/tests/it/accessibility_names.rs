//! Semantic accessibility: controls expose an accessible name, not only a placeholder, and the
//! AccessKit root carries the language the interface is shown in.
//!
//! `hint_text` becomes an AccessKit placeholder, so a screen reader sees an unnamed text input
//! unless the widget is associated with a visible label (`labelled_by`) or given a name.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, i18n, menus};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

/// A 1400×900 kittest harness whose frame runs `logic` and then `ui` on the supplied app.
fn harness(app: CadApp) -> Harness<'static, CadApp> {
    Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    )
}

/// Every editable text input must advertise a non-empty accessible name: its own label or the
/// visible label it is associated with. A placeholder alone is not a name.
fn unnamed_text_inputs(h: &Harness<'_, CadApp>) -> Vec<String> {
    let text_inputs = h.query_all_by_role(Role::TextInput).chain(h.query_all_by_role(Role::MultilineTextInput));
    text_inputs
        // Craft folds its private egui editor into the public field. Only the latter
        // is part of the accessible controls.
        .filter(|node| !node.accesskit_node().is_hidden())
        .filter(|node| {
            let node = node.accesskit_node();
            node.label().as_deref().is_none_or(str::is_empty) && node.labelled_by().next().is_none()
        })
        .map(|node| {
            let value = node.accesskit_node().value().unwrap_or_default().to_string();
            let placeholder = node.accesskit_node().placeholder().unwrap_or_default().to_string();
            format!("value={value:?} placeholder={placeholder:?}")
        })
        .collect()
}

/// The Options ▸ Files autosave path field is labelled by its visible row label, and no text input in the dialog is unnamed.
#[test]
fn options_autosave_path_has_a_semantic_label() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "options");
    // The path field lives on Open and Save, not on the default Display tab.
    app.ui.dialog = Some("options:files".into());
    let h = harness(app);
    let name = "Automatic save file location";
    let field = h.get_by_role_and_label(Role::TextInput, name);
    let labelled_by: Vec<_> = field.accesskit_node().labelled_by().map(|node| node.id()).collect();
    assert_eq!(labelled_by.len(), 1, "the field is labelled by the visible row label");
    let label = h.get_all_by_role(Role::Label).find(|node| node.accesskit_node().id() == labelled_by[0]).expect("the referenced label node");
    assert_eq!(label.accesskit_node().value().as_deref(), Some(name));
    let unnamed = unnamed_text_inputs(&h);
    assert!(unnamed.is_empty(), "unnamed text inputs in OPTIONS: {unnamed:?}");
}

/// Every interactive control on every Options tab is named by the visible label beside it. The
/// harness's own strict accessibility check already runs while it settles; this test makes the
/// tab-by-tab coverage explicit and reports the offending tab in its own assertion.
#[test]
fn every_options_tab_names_its_controls() {
    for tab in ["display", "files", "drafting", "selection", "preferences", "profiles"] {
        let mut app = CadApp::new(Session::new(), Services::default());
        menus::activate(&mut app, "options");
        app.ui.dialog = Some(format!("options:{tab}"));
        let h = harness(app);
        let unnamed = h.unnamed_widgets();
        assert!(unnamed.is_empty(), "unnamed controls on Options {tab}: {unnamed:?}");
    }
}

/// The Parameters Manager's expression fields are the concrete unnamed fields the review found;
/// each one is named by the parameter's name label in the same row.
#[test]
fn parameters_manager_fields_have_a_semantic_label() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("parameters", json!({ "name": "user1", "expr": "4" })).unwrap();
    app.run("parameters", json!({ "name": "user2", "expr": "user1*2" })).unwrap();
    app.ui.dialog = Some("parameters".into());
    let h = harness(app);
    let unnamed = unnamed_text_inputs(&h);
    assert!(unnamed.is_empty(), "unnamed text inputs in the Parameters Manager: {unnamed:?}");
    let labels: Vec<String> = h
        .query_all_by_role(Role::TextInput)
        .filter(|node| !node.accesskit_node().is_hidden())
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert!(labels.iter().any(|label| label == "user1"), "the first expression field is named by its parameter: {labels:?}");
    assert!(labels.iter().any(|label| label == "user2"), "the second expression field is named by its parameter: {labels:?}");
}

/// The Plot Style Manager names every control: the table picker, the description, Model's row,
/// the style grid, and the New, Rename and Delete windows it opens.
#[test]
fn plot_style_manager_names_its_controls() {
    use cadcraft_engine::cmd::plotstyle_folder::{PlotStyleStore, set_plot_style_store};
    // Keep the test away from the user's plot style folder.
    set_plot_style_store(PlotStyleStore::memory());
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("stylesmanager", json!({ "action": "new", "name": "named.ctb" })).unwrap();
    // Model's table is the one the manager shows, so Rename and Delete are available.
    app.run("pagesetup", json!({ "layout": "Model", "plotStyleTable": "named.ctb" })).unwrap();
    app.ui.dialog = Some("stylesmanager".into());
    let mut h = harness(app);
    let unnamed = h.unnamed_widgets();
    assert!(unnamed.is_empty(), "unnamed controls in the Plot Style Manager: {unnamed:?}");
    for opener in ["New...", "Rename...", "Delete..."] {
        h.get_by_role_and_label(Role::Button, opener).click();
        h.run();
        let unnamed = h.unnamed_widgets();
        assert!(unnamed.is_empty(), "unnamed controls in the window {opener} opens: {unnamed:?}");
        h.get_by_role_and_label(Role::Button, "Cancel").click();
        h.run();
    }
}

/// The AccessKit root names the language the interface is actually shown in, so a screen reader
/// switches voice instead of reading a translated interface with the OS default.
#[test]
fn accesskit_root_carries_the_interface_language() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.interface_language = i18n::Preference::German;
    let h = harness(app);
    assert_eq!(h.state().language(), "de");
    assert_eq!(h.root().accesskit_node().data().language(), Some("de"), "the root node carries the shown language");
}

/// The Save As menus are named by their visible labels, so a screen reader announces "File type"
/// and "Version" with the value picked, not the value alone.
#[test]
fn save_as_menus_are_named_by_their_labels() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("saveas".into());
    let h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1400.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    let unnamed = h.unnamed_widgets();
    assert!(unnamed.is_empty(), "unnamed controls in Save As: {unnamed:?}");
    for name in ["File type", "Version"] {
        let menu = h.get_by_role_and_label(Role::ComboBox, name);
        assert!(menu.accesskit_node().value().is_some_and(|v| !v.is_empty()), "{name} also carries the value picked");
    }
}

/// Options ▸ Open and Save: the proxy-objects choice is a combo box named by its visible row label,
/// and says which choice it holds.
#[test]
fn options_proxy_objects_choice_is_a_named_combo_box_with_its_value() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "options");
    app.ui.dialog = Some("options:files".into());
    let mut h = harness(app);
    h.run();
    let combo = h.get_by_role_and_label(Role::ComboBox, "Proxy objects of opened drawings");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Stay as they were read"));
    assert!(combo.accesskit_node().labelled_by().next().is_some(), "labelled by the visible label");
}

#[test]
fn docked_linetype_manager_exposes_the_load_menu() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "linetype");
    let mut h = harness(app);
    h.run_steps(6);
    let panel = h.get_by_role_and_label(Role::TabPanel, "Linetype Manager");
    panel.get_by_role_and_label(Role::Button, "Load...").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "All").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Load...").click();
    h.run_steps(4);
    h.get_by_label("Every library linetype is loaded.");
}

#[test]
fn linetype_scale_field_is_visible_below_a_scrolling_list() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("linetype", json!({ "load": "*" })).unwrap();
    // The command opens a docked panel in a drawing. Exercise the fallback dialog here.
    app.ui.dialog = Some("linetype".into());
    let mut h = harness(app);
    h.run_steps(6);
    let window = h.get_by_role_and_label(Role::Dialog, "Linetype Manager").rect();
    let scale = h.get_by_role_and_label(Role::TextInput, "Global scale factor").rect();
    assert!(
        window.contains_rect(scale) && scale.height() >= h.ctx.global_style().spacing.interact_size.y - 1.0,
        "clipped scale field {scale:?} in {window:?}"
    );
}

#[test]
fn drawing_tools_keep_footer_buttons_visible_in_a_short_window() {
    for (tool, title, buttons) in [
        ("hatch", "Hatch and Gradient", &["OK", "Cancel"][..]),
        ("plot", "Plot - Model", &["Apply to Layout", "Preview", "OK", "Cancel"]),
        ("preview", "Plot Preview", &["Print...", "Close"]),
    ] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("ui.sample", json!({})).unwrap();
        if tool == "preview" {
            cadcraft_ui_egui::exchange::route(&mut app, tool).unwrap();
        } else {
            app.ui.dialog = Some(tool.into());
        }
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(9);
        if tool == "plot" {
            h.get_by_role_and_label(Role::Button, "Plot several sheets").click();
            h.run_steps(12);
        }
        let dialog = h.get_by_role_and_label(Role::Dialog, title).rect();
        let min_height = h.ctx.global_style().spacing.interact_size.y - 1.0;
        for label in buttons {
            let rect = h.query_all_by_role_and_label(Role::Button, label).last().unwrap().rect();
            assert!(dialog.contains_rect(rect) && rect.height() >= min_height, "{label} clipped in {title} at {rect:?} in {dialog:?}");
        }
    }
}

/// A window shorter than a tool's form, with any interface face: the form scrolls and the actions
/// under it stay in view, and Tab still reaches the form's last control, scrolled into view.
#[test]
fn tool_actions_stay_in_view_below_a_scrolled_form() {
    for (tool, title, buttons, last) in [
        ("hatch", "Hatch and Gradient", &["OK", "Cancel"][..], None),
        ("plot", "Plot - Model", &["Apply to Layout", "Preview", "OK", "Cancel"], Some("Plot style table")),
    ] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("ui.sample", json!({})).unwrap();
        app.ui.dialog = Some(tool.into());
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(900.0, 440.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(9);
        let dialog = h.get_by_role_and_label(Role::Dialog, title).rect();
        let min_height = h.ctx.global_style().spacing.interact_size.y - 1.0;
        for label in buttons {
            let rect = h.query_all_by_role_and_label(Role::Button, label).last().unwrap().rect();
            assert!(dialog.contains_rect(rect) && rect.height() >= min_height, "{label} clipped in {title} at {rect:?} in {dialog:?}");
        }
        let Some(name) = last else { continue };
        // The modeless dialog shares focus with the drawing. Start in its first field.
        h.get_by_role_and_label(Role::ComboBox, "Layout").focus();
        h.run_steps(4);
        let mut reached = None;
        for _ in 0..60 {
            h.key_press(egui::Key::Tab);
            h.run_steps(3);
            if let Some(control) = h.query_all_by_role_and_label(Role::ComboBox, name).find(|n| n.accesskit_node().is_focused()) {
                reached = Some(control.rect());
                break;
            }
        }
        let rect = reached.unwrap_or_else(|| panic!("Tab never reaches {name} in {title}"));
        let dialog = h.get_by_role_and_label(Role::Dialog, title).rect();
        assert!(dialog.contains_rect(rect) && rect.height() >= min_height, "focused {name} out of view in {title} at {rect:?} in {dialog:?}");
    }
}

/// The list on each page can scroll, but its tabs and the Close action should fit.
#[test]
fn options_pages_leave_room_for_tabs_and_close() {
    let mut h = harness(CadApp::new(Session::new(), Services::default()));
    for page in ["display", "files", "dimensions", "advanced"] {
        h.state_mut().ui.dialog = Some(format!("options:{page}"));
        h.run_steps(6);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Options");
        assert!(dialog.query_by_role_and_label(Role::Tab, "AI Agents").is_some(), "last tab hidden on {page}");
        let rect = dialog.rect();
        let close = dialog
            .get_all_by_role_and_label(Role::Button, "Close")
            .find(|button| button.rect().top() > rect.center().y)
            .unwrap_or_else(|| panic!("missing Close action on {page}"))
            .rect();
        assert!(
            rect.contains_rect(close) && close.height() >= h.ctx.global_style().spacing.interact_size.y - 1.0,
            "Close clipped on {page} at {close:?} in {rect:?}"
        );
    }
}
