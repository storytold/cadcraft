//! With many drawings open, every drawing stays reachable from the file tab bar (#4427): the tabs
//! narrow down to a minimum, then a drawing list at the right end holds all of them, and the
//! current drawing has its tab in view whenever it changes, also after Ctrl+Tab.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

const WIDTH: f32 = 1200.0;
/// The narrowest a drawing's tab may be (`FILE_TAB_MIN` in chrome.rs) and the widest.
const MIN: f32 = 80.0;
const MAX: f32 = 170.0;

fn title(i: usize) -> String {
    format!("Plan {i:02}.dwg")
}

/// `count` drawings open (the last one current), each with its own name.
fn harness(count: usize) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    // A session starts with one drawing.
    for _ in 1..count {
        app.run("new", json!({})).unwrap();
    }
    assert_eq!(app.session.docs.len(), count);
    for (i, doc) in app.session.docs.iter_mut().enumerate() {
        doc.title = title(i);
    }
    app.ui.start_tab = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(WIDTH, 760.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h
}

/// Whether drawing `i` has a tab in the bar.
fn has_tab(h: &Harness<'_, CadApp>, i: usize) -> bool {
    h.query_by_role_and_label(Role::Tab, &title(i)).is_some()
}

fn tab_widths(h: &Harness<'_, CadApp>, count: usize) -> Vec<f32> {
    (0..count).filter(|i| has_tab(h, *i)).map(|i| h.get_by_role_and_label(Role::Tab, &title(i)).rect().width()).collect()
}

#[test]
fn tabs_narrow_as_drawings_open_but_never_below_the_minimum() {
    let mut last = MAX;
    for count in [1, 3, 5, 8, 11, 30] {
        let h = harness(count);
        let widths = tab_widths(&h, count);
        assert!(!widths.is_empty());
        for w in &widths {
            assert!((MIN - 0.5..=MAX + 0.5).contains(w), "{count} drawings: a tab is {w} points wide");
        }
        let w = widths[0];
        assert!(w <= last + 0.5, "{count} drawings: tabs got wider ({w} after {last})");
        last = w;
    }
    assert!(last < MAX, "many drawings make the tabs narrower");
    // Two drawings keep the usual width.
    assert!((tab_widths(&harness(2), 2)[0] - MAX).abs() < 0.5);
}

#[test]
fn every_drawing_is_reachable_through_a_tab_or_the_drawing_list() {
    const COUNT: usize = 30;
    let mut h = harness(COUNT);
    assert!(h.query_by_label("Drawing list").is_some(), "the drawing list is at the right end of the bar");
    let shown: Vec<usize> = (0..COUNT).filter(|i| has_tab(&h, *i)).collect();
    assert!(shown.len() < COUNT, "not every tab fits");
    assert!(shown.contains(&(COUNT - 1)), "the current drawing has its tab");
    // Every drawing, shown or not, is in the list, and picking it switches to it.
    for i in (0..COUNT).step_by(7).chain([COUNT - 1]) {
        h.get_by_label("Drawing list").click();
        h.run_steps(3);
        let name = title(i);
        // The list scrolls: bring the entry into view, as a user would, then click it.
        h.get_all_by_role_and_label(Role::Button, &name).last().unwrap_or_else(|| panic!("{name} is not in the list")).scroll_to_me();
        h.run_steps(3);
        h.get_all_by_role_and_label(Role::Button, &name).last().unwrap().click();
        h.run_steps(5);
        assert_eq!(h.state().session.active, i, "picking {name} in the list");
        assert!(has_tab(&h, i), "{} has a tab after picking it", title(i));
    }
    // All of them are listed.
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    for i in 0..COUNT {
        assert!(h.get_all_by_role_and_label(Role::Button, &title(i)).count() > 0, "{} is not in the list", title(i));
    }
}

#[test]
fn the_list_marks_the_current_drawing() {
    let mut h = harness(30);
    h.state_mut().run("document.switch", json!({ "index": 4 })).unwrap();
    h.run_steps(3);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    let marked = |i: usize| h.get_all_by_role_and_label(Role::Button, &title(i)).last().unwrap().accesskit_node().toggled();
    assert_eq!(marked(4), Some(Toggled::True));
    assert_eq!(marked(5), Some(Toggled::False));
}

