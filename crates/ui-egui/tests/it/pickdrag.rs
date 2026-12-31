//! OPTIONS checkbox and real pointer gestures share the saved PICKDRAG preference.
use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::{Action, ActionData, ActionRequest, Role};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    harness_stepping(0.25)
}

/// [`harness`] with each frame advancing egui's clock by `step` seconds.
fn harness_stepping(step: f32) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.canvas.zoom_pending = false;
    app.session.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    app.session.execute("view.set", &json!({"center":[5,0],"height":30})).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(step)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn button(h: &mut Harness<'_, CadApp>, p: Pos2, pressed: bool) {
    button_with(h, p, pressed, Modifiers::NONE);
}

fn button_with(h: &mut Harness<'_, CadApp>, p: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerMoved(p));
    h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(1);
}

fn drag(h: &mut Harness<'_, CadApp>, a: Pos2, b: Pos2) {
    button(h, a, true);
    for i in 1..=4 {
        h.event(Event::PointerMoved(a + (b - a) * (i as f32 / 4.0)));
        h.run_steps(1);
    }
    button(h, b, false);
    h.run_steps(2);
}

#[test]
fn selection_size_slider_and_number_edit_the_same_saved_preference() {
    let mut h = harness();
    h.state_mut().ui.dialog = Some("options:selection".into());
    h.run_steps(3);
    let grip = h.state().session.settings.gripsize;
    for (role, value) in [(Role::Slider, 12.0), (Role::SpinButton, 7.0)] {
        let (target_node, target_tree) = h.get_by_role_and_label(role, "Pickbox size").accesskit_node().locate();
        h.event(Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue,
            target_node,
            target_tree,
            data: Some(ActionData::NumericValue(value)),
        }));
        h.run_steps(3);
        assert_eq!(h.state().session.settings.pickbox, value);
        assert_eq!(h.state().session.settings.gripsize, grip);
    }
    let mut restored = CadApp::new(Session::new(), Services::default());
    restored.load_profile(&h.state().profile_json());
    assert_eq!(restored.session.settings.pickbox, 7.0);
}

#[test]
fn selection_tab_checkbox_updates_and_persists_the_preference() {
    let mut h = harness();
    h.state_mut().ui.dialog = Some("options:selection".into());
    h.run_steps(3);
    h.get_by_label("Select using two clicks only").click();
    h.run_steps(2);
    assert!(!h.state().session.settings.pickdrag);
    let saved = h.state().profile_json();
    let mut restored = CadApp::new(Session::new(), Services::default());
    restored.load_profile(&saved);
    assert!(!restored.session.settings.pickdrag);
    if let Some(dir) = std::env::var_os("CADCRAFT_SELECTION_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join("selection-two-clicks.png")).unwrap();
    }
    h.get_by_label("Select using two clicks only").click();
    h.run_steps(2);
    assert!(h.state().session.settings.pickdrag);
}

