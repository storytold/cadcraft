//! The Options button: a gear in the top right corner that no interface toggle hides, so the
//! preferences are always one click away.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// The app with one drawing in a window `width` points wide, a few frames run.
fn harness(width: f32) -> Harness<'static, CadApp> {
    let mut session = Session::empty();
    session.open_drawing(Drawing::new_metric(), "Options button", None);
    let app = CadApp::new(session, Services::default());
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(width, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// Click the button named Options, by its accessibility label, and check the dialog opened.
fn click_options(h: &mut Harness<'static, CadApp>) {
    h.state_mut().ui.dialog = None;
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("options"));
}

/// With the default interface, the gear opens Options.
#[test]
fn the_options_button_opens_the_options_dialog() {
    let mut h = harness(1600.0);
    click_options(&mut h);
}

/// With every bar, palette and panel hidden, and on the start page, the gear is still there.
#[test]
fn no_interface_toggle_hides_the_options_button() {
    let mut h = harness(1600.0);
    {
        let ui = &mut h.state_mut().ui;
        ui.show_toolbar = false;
        ui.show_status_bar = false;
        ui.in_window_menu = false;
        ui.show_file_tabs = false;
        ui.show_toolsets = false;
        ui.show_palettes = false;
        ui.show_command_line = false;
        ui.show_viewcube = false;
    }
    h.run_steps(3);
    click_options(&mut h);
    // The start page too.
    h.state_mut().ui.start_tab = true;
    h.run_steps(3);
    click_options(&mut h);
}

/// A window too narrow for the tool bar still shows the gear.
#[test]
fn a_narrow_window_still_shows_it() {
    let mut h = harness(420.0);
    click_options(&mut h);
}

/// Review of #2166: where the app draws the title row with the window's buttons at its right end
/// (GNOME on Wayland), the gear is below that row and doesn't cover Close.
#[test]
fn the_options_button_is_below_a_title_row_with_window_buttons() {
    let mut h = harness(1600.0);
    let plain = h.get_by_role_and_label(Role::Button, "Options").rect().top();
    h.state_mut().integrated_titlebar = true;
    h.run_steps(3);
    let below = h.get_by_role_and_label(Role::Button, "Options").rect().top();
    // The row is the framework's `size.bar.title`, 38 pt.
    assert!(below >= plain + 38.0, "{plain} -> {below}");
    click_options(&mut h);
}

/// Review of #2166: with the Tool Bar and the in-window menu bar hidden, the file tab bar is the top
/// row and runs under the gear. Its drawing list button stays clear of the gear and opens the list.
#[test]
fn the_drawing_list_button_is_clear_of_the_gear() {
    let mut h = harness(1600.0);
    for i in 0..30 {
        h.state_mut().session.open_drawing(Drawing::new_metric(), &format!("Plan {i:02}.dwg"), None);
    }
    {
        let ui = &mut h.state_mut().ui;
        ui.show_toolbar = false;
        ui.in_window_menu = false;
        ui.start_tab = false;
    }
    h.run_steps(5);
    let gear = h.get_by_role_and_label(Role::Button, "Options").rect();
    let list = h.get_by_label("Drawing list").rect();
    assert!(!gear.intersects(list), "the gear {gear:?} covers the drawing list button {list:?}");
    let last = h.get_by_role_and_label(Role::Tab, "Plan 29.dwg").rect();
    assert!(last.right() <= gear.left(), "the last tab {last:?} runs under the gear {gear:?}");
    h.state_mut().ui.dialog = None;
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog, None, "the click went to the gear");
    assert!(h.get_all_by_role_and_label(Role::Button, "Plan 00.dwg").count() > 0, "the drawing list did not open");
}