#[test]
fn the_list_shows_the_unsaved_mark() {
    let mut h = harness(30);
    h.state_mut().run("circle", json!({"center": [0, 0], "radius": 1})).unwrap();
    h.run_steps(3);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    let name = format!("{}*", title(29));
    assert!(h.get_all_by_role_and_label(Role::Button, &name).count() > 0, "{name} is not in the list");
    assert_eq!(h.get_all_by_role_and_label(Role::Button, &title(28)).count(), 1, "a saved drawing has no mark");
}

/// Painted texts: what they say, where, and whether they were cut short.
fn texts(shape: &Shape, out: &mut Vec<(String, Rect, bool)>) {
    match shape {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect(), t.galley.elided)),
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

#[test]
fn a_narrow_tab_keeps_the_unsaved_mark_inside_it() {
    let mut h = harness(30);
    h.state_mut().run("circle", json!({"center": [0, 0], "radius": 1})).unwrap();
    h.state_mut().session.docs[29].title = "A rather long drawing name for a narrow tab.dwg".into();
    h.run_steps(3);
    let tab = h.get_by_role_and_label(Role::Tab, "A rather long drawing name for a narrow tab.dwg").rect();
    assert!(tab.width() < MAX, "the tab is narrower than the widest");
    let mut found = Vec::new();
    for s in &h.output().shapes {
        texts(&s.shape, &mut found);
    }
    let mark = found.iter().find(|(t, r, _)| t == "*" && tab.contains_rect(*r));
    assert!(mark.is_some(), "the mark is not inside the tab {tab:?}: {found:?}");
}

#[test]
fn the_list_marks_no_drawing_while_the_start_tab_is_current() {
    let mut h = harness(30);
    h.get_by_role_and_label(Role::Tab, "Start").click();
    h.run_steps(3);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    for i in [0, 14, 29] {
        let marked = h.get_all_by_role_and_label(Role::Button, &title(i)).last().unwrap().accesskit_node().toggled();
        assert_eq!(marked, Some(Toggled::False), "{} is marked next to the current Start tab", title(i));
    }
}

#[test]
fn the_current_drawing_stays_in_view_after_switching() {
    let mut h = harness(30);
    for i in [0, 29, 14, 3, 22, 29] {
        h.state_mut().run("document.switch", json!({ "index": i })).unwrap();
        h.run_steps(3);
        assert!(has_tab(&h, i), "{} is current but has no tab", title(i));
        let name = title(i);
        let tab = h.get_by_role_and_label(Role::Tab, &name);
        assert!(tab.accesskit_node().is_selected() == Some(true), "{name}'s tab is not marked current");
        // The tab is inside the bar, short of the drawing list.
        assert!(tab.rect().right() <= h.get_by_label("Drawing list").rect().left() + 0.5, "{name}'s tab runs under the list");
    }
}

#[test]
fn clicking_a_visible_tab_does_not_move_the_tabs() {
    let mut h = harness(30);
    let target = (0..30).find(|i| has_tab(&h, *i) && *i != 29).unwrap() + 3;
    let before = h.get_by_role_and_label(Role::Tab, &title(target)).rect();
    h.get_by_role_and_label(Role::Tab, &title(target)).click();
    h.run_steps(5);
    assert_eq!(h.state().session.active, target);
    let after = h.get_by_role_and_label(Role::Tab, &title(target)).rect();
    assert_eq!(before, after, "the clicked tab moved under the pointer");
}

#[test]
fn ctrl_tab_to_a_hidden_drawing_brings_its_tab_into_view() {
    let ctrl = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    let mut h = harness(30);
    assert!(!has_tab(&h, 0), "the first tab starts out of sight with the last drawing current");
    h.key_press_modifiers(ctrl, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().session.active, 0);
    assert!(has_tab(&h, 0), "Ctrl+Tab wrapped to a drawing whose tab is not in view");
    h.key_press_modifiers(ctrl | Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().session.active, 29);
    assert!(has_tab(&h, 29));
}

