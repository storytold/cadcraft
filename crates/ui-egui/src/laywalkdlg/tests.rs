use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::Services;

type H = Harness<'static, CadApp>;

/// Layers L00 to L39 beside layer 0, with a line on L00 and two on L01.
fn window() -> H {
    let mut s = cadcraft_engine::Session::new();
    for i in 0..40 {
        s.execute("layer.new", &json!({ "name": format!("L{i:02}"), "current": true })).unwrap();
        for j in 0..[1, 2].get(i).copied().unwrap_or(0) {
            s.execute("line", &json!({ "points": [[0, i + j], [9, i + j]] })).unwrap();
        }
    }
    let mut app = CadApp::new(s, Services::default());
    app.ui.start_tab = false;
    app.cmdline("laywalk");
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1000.0, 760.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn shown(h: &H) -> Vec<String> {
    let d = h.state().session.shown_doc().unwrap();
    let mut v: Vec<String> = d.layers.iter().filter(|l| l.on && !l.frozen).map(|l| l.name.clone()).collect();
    v.sort();
    v
}

fn press(h: &mut H, m: Modifiers, key: Key) {
    h.key_press_modifiers(m, key);
    h.run_steps(3);
}

fn focused(h: &H) -> Option<egui::Id> {
    h.ctx.memory(|m| m.focused())
}

/// The keyboard alone looks through the layers, and Esc leaves the drawing as it was.
#[test]
fn the_arrow_keys_show_the_layer_they_reach() {
    let mut h = window();
    let before = h.state().session.state().unwrap().doc.clone();
    assert_eq!(focused(&h), Some(row_id("0")), "the list has the keyboard when the window opens");
    // Defpoints comes first.
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(shown(&h), ["L00"]);
    assert_eq!(focused(&h), Some(row_id("l00")), "the focus itself moves");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(shown(&h), ["L01"]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(shown(&h), ["L01", "L02", "L03"]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(shown(&h), ["L01", "L02"], "Shift back takes the end off again");
    // Ctrl or Cmd moves without choosing; with Space it adds.
    press(&mut h, Modifiers::COMMAND, Key::ArrowDown);
    press(&mut h, Modifiers::COMMAND, Key::ArrowDown);
    assert_eq!(shown(&h), ["L01", "L02"]);
    press(&mut h, Modifiers::COMMAND, Key::Space);
    assert_eq!(shown(&h), ["L01", "L02", "L04"]);
    // A row outside the part of the list on show is scrolled to and takes the focus.
    press(&mut h, Modifiers::NONE, Key::End);
    let last = h.state().session.layer_walk().unwrap().layers.last().unwrap().key();
    assert_eq!(focused(&h), Some(row_id(&last)));
    press(&mut h, Modifiers::NONE, Key::PageUp);
    assert_eq!(shown(&h).len(), 1);
    assert_ne!(focused(&h), Some(row_id(&last)));
    press(&mut h, Modifiers::NONE, Key::Home);
    assert_eq!((shown(&h), focused(&h)), (vec!["0".to_string()], Some(row_id("0"))));
    // Tab leaves the list: it is one stop, not one per layer.
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(focused(&h), Some(row_id("0").with("hold")));
    press(&mut h, Modifiers::NONE, Key::Space);
    assert!(h.state().session.layer_walk().unwrap().held.contains("0"));
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(h.get_by_label("Pick Objects").is_focused(), "past the list come the buttons");
    for _ in 0..3 {
        press(&mut h, Modifiers::NONE, Key::Escape);
    }
    assert!(h.state().session.running.is_none() && h.state().ui.dialog.is_none());
    assert!(std::sync::Arc::ptr_eq(&h.state().session.state().unwrap().doc, &before));
}

/// A key held down repeats faster than the new row can claim the arrow keys: the focus stays in
/// the list all the same, and doesn't go to a button of the panels below the window.
#[test]
fn arrow_keys_a_frame_apart_stay_in_the_list() {
    let mut h = window();
    for _ in 0..6 {
        let modifiers = Modifiers::NONE;
        h.input_mut().events.push(egui::Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: true, modifiers });
        h.step();
    }
    h.run_steps(3);
    assert_eq!(shown(&h), ["L04"]);
    assert_eq!(focused(&h), Some(row_id("l04")));
}

/// Clicks choose as in any list, a held layer stays, and the search only narrows the list.
#[test]
fn clicks_choose_and_hold_layers() {
    let mut h = window();
    h.get_by_label("L01").click();
    h.run_steps(3);
    assert_eq!(shown(&h), ["L01"]);
    h.get_by_label("L03").click_modifiers(Modifiers::COMMAND);
    h.run_steps(3);
    assert_eq!(shown(&h), ["L01", "L03"]);
    h.get_by_label("L05").click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    assert_eq!(shown(&h), ["L03", "L04", "L05"], "from the last one clicked");
    h.get_by_label("Hold L01").click();
    h.run_steps(3);
    h.get_by_label("L02").click();
    h.run_steps(3);
    assert_eq!(shown(&h), ["L01", "L02"]);
    h.get_by_label("Only layers with objects").click();
    h.run_steps(3);
    assert!(h.query_by_label("L02").is_none() && h.query_by_label("L01").is_some());
    assert_eq!(shown(&h), ["L01", "L02"], "what is listed is not what is shown");
}

/// Holding a layer that is off before any is chosen shows it beside the ones on show.
#[test]
fn a_layer_held_first_comes_into_view() {
    let mut h = window();
    h.state_mut().run("layer.set", json!({ "name": "L03", "on": false })).unwrap();
    h.run_steps(3);
    let before = shown(&h);
    h.get_by_label("Hold L03").click();
    h.run_steps(3);
    let now = shown(&h);
    assert!(now.contains(&"L03".to_string()) && before.iter().all(|l| now.contains(l)), "{now:?}");
}

/// The search leaves out the row the keyboard was on: Tab reaches the list at another row, and
/// the arrow keys go on from there.
#[test]
fn the_arrow_keys_work_after_a_search() {
    let mut h = window();
    h.get_by_label("L02").click();
    h.run_steps(3);
    h.get_by_label("Search for layer").focus();
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Text("L1".into()));
    h.run_steps(3);
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(focused(&h), Some(row_id("l10")));
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!((shown(&h), focused(&h)), (vec!["L11".to_string()], Some(row_id("l11"))));
}

#[test]
fn tab_reaches_a_row_out_of_view() {
    let mut h = window();
    for i in 0..40 {
        h.state_mut().session.execute("layer.new", &json!({ "name": format!("M{i:02}") })).unwrap();
    }
    h.run_steps(3);
    press(&mut h, Modifiers::NONE, Key::End);
    assert_eq!(shown(&h), ["M39"]);
    // The search leaves that row out, and the list stays scrolled down.
    h.get_by_label("Search for layer").focus();
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Text("L".into()));
    h.run_steps(3);
    assert!(h.state().lay_walk.as_ref().unwrap().offset > ROW, "the first row is out of view");
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!((shown(&h), focused(&h)), (vec!["M39".to_string()], Some(row_id("l00"))), "Tab only moves the focus");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!((shown(&h), focused(&h)), (vec!["L01".to_string()], Some(row_id("l01"))));

    // So does the wheel take the row out of view.
    h.get_by_label("Search for layer").focus();
    h.run_steps(2);
    let at = h.get_by_label("L03").rect().center();
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    h.run_steps(2);
    let (unit, delta, phase) = (egui::MouseWheelUnit::Point, vec2(0.0, -2000.0), egui::TouchPhase::Move);
    h.input_mut().events.push(egui::Event::MouseWheel { unit, delta, phase, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE });
    h.run_steps(30);
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!((shown(&h), focused(&h)), (vec!["L02".to_string()], Some(row_id("l02"))));

    // With the focus in the list, the wheel scrolls away from it freely.
    h.input_mut().events.push(egui::Event::MouseWheel { unit, delta, phase, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE });
    h.run_steps(30);
    assert!(h.state().lay_walk.as_ref().unwrap().offset > 4.0 * ROW);
}

