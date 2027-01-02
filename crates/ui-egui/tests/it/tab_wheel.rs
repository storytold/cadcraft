//! The mouse wheel over a tab bar steps through its tabs (#4207): up for the previous, down for
//! the next. Over the drawings it does what Ctrl+Tab does, without the Start tab (#5602).

use cadcraft_engine::Session;
use cadcraft_engine::doc::Space;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// Three drawings open, the last one current.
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

/// Puts the pointer on the tab named `label`.
fn point_at(h: &mut Harness<'_, CadApp>, role: Role, label: &str) {
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
}

/// The event of one notch of a plain wheel.
fn wheel(y: f32) -> Event {
    let (unit, source) = (MouseWheelUnit::Line, MouseWheelSource::Unknown);
    Event::MouseWheel { unit, delta: vec2(0.0, y), phase: TouchPhase::Move, source, modifiers: Modifiers::NONE }
}

fn scroll(h: &mut Harness<'_, CadApp>, unit: MouseWheelUnit, source: MouseWheelSource, y: f32) {
    h.event(Event::MouseWheel { unit, delta: vec2(0.0, y), phase: TouchPhase::Move, source, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// One notch of a plain wheel.
fn notch(h: &mut Harness<'_, CadApp>, y: f32) {
    h.event(wheel(y));
    h.run_steps(3);
}

/// Notches that come in one frame. `Harness::event` would give each a frame of its own.
fn notches_at_once(h: &mut Harness<'_, CadApp>, ys: &[f32]) {
    h.input_mut().events.extend(ys.iter().map(|y| wheel(*y)));
    h.run_steps(3);
}

/// The current drawing, or None on the Start tab.
fn current(h: &Harness<'_, CadApp>) -> Option<usize> {
    let app = h.state();
    (!app.ui.start_tab).then_some(app.session.active)
}

#[test]
fn it_walks_the_drawings_round_without_the_start_tab() {
    let mut h = harness();
    point_at(&mut h, Role::Tab, "Start");
    for (y, now) in [(-1.0, 0), (1.0, 2), (1.0, 1), (1.0, 0), (1.0, 2), (-1.0, 0), (-1.0, 1)] {
        notch(&mut h, y);
        assert_eq!(current(&h), Some(now), "after {y}");
    }
    // Every notch of a frame counts.
    notches_at_once(&mut h, &[1.0, 1.0]);
    assert_eq!(current(&h), Some(2), "past the first drawing to the last");
}

#[test]
fn it_leaves_the_start_tab_for_the_current_drawing() {
    let mut h = harness();
    h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
    point_at(&mut h, Role::Tab, "Start");
    for y in [1.0, -1.0] {
        h.state_mut().ui.start_tab = true;
        h.run_steps(3);
        notch(&mut h, y);
        assert_eq!(current(&h), Some(1), "after {y}");
    }
}

#[test]
fn it_takes_the_notches_of_one_frame_in_order_from_the_start_tab() {
    let mut h = harness();
    h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
    point_at(&mut h, Role::Tab, "Start");
    // The first notch only leaves the Start tab, the one after it goes on, though the two cancel.
    for (ys, now) in [([1.0, -1.0], 2), ([-1.0, 1.0], 0)] {
        h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
        h.state_mut().ui.start_tab = true;
        h.run_steps(3);
        notches_at_once(&mut h, &ys);
        assert_eq!(current(&h), Some(now), "after {ys:?}");
    }
}

#[test]
fn it_stays_with_no_other_drawing_to_go_to() {
    let mut h = harness();
    for _ in 0..2 {
        h.state_mut().run("close", json!({})).unwrap();
    }
    h.state_mut().start("line");
    point_at(&mut h, Role::Tab, "Start");
    for y in [1.0, -1.0] {
        notch(&mut h, y);
        assert_eq!(current(&h), Some(0), "one drawing, after {y}");
    }
    assert!(h.state().session.running.is_some(), "the command waits on");
    h.state_mut().run("closeall", json!({})).unwrap();
    h.state_mut().ui.start_tab = true;
    h.run_steps(3);
    for y in [1.0, -1.0] {
        notch(&mut h, y);
        assert_eq!(current(&h), None, "no drawing, after {y}");
    }
}

#[test]
fn it_walks_the_layouts_and_leaves_the_drawings_alone() {
    let mut h = harness();
    let names: Vec<String> = {
        let mut layouts: Vec<_> = h.state().session.doc().unwrap().layouts.iter().collect();
        layouts.sort_by_key(|l| l.tab_order);
        layouts.iter().map(|l| l.name.clone()).collect()
    };
    let space = |h: &Harness<'_, CadApp>| h.state().session.state().unwrap().space.clone();
    point_at(&mut h, Role::Tab, "Model");
    notch(&mut h, 1.0);
    assert_eq!(space(&h), Space::Model, "Model is the first");
    for name in &names {
        notch(&mut h, -1.0);
        assert_eq!(space(&h), Space::Paper(name.clone()));
    }
    notch(&mut h, 1.0);
    assert_eq!(space(&h), Space::Paper(names[names.len() - 2].clone()));
    assert_eq!(current(&h), Some(2));
}

#[test]
fn it_walks_the_options_tabs() {
    let mut h = harness();
    h.state_mut().ui.dialog = Some("options".into());
    h.run_steps(3);
    let at = h.get_all_by_label("Profiles").last().unwrap().rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    notch(&mut h, -1.0);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("options:files"), "the tab after Display");
    assert_eq!(current(&h), Some(2), "nothing under the dialog moves");
}

/// The wheel leaves a text field as a click on a tab does: what was typed is applied, though the
/// page with the field goes.
#[test]
fn a_path_typed_in_options_is_applied_before_the_tab_turns() {
    let mut h = harness();
    for (path, leaves) in [("plan.dwt", false), ("site.dwt", true)] {
        h.state_mut().ui.dialog = Some("options:files".into());
        h.run_steps(3);
        h.get_by_role_and_label(Role::TextInput, "Default template").focus();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(path.into()));
        h.run_steps(2);
        let at = h.get_all_by_label("Profiles").last().unwrap().rect().center();
        h.event(Event::PointerMoved(at));
        h.run_steps(2);
        // To the first tab, no further, and back: the field is not left.
        notches_at_once(&mut h, &[1.0, 1.0, 1.0, -1.0, -1.0]);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("options:files"));
        assert!(h.get_by_role_and_label(Role::TextInput, "Default template").is_focused());
        if leaves {
            // The pointer is off the tabs in the frame after the notch.
            h.event(wheel(1.0));
            h.event(Event::PointerMoved(pos2(5.0, 5.0)));
            h.run_steps(3);
        } else {
            notch(&mut h, 1.0);
        }
        assert_eq!(h.state().session.settings.qnewtemplate, path);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("options:display"), "the pointer leaves: {leaves}");
    }
}

