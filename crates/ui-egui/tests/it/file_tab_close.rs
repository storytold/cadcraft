//! The close button of an inactive file tab stays while the pointer is on it, and a click on it
//! closes that drawing. It used to take the tab's hover, so the next frame dropped it and the one
//! after drew it again: the tab and its X flickered. A middle click on a tab closes it too (#5609).

use cadcraft_engine::Session;
use cadcraft_ui_egui::closing::Choice;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// The window with `new` drawings added to the first one, the last one current.
fn harness(new: usize) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    for _ in 0..new {
        app.run("new", serde_json::json!({})).unwrap();
    }
    app.ui.start_tab = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1200.0, 760.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

fn titles(h: &Harness<'_, CadApp>) -> Vec<String> {
    h.state().session.docs.iter().map(|d| d.title.clone()).collect()
}

fn current(h: &Harness<'_, CadApp>) -> String {
    let session = &h.state().session;
    session.docs[session.active].title.clone()
}

/// A middle click on the middle of the tab or button named `label`.
fn middle_click(h: &mut Harness<'_, CadApp>, role: Role, label: &str) {
    let pos = h.get_by_role_and_label(role, label).rect().center();
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(3);
}

#[test]
fn an_inactive_tabs_close_button_stays_under_the_pointer_and_closes_it() {
    let mut h = harness(2);
    assert_ne!(h.state().session.active, 0, "the first drawing's tab is inactive");
    let first = titles(&h)[0].clone();
    let open = titles(&h).len();
    // Pointing at the tab shows its close button.
    h.get_by_role_and_label(Role::Tab, &first).hover();
    h.run_steps(3);
    let close = format!("Close {first}");
    // The framework exposes the close button's tooltip with the same accessible name.
    h.get_by_role_and_label(Role::Button, &close).hover();
    for frame in 0..6 {
        h.step();
        assert!(h.query_by_role_and_label(Role::Button, &close).is_some(), "the close button is gone on frame {frame} under the pointer");
    }
    h.get_by_role_and_label(Role::Button, &close).click();
    h.run_steps(3);
    let titles = titles(&h);
    assert_eq!(titles.len(), open - 1, "one drawing closed: {titles:?}");
    assert!(!titles.contains(&first), "the clicked tab's drawing is the one closed: {titles:?}");
}

#[test]
fn a_middle_click_closes_the_tab_it_is_on() {
    let mut h = harness(3);
    let mut open = titles(&h);
    let active = current(&h);

    // Another tab than the current one: the current drawing stays current.
    let other = open.remove(0);
    assert_ne!(other, active);
    middle_click(&mut h, Role::Tab, &other);
    assert_eq!(titles(&h), open);
    assert_eq!(current(&h), active);

    // The current tab.
    open.retain(|title| *title != active);
    middle_click(&mut h, Role::Tab, &active);
    assert_eq!(titles(&h), open);

    // The X is part of the tab.
    let active = current(&h);
    open.retain(|title| *title != active);
    middle_click(&mut h, Role::Button, &format!("Close {active}"));
    assert_eq!(titles(&h), open);

    // The Start tab has no X and stays.
    middle_click(&mut h, Role::Tab, "Start");
    assert_eq!(titles(&h), open);
    assert!(!h.state().ui.start_tab, "a middle click does not pick the tab");
    assert!(h.query_by_role_and_label(Role::Tab, "Start").is_some());
}

#[test]
fn a_middle_click_on_a_changed_drawing_asks_first() {
    let mut h = harness(1);
    h.state_mut().run("circle", serde_json::json!({ "center": [0, 0], "radius": 1 })).unwrap();
    h.run_steps(3);
    let open = titles(&h);
    let changed = current(&h);

    middle_click(&mut h, Role::Tab, &changed);
    assert_eq!(h.state().close_prompt(), Some(changed.as_str()));
    assert_eq!(titles(&h), open, "nothing closes before the answer");
    h.state_mut().answer_close(Choice::Discard);
    assert!(!titles(&h).contains(&changed));
}