/// Without its window nothing would say that layers are out of view.
#[test]
fn every_layer_is_shown_by_key_and_by_button() {
    let mut h = window();
    let all = h.state().session.doc().unwrap().layers.len();
    for by_key in [true, false] {
        press(&mut h, Modifiers::NONE, Key::Home);
        assert_eq!(shown(&h).len(), 1);
        if by_key {
            press(&mut h, Modifiers::COMMAND, Key::A);
        } else {
            h.get_by_label("Show All").click();
            h.run_steps(3);
        }
        assert_eq!(shown(&h).len(), all, "by key: {by_key}");
    }
}

#[test]
fn the_walk_ends_with_its_window() {
    for (id, then) in [("ui.dialog.close", None), ("ui.dialog.about", Some("about"))] {
        let mut h = window();
        let before = shown(&h);
        h.state_mut().cmdline("L01");
        h.run_steps(3);
        h.state_mut().run(id, json!({})).unwrap();
        h.run_steps(3);
        assert!(h.state().session.running.is_none(), "{id}");
        assert_eq!((shown(&h), h.state().ui.dialog.as_deref()), (before, then), "{id}");
    }
}

/// The Layer Properties Manager is a docked panel, not a window that takes the walk's place.
#[test]
fn the_walk_stays_open_beside_the_layer_manager() {
    let mut h = window();
    h.state_mut().run("ui.dialog.layers", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.state().session.layer_walk().is_some());
    assert_eq!(h.state().ui.dialog.as_deref(), Some(DIALOG));
    assert!(h.state().ui.docking.layout().contains(&crate::docking::Panel::LayerManager));
}