#[test]
fn drag_is_disabled_but_two_clicks_still_complete_the_window() {
    for prompting in [false, true] {
        let mut h = harness();
        h.state_mut().run("options", json!({"PICKDRAG":0})).unwrap();
        if prompting {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        let xf = h.state().canvas.xf.unwrap();
        let a = xf.to_screen(Vec2::new(-2.0, -2.0));
        let b = xf.to_screen(Vec2::new(12.0, 2.0));
        drag(&mut h, a, b);
        assert!(h.state().session.selection().is_empty(), "drag must not complete selection");
        h.state_mut().session.cancel();
        h.state_mut().session.set_selection(Vec::new());
        if prompting {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        button(&mut h, a, true);
        button(&mut h, a, false);
        assert!(h.state().session.pending_window.is_some());
        // The second corner is where the button goes down (#1001): a drag on from there, let go
        // elsewhere, changes nothing.
        h.run_steps(30); // Separate deliberate clicks from the double-click interval.
        let away = xf.to_screen(Vec2::new(30.0, 8.0));
        drag(&mut h, b, away);
        assert!(h.state().session.pending_window.is_none());
        assert_eq!(h.state().session.selection().len(), 1);
    }
}

#[test]
fn with_pickdeselect_a_click_on_empty_space_clears_the_selection_and_a_drag_still_adds() {
    let mut h = harness();
    h.state_mut().session.execute("line", &json!({"points":[[0,5],[10,5]]})).unwrap();
    h.state_mut().run("options", json!({"PICKDESELECT":1})).unwrap();
    h.state_mut().session.idle_click(Vec2::new(5.0, 0.0), false).unwrap();
    assert_eq!(h.state().session.selection().len(), 1);
    h.run_steps(2);
    let xf = h.state().canvas.xf.unwrap();
    let at = |x, y| xf.to_screen(Vec2::new(x, y));

    drag(&mut h, at(-2.0, 4.0), at(12.0, 6.0));
    assert_eq!(h.state().session.selection().len(), 2, "the window adds to the selection");
    h.run_steps(30);
    for window in [false, true] {
        button(&mut h, at(-2.0, -4.0), true);
        button(&mut h, at(-2.0, -4.0), false);
        assert!(h.state().session.selection().is_empty());
        assert_eq!(h.state().session.pending_window.is_some(), window, "only the second click starts a window");
        h.run_steps(30);
    }
}

#[test]
fn with_pickdeselect_only_a_plain_idle_click_on_the_spot_clears_the_selection() {
    // Shift let go before the button; a window drawn too fast to count as a drag; a command's own
    // selection. The window waits for its other corner and nothing is lost.
    for case in ["shift", "quick", "command"] {
        let mut h = harness();
        h.state_mut().ui.dialog = Some("options:selection".into());
        h.run_steps(3);
        h.get_by_label("Click empty space to clear the selection").click();
        h.run_steps(2);
        h.state_mut().ui.dialog = None;
        let xf = h.state().canvas.xf.unwrap();
        let (line, empty) = (xf.to_screen(Vec2::new(5.0, 0.0)), xf.to_screen(Vec2::new(-2.0, -4.0)));
        if case == "command" {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        button(&mut h, line, true);
        button(&mut h, line, false);
        h.run_steps(30);
        button_with(&mut h, empty, true, if case == "shift" { Modifiers::SHIFT } else { Modifiers::NONE });
        let end = if case == "quick" { empty + vec2(100.0, 0.0) } else { empty };
        // Both in one frame: the harness gives each queued event a frame of its own.
        let up = Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        h.input_mut().events.extend([Event::PointerMoved(end), up]);
        h.run_steps(1);
        let s = &mut h.state_mut().session;
        assert!(s.pending_window.is_some(), "{case}");
        if case == "command" {
            s.pending_window = None;
            s.cmdline("").unwrap();
        }
        assert_eq!(s.selection().len(), 1, "{case}");
    }
}

/// Two selected lines with PICKDESELECT on, then a click at `at` with no command running whose
/// Shift is let go just before the button.
fn shift_click_let_go_early(at: Vec2) -> Harness<'static, CadApp> {
    let mut h = harness();
    h.state_mut().session.execute("line", &json!({"points":[[0,5],[10,5]]})).unwrap();
    h.state_mut().run("options", json!({"PICKDESELECT":1})).unwrap();
    for y in [0.0, 5.0] {
        h.state_mut().session.idle_click(Vec2::new(5.0, y), false).unwrap();
    }
    h.run_steps(2);
    assert_eq!(h.state().session.selection().len(), 2);
    let p = h.state().canvas.xf.unwrap().to_screen(at);
    button_with(&mut h, p, true, Modifiers::SHIFT);
    button_with(&mut h, p, false, Modifiers::NONE);
    h.run_steps(5);
    h
}

#[test]
fn a_shift_click_let_go_early_still_removes_a_selected_line() {
    let h = shift_click_let_go_early(Vec2::new(7.5, 0.0));
    assert_eq!(h.state().session.selection().len(), 1);
}

#[test]
fn a_shift_click_let_go_early_on_empty_space_keeps_the_selection() {
    let h = shift_click_let_go_early(Vec2::new(-2.0, -4.0));
    assert_eq!(h.state().session.selection().len(), 2);
    assert!(h.state().session.pending_window.is_some(), "the click still opens a window");
}

/// A drag with Shift let go before egui calls it one is no Zoom Window, and no click where it
/// began either.
#[test]
fn a_drag_that_lost_its_shift_before_it_began_clicks_nothing() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    button_with(&mut h, xf.to_screen(Vec2::new(-2.0, -4.0)), true, Modifiers::SHIFT);
    for x in [2.0, 7.0, 12.0] {
        h.event(Event::PointerMoved(xf.to_screen(Vec2::new(x, -4.0))));
        h.run_steps(1);
    }
    button_with(&mut h, xf.to_screen(Vec2::new(12.0, -4.0)), false, Modifiers::NONE);
    h.run_steps(5);
    assert!(h.state().session.pending_window.is_none());
}

/// egui calls a press held longer than 0.8 s a drag (#2813): with the pointer still it is a
/// Shift click, not a Zoom Window of no size.
#[test]
fn a_long_held_shift_click_still_removes_a_selected_line() {
    let mut h = harness();
    h.state_mut().session.idle_click(Vec2::new(5.0, 0.0), false).unwrap();
    h.run_steps(2);
    let p = h.state().canvas.xf.unwrap().to_screen(Vec2::new(7.5, 0.0));
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    button_with(&mut h, p, true, Modifiers::SHIFT);
    h.run_steps(8);
    button_with(&mut h, p, false, Modifiers::SHIFT);
    h.run_steps(5);
    assert!(h.state().session.selection().is_empty());
}

/// The second click of a Shift+double-click lands in the view Zoom Previous brought back: it must
/// not pick there, or close the window the first click opened.
#[test]
fn a_shift_double_click_with_no_command_keeps_the_selection_and_leaves_no_window() {
    let mut h = harness_stepping(0.05);
    h.state_mut().session.execute("line", &json!({"points":[[0,5],[10,5]]})).unwrap();
    h.state_mut().run("zoom", json!({"mode":"in"})).unwrap();
    for y in [0.0, 5.0] {
        h.state_mut().session.idle_click(Vec2::new(5.0, y), false).unwrap();
    }
    h.run_steps(20);
    assert_eq!(h.state().session.selection().len(), 2);
    // At (4, 3) in this view; the same pixel is (3, 6) in the one before.
    let p = h.state().canvas.xf.unwrap().to_screen(Vec2::new(4.0, 3.0));
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    for pressed in [true, false, true, false] {
        button_with(&mut h, p, pressed, Modifiers::SHIFT);
    }
    h.run_steps(5);
    assert_eq!(h.state().session.selection().len(), 2);
    assert!(h.state().session.pending_window.is_none());
}

/// A Shift press held for a running command is not an idle click when the command ends before the
/// button comes up.
#[test]
fn a_shift_click_of_a_cancelled_command_opens_no_window() {
    let mut h = harness();
    h.state_mut().session.start("line").unwrap();
    h.run_steps(2);
    let p = h.state().canvas.xf.unwrap().to_screen(Vec2::new(-2.0, -4.0));
    button_with(&mut h, p, true, Modifiers::SHIFT);
    h.state_mut().session.cancel();
    button_with(&mut h, p, false, Modifiers::SHIFT);
    h.run_steps(5);
    assert!(h.state().session.pending_window.is_none());
}

#[test]
fn default_mode_keeps_drag_selection_available() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    drag(&mut h, xf.to_screen(Vec2::new(-2.0, -2.0)), xf.to_screen(Vec2::new(12.0, 2.0)));
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.selection().len(), 1);
}

