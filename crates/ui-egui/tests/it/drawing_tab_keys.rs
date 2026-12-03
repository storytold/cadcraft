//! Ctrl+Tab and Ctrl+Shift+Tab (Control on macOS too, since Cmd+Tab switches applications) move to
//! the next and the previous open drawing.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use serde_json::json;

/// The modifier that `document.next` binds on this platform (see `builtin_shortcuts` in `menus.rs`).
fn next_drawing_modifier() -> Modifiers {
    if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND }
}

/// Three drawings open, the last one current, the command line empty.
fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    for _ in 0..2 {
        app.run("new", json!({})).unwrap();
    }
    app.ui.start_tab = false;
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

fn press(h: &mut Harness<'_, CadApp>, modifiers: Modifiers) -> usize {
    h.key_press_modifiers(modifiers, Key::Tab);
    h.run_steps(3);
    h.state().session.active
}

#[test]
fn ctrl_tab_walks_the_open_drawings_round_and_shift_walks_back() {
    let command = next_drawing_modifier();
    let mut h = harness();
    assert_eq!(h.state().session.active, 2);
    assert_eq!(press(&mut h, command), 0, "after the last drawing comes the first");
    assert_eq!(press(&mut h, command), 1);
    assert_eq!(press(&mut h, command | Modifiers::SHIFT), 0);
    assert_eq!(press(&mut h, command | Modifiers::SHIFT), 2, "before the first drawing comes the last");
}

#[test]
fn ctrl_tab_leaves_the_start_tab_for_the_current_drawing() {
    let mut h = harness();
    h.state_mut().ui.start_tab = true;
    assert_eq!(press(&mut h, next_drawing_modifier()), 2, "the current drawing stays current");
    assert!(!h.state().ui.start_tab, "the Start tab is left");
}

#[test]
fn plain_tab_still_leaves_the_drawings_alone() {
    let mut h = harness();
    assert_eq!(press(&mut h, Modifiers::NONE), 2);
}

#[test]
fn ctrl_tab_with_one_drawing_leaves_a_running_command_alone() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.ui.start_tab = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.state_mut().start("line");
    assert!(h.state().session.running.is_some());
    assert_eq!(press(&mut h, next_drawing_modifier()), 0);
    assert_eq!(press(&mut h, next_drawing_modifier() | Modifiers::SHIFT), 0);
    assert!(h.state().session.running.is_some(), "with nothing to move to, the command waits on");
}