#[test]
fn a_notch_is_one_tab_however_the_wheel_reports_it() {
    let mut h = harness();
    point_at(&mut h, Role::Tab, "Start");
    // Parts of a notch add up.
    for now in [Some(2), Some(2), Some(1)] {
        notch(&mut h, 0.34);
        assert_eq!(current(&h), now);
    }
    // macOS makes a notch many lines, or a part of one.
    scroll(&mut h, MouseWheelUnit::Line, MouseWheelSource::Wheel, -14.0);
    assert_eq!(current(&h), Some(2));
    scroll(&mut h, MouseWheelUnit::Line, MouseWheelSource::Wheel, 0.1);
    assert_eq!(current(&h), Some(1));
    // A swipe on a trackpad is not a wheel.
    scroll(&mut h, MouseWheelUnit::Point, MouseWheelSource::Trackpad, 300.0);
    assert_eq!(current(&h), Some(1));
}

#[test]
fn it_stays_with_a_key_held_or_a_list_open() {
    let mut h = harness();
    point_at(&mut h, Role::Tab, "Model");
    for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND] {
        let event = Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers,
        };
        h.event(event);
        h.run_steps(3);
        assert_eq!(h.state().session.state().unwrap().space, Space::Model, "{modifiers:?}");
    }
    h.get_by_label("Layout list").click();
    h.run_steps(3);
    point_at(&mut h, Role::Tab, "Model");
    notch(&mut h, -1.0);
    assert_eq!(h.state().session.state().unwrap().space, Space::Model, "the list is open");
}
