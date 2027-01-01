//! The Page Setup Manager with several layouts picked: choosing the value the layout shown
//! already has still applies it to the others, which is how mixed layouts are made to match.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// An app in a window, as the other integration tests build it.
fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// Whether layout `layout` is landscape.
fn landscape(app: &CadApp, layout: &str) -> bool {
    app.session.doc().unwrap().layout(layout).unwrap().page.landscape
}

/// Choosing the value the shown layout has makes the other picked layouts match.
#[test]
fn picking_the_value_shown_makes_the_other_picked_layouts_match() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    // Layout1 is shown and landscape; Layout2 is portrait.
    app.run("pagesetup", json!({ "layout": "Layout1", "landscape": true })).unwrap();
    app.run("pagesetup", json!({ "layout": "Layout2", "landscape": false })).unwrap();
    app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
    let mut h = harness(app);
    menus::activate(h.state_mut(), "pagesetup");
    h.run_steps(5);

    // With one layout picked, choosing what it already has changes nothing.
    h.get_by_label("Landscape").click();
    h.run_steps(3);
    assert!(!landscape(h.state(), "Layout2"), "one layout picked: the other is left alone");

    // With both picked, the same click is a change for both.
    h.get_by_label("Select all").click();
    h.run_steps(3);
    h.get_by_label("Landscape").click();
    h.run_steps(3);
    assert!(landscape(h.state(), "Layout1") && landscape(h.state(), "Layout2"), "both layouts are landscape now");
}

#[test]
fn a_multi_selection_does_not_follow_the_user_into_another_drawing() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    let mut h = harness(app);
    menus::activate(h.state_mut(), "pagesetup");
    h.run_steps(4);
    h.get_by_label("Select all").click();
    h.run_steps(3);
    h.state_mut().session.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other.dxf", None);
    h.state_mut().run("pagesetup", json!({ "layout": "Layout1", "landscape": false })).unwrap();
    h.state_mut().run("pagesetup", json!({ "layout": "Layout2", "landscape": false })).unwrap();
    h.run_steps(4);
    h.get_by_label("Landscape").click();
    h.run_steps(3);
    assert!(landscape(h.state(), "Layout1"));
    assert!(!landscape(h.state(), "Layout2"), "the second drawing never had multiple layouts selected");
}

#[test]
fn repicking_current_entry_in_page_setup_and_plot_is_ignored_unless_several_sheets_are_ticked() {
    use egui::accesskit::Role;

    // 1. Page Setup Manager: re-picking the current Plot style table with one layout selected
    // runs no redundant pagesetup edit.
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    app.ui.in_window_menu = false;
    app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
    let mut h = harness(app);
    menus::activate(h.state_mut(), "pagesetup");
    h.run_steps(5);
    let rev_before = h.state().session.state().unwrap().revision;
    h.get_by_role_and_label(Role::Dialog, "Page Setup Manager").get_by_role_and_label(Role::ComboBox, "Plot style table").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "None").click();
    h.run_steps(3);
    assert_eq!(h.state().session.state().unwrap().revision, rev_before, "re-picking current Plot style table does not re-run pagesetup");

    // 2. Plot: re-picking the current Layout keeps unapplied orientation edits in the dialog,
    // unless several sheets are ticked (in which case picking the layout resets sheets to that one).
    use egui::accesskit::Toggled;
    use egui_kittest::kittest::NodeT;

    menus::activate(h.state_mut(), "plot");
    h.run_steps(5);
    let portrait_before = h.get_by_role_and_label(Role::RadioButton, "Portrait").accesskit_node().toggled() == Some(Toggled::True);
    let flip_to = if portrait_before { "Landscape" } else { "Portrait" };
    h.get_by_role_and_label(Role::RadioButton, flip_to).click();
    h.run_steps(3);
    assert_eq!(
        h.get_by_role_and_label(Role::RadioButton, flip_to).accesskit_node().toggled(),
        Some(Toggled::True),
        "unapplied orientation edit is shown in Plot"
    );
    h.get_by_role_and_label(Role::ComboBox, "Layout").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Layout1").click();
    h.run_steps(3);
    assert_eq!(
        h.get_by_role_and_label(Role::RadioButton, flip_to).accesskit_node().toggled(),
        Some(Toggled::True),
        "re-picking current Layout keeps unapplied page edits"
    );
    // Tick several sheets via "Plot several sheets" -> "All layouts", then re-pick Layout1:
    // now it resets to the single sheet and reloads Layout1's saved orientation.
    h.get_by_role_and_label(Role::Button, "Plot several sheets").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "All layouts").click();
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Layout2").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_role_and_label(Role::ComboBox, "Layout").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Layout1").click();
    h.run_steps(3);
    assert_eq!(
        h.get_by_role_and_label(Role::CheckBox, "Layout2").accesskit_node().toggled(),
        Some(Toggled::False),
        "picking Layout with several sheets ticked resets to that layout"
    );
}
