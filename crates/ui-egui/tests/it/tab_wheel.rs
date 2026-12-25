//! The mouse wheel over a tab bar steps through its tabs (#4207): up for the previous, down for
//! the next.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Space;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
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

fn scroll(h: &mut Harness<'_, CadApp>, unit: MouseWheelUnit, source: MouseWheelSource, y: f32) {
    h.event(Event::MouseWheel { unit, delta: vec2(0.0, y), phase: TouchPhase::Move, source, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// One notch of a plain wheel.
fn notch(h: &mut Harness<'_, CadApp>, y: f32) {
    scroll(h, MouseWheelUnit::Line, MouseWheelSource::Unknown, y);
}

/// The current drawing, or None on the Start tab.
fn current(h: &Harness<'_, CadApp>) -> Option<usize> {
    let app = h.state();
    (!app.ui.start_tab).then_some(app.session.active)
}

#[test]
fn it_walks_the_drawings_and_stops_at_the_ends() {
    let mut h = harness();
    point_at(&mut h, Role::Tab, "Start");
    for (y, now) in [(-1.0, Some(2)), (1.0, Some(1)), (1.0, Some(0)), (1.0, None), (1.0, None), (-1.0, Some(0)), (-1.0, Some(1))] {
        notch(&mut h, y);
        assert_eq!(current(&h), now, "after {y}");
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
    let before = h.state().ui.dialog.clone();
    notch(&mut h, -1.0);
    assert_ne!(h.state().ui.dialog, before);
    assert_eq!(current(&h), Some(2), "nothing under the dialog moves");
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