#[test]
fn start_new_and_the_tab_menu_still_work_with_the_list() {
    let mut h = harness(30);
    h.get_by_role_and_label(Role::Tab, "Start").click();
    h.run_steps(3);
    assert!(h.state().ui.start_tab);
    h.get_by_label("New Drawing").click();
    h.run_steps(5);
    assert!(!h.state().ui.start_tab);
    assert_eq!(h.state().session.docs.len(), 31);
    let active = h.state().session.active;
    assert!(h.get_by_role_and_label(Role::Tab, &h.state().session.docs[active].title.clone()).accesskit_node().is_selected() == Some(true));
    // A tab still opens its menu on a right click.
    let shown = (0..30).find(|i| has_tab(&h, *i)).unwrap();
    h.get_by_role_and_label(Role::Tab, &title(shown)).click_secondary();
    h.run_steps(3);
    assert!(h.query_by_label("Close All Other Drawings").is_some());
}

/// The drawings that have a tab in the bar, in order.
fn visible(h: &Harness<'_, CadApp>, count: usize) -> Vec<usize> {
    (0..count).filter(|i| has_tab(h, *i)).collect()
}

fn arrow_disabled(h: &Harness<'_, CadApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

const LEFT: &str = "Scroll tabs left";
const RIGHT: &str = "Scroll tabs right";

#[test]
fn the_scroll_arrows_show_only_when_the_tabs_overflow() {
    let few = harness(5);
    assert!(few.query_by_label(LEFT).is_none() && few.query_by_label(RIGHT).is_none(), "arrows with room for every tab");
    assert!(few.query_by_label("Drawing list").is_none());
    let many = harness(30);
    assert!(many.query_by_label(LEFT).is_some() && many.query_by_label(RIGHT).is_some(), "no arrows with tabs out of sight");
    assert!(many.query_by_label("Drawing list").is_some(), "the list stays at the right end");
}

#[test]
fn the_arrows_shift_the_run_by_one_tab_without_switching_drawings() {
    let mut h = harness(30);
    let before = visible(&h, 30);
    assert_eq!(*before.last().unwrap(), 29, "the current drawing ends the run");
    h.get_by_label(LEFT).click();
    h.run_steps(3);
    let after = visible(&h, 30);
    assert_eq!(h.state().session.active, 29, "scrolling switched drawings");
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0] + 1, before[0], "one tab to the left");
    assert!(!after.contains(&29), "the current tab scrolled out of sight");
    h.get_by_label(RIGHT).click();
    h.run_steps(3);
    assert_eq!(visible(&h, 30), before, "one tab to the right, back where it was");
    assert_eq!(h.state().session.active, 29);
}

#[test]
fn the_arrows_are_dimmed_and_inert_at_the_ends_of_the_run() {
    let mut h = harness(30);
    let at_end = visible(&h, 30);
    assert!(arrow_disabled(&h, RIGHT), "nothing more to the right");
    assert!(!arrow_disabled(&h, LEFT));
    h.get_by_label(RIGHT).click();
    h.run_steps(3);
    assert_eq!(visible(&h, 30), at_end, "the dimmed arrow scrolled");
    assert_eq!(h.state().session.active, 29);
    h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
    h.run_steps(3);
    let at_start = visible(&h, 30);
    assert_eq!(at_start[0], 0);
    assert!(arrow_disabled(&h, LEFT), "nothing more to the left");
    assert!(!arrow_disabled(&h, RIGHT));
    h.get_by_label(LEFT).click();
    h.run_steps(3);
    assert_eq!(visible(&h, 30), at_start, "the dimmed arrow scrolled");
    assert_eq!(h.state().session.active, 0);
}

