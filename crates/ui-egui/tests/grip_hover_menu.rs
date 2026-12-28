//! Resting the cursor on a multifunctional grip opens its menu, as in AutoCAD (gaps U5).

use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// A selected three-vertex polyline: its first vertex is a grip with Add and Remove Vertex.
fn harness() -> Harness<'static, CadApp> {
    let mut session = Session::empty();
    session.open_drawing(cadcraft_engine::doc::Drawing::new_imperial(), "Grip menu", None);
    session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.run("pline", json!({ "vertices": [[20, 50], [50, 50], [80, 70]] })).unwrap();
    let all = app.session.doc().unwrap().model.handles();
    app.session.set_selection(all);
    app.canvas.zoom_pending = false;
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

fn screen(h: &Harness<'_, CadApp>, p: Vec2) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(p)
}

fn grip(h: &Harness<'_, CadApp>) -> Pos2 {
    screen(h, Vec2::new(20.0, 50.0))
}

/// Keep the pointer where it is for `secs` (frames of 0.05 s).
fn wait(h: &mut Harness<'_, CadApp>, secs: f32) {
    h.run_steps((secs / 0.05).round() as usize);
}

/// "Add Vertex" is only ever drawn by the grip menu.
fn menu_open(h: &Harness<'_, CadApp>) -> bool {
    h.query_by_label("Add Vertex").is_some()
}

#[test]
fn resting_on_a_grip_opens_its_menu() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h), "the menu opens after the cursor rests on the grip");
    assert!(h.state().session.running.is_none(), "hovering doesn't start a grip edit");
    if let Some(directory) = std::env::var_os("CADCRAFT_GRIP_SHOTS").map(std::path::PathBuf::from) {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(directory.join("grip-hover-menu.png")).unwrap();
    }
}

#[test]
fn passing_over_a_grip_does_not_open_its_menu() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 0.25);
    assert!(!menu_open(&h), "a quarter of a second is shorter than the delay");
}

#[test]
fn no_menu_while_the_button_is_held_on_the_grip() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    // Dragging the grip, still inside its box.
    h.event(Event::PointerMoved(at + vec2(2.0, 1.0)));
    wait(&mut h, 1.0);
    assert!(!menu_open(&h), "a grip being dragged shows no menu");
}

#[test]
fn moving_away_closes_the_menu() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h));
    let away = screen(&h, Vec2::new(50.0, 20.0));
    h.event(Event::PointerMoved(away));
    h.run_steps(2);
    assert!(!menu_open(&h), "the menu closes once the cursor leaves the grip");
}

#[test]
fn choosing_from_the_hover_menu_runs_the_option() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    h.get_by_label("Add Vertex").click();
    h.run_steps(3);
    let prompt = h.state().session.prompt_text();
    assert!(prompt.contains("ADD VERTEX"), "{prompt}");
    assert!(!menu_open(&h), "the menu closes after a choice");
}

#[test]
fn right_click_on_a_grip_still_opens_its_menu() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    // Still well short of the hover delay.
    h.run_steps(3);
    assert!(menu_open(&h), "right-click opens the menu without waiting");
}

/// A segment midpoint grip is flatter than a vertex grip: the menu still starts where it ends.
#[test]
fn the_cursor_can_go_from_a_midpoint_grip_down_to_its_menu() {
    let mut h = harness();
    let at = screen(&h, Vec2::new(35.0, 50.0));
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h));
    for dy in 1..=30u8 {
        h.event(Event::PointerMoved(at + vec2(4.0, f32::from(dy))));
        h.run_steps(2);
        assert!(menu_open(&h), "the menu closed {dy} points below the grip");
    }
}

#[test]
fn no_details_card_on_a_grip_with_a_menu() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(h.state().canvas.hover_details().is_none());
    // Along the segment, off every grip, the card comes back.
    let on_line = screen(&h, Vec2::new(27.0, 50.0));
    h.event(Event::PointerMoved(on_line));
    wait(&mut h, 1.0);
    assert!(h.state().canvas.hover_details().is_some(), "the card still shows away from grips");
}

#[test]
fn no_menu_while_a_grip_is_hot() {
    let mut h = harness();
    let other = screen(&h, Vec2::new(80.0, 70.0));
    h.event(Event::PointerMoved(other));
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: other, button: PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
    }
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_eq!(h.state().canvas.hot_grips.len(), 1, "Shift+click made a grip hot");
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(!menu_open(&h));
}