/// A line that left the selection keeps no hot grip: stretching another line's grip leaves it
/// alone, also when it was deselected by two clicks that reached the app in one frame.
#[test]
fn a_deselected_line_is_not_stretched_with_the_others() {
    for one_frame in [false, true] {
        let mut h = harness();
        h.state_mut().session.execute("line", &json!({"points":[[0,5],[10,5]]})).unwrap();
        h.state_mut().run("options", json!({"PICKDESELECT":1})).unwrap();
        for y in [0.0, 5.0] {
            h.state_mut().session.idle_click(Vec2::new(5.0, y), false).unwrap();
        }
        let xf = h.state().canvas.xf.unwrap();
        let at = |x, y| xf.to_screen(Vec2::new(x, y));
        h.hover_at(at(5.0, -3.0));
        h.run_steps(2);
        let click = |h: &mut Harness<'_, CadApp>, p, modifiers| {
            button_with(h, p, true, modifiers);
            button_with(h, p, false, modifiers);
            h.run_steps(5);
        };
        for y in [0.0, 5.0] {
            click(&mut h, at(10.0, y), Modifiers::SHIFT);
        }
        assert_eq!(h.state().canvas.hot_grips.len(), 2);

        if one_frame {
            // Empty space, then the second line.
            for pos in [at(-3.0, -4.0), at(2.5, 5.0)] {
                h.input_mut().events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    h.input_mut().events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                }
            }
            h.run_steps(5);
        } else {
            click(&mut h, at(7.5, 0.0), Modifiers::SHIFT);
        }
        assert_eq!(h.state().session.selection().len(), 1, "one frame: {one_frame}");

        click(&mut h, at(10.0, 5.0), Modifiers::NONE);
        click(&mut h, at(9.0, 5.0), Modifiers::NONE);
        let model = &h.state().session.doc().unwrap().model;
        let ends: Vec<f64> = model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.x) } else { None }).collect();
        assert_eq!(ends[0], 10.0, "the deselected line stays; one frame: {one_frame}");
        assert!(ends[1] < 9.5, "the selected line is stretched: {ends:?}");
    }
}