#[test]
fn a_new_current_drawing_still_brings_its_tab_into_view_after_scrolling() {
    let ctrl = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    let mut h = harness(30);
    for _ in 0..3 {
        h.get_by_label(LEFT).click();
        h.run_steps(3);
    }
    assert!(!has_tab(&h, 29), "the current tab is scrolled out of sight");
    // document.switch to a hidden drawing.
    assert!(!has_tab(&h, 2));
    h.state_mut().run("document.switch", json!({ "index": 2 })).unwrap();
    h.run_steps(3);
    assert!(has_tab(&h, 2), "document.switch to a hidden drawing leaves its tab out of sight");
    // Ctrl+Tab, after scrolling away again.
    for _ in 0..3 {
        h.get_by_label(RIGHT).click();
        h.run_steps(3);
    }
    assert!(!has_tab(&h, 2));
    h.key_press_modifiers(ctrl, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().session.active, 3);
    assert!(has_tab(&h, 3), "Ctrl+Tab to a hidden drawing leaves its tab out of sight");
    // Clicking a tab of the run.
    let shown = visible(&h, 30);
    let target = shown[shown.len() / 2];
    h.get_by_role_and_label(Role::Tab, &title(target)).click();
    h.run_steps(3);
    assert_eq!(h.state().session.active, target);
    assert!(has_tab(&h, target));
}

const LONG: &str = "A rather long drawing name that cannot fit the drawing list even when it is wide.dwg";

#[test]
fn the_list_keeps_the_unsaved_mark_after_a_name_that_is_cut_short() {
    let mut h = harness(30);
    h.state_mut().run("circle", json!({"center": [0, 0], "radius": 1})).unwrap();
    h.state_mut().session.docs[29].title = LONG.into();
    h.run_steps(3);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    let label = format!("{LONG}*");
    h.get_all_by_role_and_label(Role::Button, &label).last().expect("the entry").scroll_to_me();
    h.run_steps(3);
    let entry = h.get_all_by_role_and_label(Role::Button, &label).last().unwrap().rect();
    let mut found = Vec::new();
    for s in &h.output().shapes {
        texts(&s.shape, &mut found);
    }
    let name = found.iter().find(|(t, r, _)| t.starts_with("A rather") && entry.contains_rect(*r)).expect("the entry's name");
    assert!(name.2, "the name is not cut short inside the entry");
    let mark = found.iter().find(|(t, r, _)| t == "*" && entry.contains_rect(*r));
    assert!(mark.is_some_and(|(_, r, _)| r.left() >= name.1.right() - 1.0), "the mark is missing or not after the name: {found:?}");
}

#[test]
fn the_list_shows_the_full_name_on_hover_when_it_is_cut_short() {
    let mut h = harness(30);
    h.state_mut().session.docs[28].title = LONG.into();
    h.run_steps(3);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    h.get_all_by_role_and_label(Role::Button, LONG).last().expect("the entry").scroll_to_me();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Label, LONG).is_none(), "a tooltip before any hover");
    h.get_all_by_role_and_label(Role::Button, LONG).last().unwrap().hover();
    h.run_steps(8);
    assert!(h.query_by_role_and_label(Role::Label, LONG).is_some(), "no tooltip with the full name");
}

/// Scroll the run left three tabs: the current drawing (the last one) is out of sight.
fn scrolled_away(h: &mut Harness<'_, CadApp>) {
    for _ in 0..3 {
        h.get_by_label(LEFT).click();
        h.run_steps(3);
    }
    assert!(!has_tab(h, 29), "the current tab is scrolled out of sight");
}

#[test]
fn the_current_tab_stays_in_view_when_the_window_narrows_or_widens() {
    let mut h = harness(30);
    h.set_size(vec2(700.0, 760.0));
    h.run_steps(4);
    assert!(has_tab(&h, 29), "narrowing the window hid the current tab");
    h.set_size(vec2(3000.0, 760.0));
    h.run_steps(4);
    assert!(has_tab(&h, 29) && h.query_by_label("Drawing list").is_none(), "every tab fits");
    h.state_mut().run("document.switch", json!({ "index": 11 })).unwrap();
    h.run_steps(3);
    h.set_size(vec2(WIDTH, 760.0));
    h.run_steps(4);
    assert!(has_tab(&h, 11), "overflowing again hid the current tab");
}