#[test]
fn no_menu_while_the_shortcut_menu_is_open() {
    let mut h = harness();
    let empty = screen(&h, Vec2::new(70.0, 30.0));
    h.event(Event::PointerMoved(empty));
    h.event(Event::PointerButton { pos: empty, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    wait(&mut h, 0.6);
    h.event(Event::PointerButton { pos: empty, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx), "the shortcut menu is open");
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(!menu_open(&h));
}

#[test]
fn esc_closes_only_the_menu_until_the_cursor_leaves_the_grip() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h));
    let selected = h.state().session.selection();
    for pressed in [true, false] {
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    h.run_steps(2);
    assert!(!menu_open(&h));
    assert_eq!(h.state().session.selection(), selected, "the selection stays");
    wait(&mut h, 1.0);
    assert!(!menu_open(&h), "still on the grip");
    assert!(h.state().canvas.hover_details().is_none(), "no card takes the menu's place");
    let away = screen(&h, Vec2::new(50.0, 20.0));
    h.event(Event::PointerMoved(away));
    h.run_steps(2);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h), "opens again after leaving");
}

#[test]
fn no_menu_in_layout_mode() {
    let mut h = harness();
    h.state_mut().run("ui.toggle.layoutmode", json!({ "on": true })).unwrap();
    h.run_steps(3);
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(!menu_open(&h), "the mode leaves the drawing's grips alone");
}

#[test]
fn an_open_menu_closes_while_a_button_is_held() {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!menu_open(&h), "panning from the grip shows no menu");
}

/// Two drawings with the same polyline under the same handle, both selected; the second is current.
fn two_drawings() -> Harness<'static, CadApp> {
    let mut h = harness();
    let first = h.state().session.doc().unwrap().model.handles();
    let app = h.state_mut();
    app.session.open_drawing(cadcraft_engine::doc::Drawing::new_imperial(), "Second", None);
    app.session.execute("view.set", &json!({"center":[50,50],"height":100})).unwrap();
    app.run("pline", json!({ "vertices": [[20, 50], [50, 50], [80, 70]] })).unwrap();
    let second = app.session.doc().unwrap().model.handles();
    assert_eq!(first, second, "handles are counted per drawing");
    app.session.set_selection(second);
    app.canvas.zoom_pending = false;
    h.run_steps(5);
    h
}

fn switch_drawing(h: &mut Harness<'_, CadApp>) {
    let before = h.state().session.active;
    let ctrl = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    h.key_press_modifiers(ctrl, egui::Key::Tab);
    h.run_steps(3);
    assert_ne!(h.state().session.active, before, "Ctrl+Tab moved to the other drawing");
}

#[test]
fn switching_drawings_closes_the_hover_menu() {
    let mut h = two_drawings();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    let item = h.get_by_label("Add Vertex").rect().center();
    h.event(Event::PointerMoved(item));
    h.run_steps(2);
    assert!(menu_open(&h), "the pointer is on the menu");
    switch_drawing(&mut h);
    assert!(!menu_open(&h), "the menu belonged to the other drawing");
}

#[test]
fn switching_drawings_closes_the_right_click_grip_menu() {
    let mut h = two_drawings();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(3);
    assert!(menu_open(&h));
    switch_drawing(&mut h);
    assert!(!menu_open(&h), "the menu belonged to the other drawing");
    assert!(!egui::Popup::is_any_open(&h.ctx), "no other menu takes its place");
}

#[test]
fn a_menu_closed_with_esc_still_opens_in_another_drawing() {
    let mut h = two_drawings();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    for pressed in [true, false] {
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    h.run_steps(2);
    assert!(!menu_open(&h));
    switch_drawing(&mut h);
    wait(&mut h, 1.0);
    assert!(menu_open(&h), "that Esc was for the other drawing's grip");
}

/// Open the hover menu, then send `line`, Enter and `more` keys in one batch.
fn enter_line_over_the_menu(more: &[egui::Key]) -> Harness<'static, CadApp> {
    let mut h = harness();
    let at = grip(&h);
    h.event(Event::PointerMoved(at));
    wait(&mut h, 1.0);
    assert!(menu_open(&h));
    // One frame for all of it, as keys typed quickly arrive.
    h.input_mut().events.push(Event::Text("line".into()));
    for key in [egui::Key::Enter].iter().chain(more) {
        h.input_mut().events.push(Event::Key { key: *key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    }
    h.run_steps(3);
    h
}

#[test]
fn esc_after_an_enter_that_started_a_command_cancels_it() {
    assert!(enter_line_over_the_menu(&[]).state().session.running.is_some(), "Enter starts the command");
    let h = enter_line_over_the_menu(&[egui::Key::Escape]);
    assert!(h.state().session.running.is_none(), "Esc cancels the command Enter started");
}