/// What the window reports to a screen reader: roles, names, which rows are chosen, the count.
#[test]
fn the_list_is_readable_without_seeing_it() {
    let mut h = window();
    h.get_by_label("L01").click();
    h.run_steps(3);
    let row = h.get_by_label("L01");
    let node = row.accesskit_node();
    assert_eq!(node.role(), egui::accesskit::Role::ListBoxOption);
    assert_eq!(node.is_selected(), Some(true));
    assert_eq!(node.description().as_deref(), Some("Objects: 2"));
    assert_eq!(h.get_by_label("L02").accesskit_node().is_selected(), Some(false));
    assert!(row.rect().height() >= 24.0 && h.get_by_label("Hold L01").rect().width() >= 24.0);
    assert!(h.query_by_label_contains("Showing 1 of").is_some());
}

/// The command line and the window are two sides of one command.
#[test]
fn the_window_and_the_command_line_agree() {
    let mut h = window();
    h.state_mut().cmdline("L01,L02");
    h.run_steps(3);
    assert_eq!(h.get_by_label("L02").accesskit_node().is_selected(), Some(true));
    h.state_mut().cmdline("'ZOOM");
    h.run_steps(3);
    // Cmd+W does not take the window from the walk that goes on later.
    let ctx = h.ctx.clone();
    crate::menus::activate_native(h.state_mut(), &ctx, "close");
    h.run_steps(3);
    h.state_mut().cmdline("E");
    h.run_steps(3);
    assert_eq!(shown(&h), ["L01", "L02"], "a transparent command leaves the walk as it was");
    assert_eq!(h.state().ui.dialog.as_deref(), Some(DIALOG));
    // The command bar shows the command's options as buttons too: the window's is the last.
    h.get_all_by_label("Keep").last().unwrap().click();
    h.run_steps(3);
    let app = h.state();
    assert!(app.session.running.is_none() && app.ui.dialog.is_none(), "Keep ends the command and closes the window");
    assert!(app.session.doc().unwrap().layers.iter().all(|l| l.on == ["L01", "L02"].contains(&l.name.as_str())));
}

/// The canvas draws the chosen layers, from the first frame after the choice.
#[test]
fn the_drawing_area_shows_only_the_chosen_layers() {
    let mut h = window();
    let drawn = |h: &H| {
        let app = h.state();
        let d = app.session.doc().unwrap();
        let list = app.canvas.list.as_ref().unwrap();
        let mut v: Vec<String> = list.prims.iter().filter_map(|p| Some(d.entity(p.handle)?.common.layer.clone())).collect();
        v.sort();
        v.dedup();
        v
    };
    assert_eq!(drawn(&h), ["L00", "L01"]);
    h.state_mut().cmdline("L01");
    h.run_steps(2);
    assert_eq!(drawn(&h), ["L01"]);
    h.state_mut().cmdline("L02");
    h.run_steps(2);
    assert!(drawn(&h).is_empty());
    h.state_mut().session.cancel();
    h.run_steps(2);
    assert_eq!(drawn(&h), ["L00", "L01"]);
}

#[test]
fn typed_with_a_dash_it_stays_on_the_command_line() {
    let mut app = CadApp::new(cadcraft_engine::Session::new(), Services::default());
    app.cmdline("-LAYWALK");
    assert!(app.session.layer_walk().is_some() && app.ui.dialog.is_none());
    app.session.cancel();
    // Enter repeats the command, in its window.
    app.cmdline("");
    assert_eq!(app.ui.dialog.as_deref(), Some(DIALOG));
}