#[test]
fn the_current_tab_stays_in_view_when_the_window_changes_after_scrolling() {
    // Scrolled away by the arrows, then the window widens until everything fits and narrows again:
    // the run follows the current drawing as soon as it is no longer held off.
    let mut h = harness(30);
    scrolled_away(&mut h);
    h.set_size(vec2(3000.0, 760.0));
    h.run_steps(4);
    h.set_size(vec2(WIDTH, 760.0));
    h.run_steps(4);
    assert!(has_tab(&h, 29), "the current tab stayed out of sight after the tabs had all fitted");
    // Scrolled away and back over the current tab: it is no longer held off, so narrowing the window
    // keeps it in view.
    let mut h = harness(30);
    h.get_by_label(LEFT).click();
    h.run_steps(3);
    h.get_by_label(RIGHT).click();
    h.run_steps(3);
    assert!(has_tab(&h, 29));
    h.set_size(vec2(700.0, 760.0));
    h.run_steps(4);
    assert!(has_tab(&h, 29), "narrowing the window hid the current tab after scrolling back over it");
}

#[test]
fn closing_the_current_drawing_after_scrolling_shows_the_one_that_takes_over() {
    let mut h = harness(30);
    scrolled_away(&mut h);
    h.state_mut().run("close", json!({ "index": 29 })).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.active, 28);
    assert!(has_tab(&h, 28), "the drawing that became current has no tab in view");
}

#[test]
fn closing_another_drawing_after_scrolling_leaves_the_run_alone() {
    let mut h = harness(30);
    scrolled_away(&mut h);
    let before = visible(&h, 30);
    h.state_mut().run("close", json!({ "index": 0 })).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.active, 28, "still the same drawing, one index lower");
    assert!(!has_tab(&h, 29) && !has_tab(&h, 0));
    // The run keeps its place by position: the same slots are shown, now one drawing further on
    // because drawing 0 is gone.
    assert_eq!(visible(&h, 30), before.iter().map(|i| i + 1).collect::<Vec<_>>());
}

#[test]
fn picking_the_current_drawing_in_the_list_brings_its_tab_into_view() {
    let mut h = harness(30);
    scrolled_away(&mut h);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    h.get_all_by_role_and_label(Role::Button, &title(29)).last().expect("the entry").scroll_to_me();
    h.run_steps(3);
    h.get_all_by_role_and_label(Role::Button, &title(29)).last().unwrap().click();
    h.run_steps(5);
    assert_eq!(h.state().session.active, 29);
    assert!(has_tab(&h, 29), "picking the current drawing left its tab out of sight");
}

#[test]
fn ctrl_shift_tab_to_a_visible_drawing_does_not_move_the_tabs() {
    let ctrl = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    let mut h = harness(30);
    let before = visible(&h, 30);
    h.key_press_modifiers(ctrl | Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().session.active, 28);
    assert_eq!(visible(&h, 30), before, "the tabs moved although drawing 28's tab was in view");
}

#[test]
fn keyboard_focus_scrolls_the_drawing_list_to_the_focused_entry() {
    let mut h = harness(30);
    h.get_by_label("Drawing list").click();
    h.run_steps(3);
    // The list is a scroll area of 360 px: its first entry is at the top, so the view runs from there.
    let first = h.get_all_by_role_and_label(Role::Button, &title(0)).last().expect("the first entry").rect();
    let view = Rect::from_min_size(first.min, vec2(first.width(), 360.0));
    let last = h.get_all_by_role_and_label(Role::Button, &title(25)).last().expect("an entry far down").rect();
    assert!(!view.contains_rect(last), "entry 25 should start below the view: {last:?} vs {view:?}");
    // Keyboard focus lands on it (as Tab or the arrow keys would take it there).
    h.get_all_by_role_and_label(Role::Button, &title(25)).last().unwrap().focus();
    h.run_steps(6);
    let now = h.get_all_by_role_and_label(Role::Button, &title(25)).last().unwrap().rect();
    assert!(view.contains_rect(now), "the focused entry is outside the list's view: {now:?} vs {view:?}");
    assert_eq!(h.state().session.active, 29, "moving focus must not switch drawings");
}
