//! Storeys come only when asked for: an untouched app has neither storeys nor their palette, and
//! the menu entries that need a name or a file supply or ask for it.

use std::cell::Cell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_ui_egui::docking::{Panel, default_workspace};
use cadcraft_ui_egui::{CadApp, Services};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

fn storeys(app: &CadApp) -> Vec<String> {
    app.session.doc().unwrap().storeys.list.iter().map(|s| s.name.clone()).collect()
}

#[test]
fn an_untouched_app_has_no_storeys_and_no_storeys_palette() {
    assert!(!default_workspace().layout().contains(&Panel::Storeys));
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    // The setup is handed over as keys are read, each frame.
    cadcraft_ui_egui::storeys::sync(&mut app);
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    assert!(storeys(&app).is_empty());
    assert!(!app.ui.docking.layout().contains(&Panel::Storeys));
}

#[test]
fn the_storeys_palette_opens_on_request_and_new_storey_names_itself() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("ui.panel.storeys", json!({})).unwrap();
    assert!(app.ui.docking.layout().contains(&Panel::Storeys));
    app.run("ui.resetpalettes", json!({})).unwrap();
    assert!(!app.ui.docking.layout().contains(&Panel::Storeys));
    // From the menu (no parameters): a free name, and the palette to rename it in.
    app.run("storey.new", Value::Null).unwrap();
    app.run("storey.new", Value::Null).unwrap();
    let names = storeys(&app);
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
    assert!(app.ui.docking.layout().contains(&Panel::Storeys));
    // A script gets the engine's answer instead.
    assert!(app.run("storey.new", json!({})).is_err());
}

#[test]
fn importing_a_plan_from_the_menu_asks_for_the_file() {
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let services = Services {
        pick_open: Some(Box::new(move || {
            count.set(count.get() + 1);
            None
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("storey.import", Value::Null).unwrap();
    assert_eq!(asked.get(), 1);
    assert!(storeys(&app).is_empty(), "cancelled: nothing changed");
    assert!(app.run("storey.import", json!({})).is_err(), "a script is told the file is missing");
    assert_eq!(asked.get(), 1, "and never opens a dialog");
}

#[test]
fn the_blueprint_menu_entry_leaves_the_command_running() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    for name in ["Below", "Above"] {
        app.run("storey.new", json!({ "name": name })).unwrap();
    }
    app.session.cmdline("pline").unwrap();
    app.session.cmdline("0,0").unwrap();
    cadcraft_ui_egui::menus::activate(&mut app, "storey.ghost.toggle");
    assert_eq!(app.session.active_command_id(), Some("pline"));
    assert!(app.session.doc().unwrap().ghost_storey.is_some());
}

#[test]
fn the_web_app_says_that_it_cannot_import_a_plan() {
    let services = Services {
        pick_open: Some(Box::new(|| panic!("the browser's Open would open the plan as a drawing"))),
        no_file_system: true,
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    app.run("new", json!({ "metric": true })).unwrap();
    app.run("storey.import", Value::Null).unwrap();
    assert!(app.session.log.iter().any(|m| m.contains("no file system")));
    assert!(storeys(&app).is_empty());
}

#[test]
fn a_blueprint_colour_given_to_the_command_stays() {
    let mut app = two_storeys();
    app.run("storey.ghost", json!({ "name": "Below", "color": "#ff0000" })).unwrap();
    cadcraft_ui_egui::storeys::sync(&mut app);
    assert_eq!(app.run("storey", json!({})).unwrap()["ghostColor"], "#ff0000");
    app.ui.storey_setup.blueprint_dark = [1, 2, 3];
    app.ui.storey_setup.blueprint_light = [1, 2, 3];
    app.run("storey.ghost", json!({ "color": null })).unwrap();
    cadcraft_ui_egui::storeys::sync(&mut app);
    assert_eq!(app.run("storey", json!({})).unwrap()["ghostColor"], "#010203", "the setting again");
}

#[test]
fn the_blueprint_settings_leave_a_drawing_without_storeys_alone() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    let before = app.session.state().unwrap().doc.clone();
    app.ui.storey_setup.blueprint_dark = [1, 2, 3];
    app.ui.storey_setup.blueprint_light = [1, 2, 3];
    app.ui.storey_setup.blueprint_hatches = false;
    cadcraft_ui_egui::storeys::sync(&mut app);
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.state().unwrap().doc));
}

#[test]
fn ticking_the_start_setup_leaves_the_open_drawing_alone() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    cadcraft_ui_egui::storeys::sync(&mut app);
    app.ui.storey_setup.auto = true;
    cadcraft_ui_egui::storeys::sync(&mut app);
    assert!(storeys(&app).is_empty());
    app.run("new", json!({ "metric": true })).unwrap();
    assert_eq!(storeys(&app).len(), app.ui.storey_setup.template.names.len(), "the next one gets it");
}

fn two_storeys() -> CadApp {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    for name in ["Below", "Above"] {
        app.run("storey.new", json!({ "name": name })).unwrap();
    }
    app
}

/// 60 frames a second: the default step spreads two clicks past the double-click delay.
fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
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

#[test]
fn the_chooser_has_the_keyboard_while_it_is_open() {
    let mut app = two_storeys();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.session.cmdline("line").unwrap();
    app.session.cmdline("0,0").unwrap();
    let mut h = harness(app);
    let open = |h: &mut Harness<'static, CadApp>| {
        h.state_mut().run("ui.dialog.storeyghost", json!({})).unwrap();
        h.run_steps(2);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("storeyghost"));
    };
    // Esc closes the chooser; the command goes on.
    open(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().ui.dialog, None);
    assert_eq!(h.state().session.active_command_id(), Some("line"));
    // Down passes to None, up back to the storey below; Enter applies it and nothing else.
    open(&mut h);
    for key in [Key::ArrowDown, Key::ArrowUp, Key::Enter] {
        h.key_press(key);
        h.run_steps(2);
    }
    assert_eq!(h.state().ui.dialog, None);
    assert_eq!(h.state().session.active_command_id(), Some("line"), "Enter did not end the command");
    assert_eq!(h.state().cmd.buffer, "", "nor did an arrow bring back an earlier line");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.ghost_storey, d.storeys.by_name("Below").map(|s| s.id));
}

#[test]
fn a_name_being_typed_stays_out_of_a_drawing_that_opens_meanwhile() {
    let mut app = two_storeys();
    app.run("ui.panel.storeys", json!({})).unwrap();
    let mut h = harness(app);
    type_over_below(&mut h);
    // Another drawing with storeys of the same names becomes the active one.
    let app = h.state_mut();
    app.run("new", json!({ "metric": true })).unwrap();
    for name in ["Below", "Above"] {
        app.run("storey.new", json!({ "name": name })).unwrap();
    }
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(storeys(h.state()), ["Below", "Above"], "the drawing that opened keeps its names");
}

#[test]
fn a_double_click_renames_a_storey_in_place() {
    let mut app = two_storeys();
    app.run("ui.panel.storeys", json!({})).unwrap();
    let mut h = harness(app);
    type_over_below(&mut h);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(storeys(h.state()), ["Typed", "Above"]);
}

/// Double-click the storey "Below" in the palette and type "Typed" over its name.
fn type_over_below(h: &mut Harness<'static, CadApp>) {
    let pos = h.get_by_label("Below").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        // The first click goes to the storey, and its row is drawn anew before the second.
        h.run_steps(2);
    }
    h.run_steps(3);
    h.event(egui::Event::Text("Typed".into()));
    h.run_steps(2);
}

#[test]
fn a_name_or_file_typed_after_the_command_is_used() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    app.cmdline("storey.new Ground Floor");
    app.cmdline("storey.new \"Roof\"");
    assert_eq!(storeys(&app), ["Ground Floor", "Roof"]);
    // No dialog: the file named is missing, and that is said.
    assert!(app.cmdline("storey.import no-such-plan.dxf").is_some());
    assert_eq!(storeys(&app).len(), 2);
}

#[test]
fn a_chooser_opened_again_starts_anew() {
    let mut app = two_storeys();
    app.run("storey.new", json!({ "name": "Top" })).unwrap();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    app.session.set_selection(vec![line]);
    let mut h = harness(app);
    h.state_mut().run("ui.dialog.storeymove", json!({})).unwrap();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    // The selection goes: the chooser closes by itself, on its second row.
    h.state_mut().session.set_selection(Vec::new());
    h.run_steps(3);
    assert_eq!(h.state().ui.dialog, None);
    h.state_mut().session.set_selection(vec![line]);
    h.state_mut().run("ui.dialog.storeymove", json!({})).unwrap();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.storey_of(d.entity(line).unwrap()), d.storeys.by_name("Above").map(|s| s.id), "the first row, not the one left marked");
}

#[test]
fn the_palette_offers_nothing_in_the_block_editor() {
    let mut app = two_storeys();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.last().unwrap().handle.hex();
    app.run("block", json!({ "name": "K", "base": [0, 0], "handles": [line] })).unwrap();
    app.run("ui.panel.storeys", json!({})).unwrap();
    app.run("bedit", json!({ "name": "K" })).unwrap();
    let h = harness(app);
    assert!(h.query_by_label_contains("A block has no").is_some());
    assert!(h.query_by_label_contains("New Level").is_none());
}

#[test]
fn a_chooser_keeps_the_storey_marked_when_the_list_changes() {
    let mut app = two_storeys();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    app.session.set_selection(vec![line]);
    let mut h = harness(app);
    h.state_mut().run("ui.dialog.storeymove", json!({})).unwrap();
    h.run_steps(2);
    // A script adds a storey at the top: every row moves down by one.
    h.state_mut().run("storey.new", json!({ "name": "Roof", "index": 2, "current": false })).unwrap();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.storey_of(d.entity(line).unwrap()), d.storeys.by_name("Below").map(|s| s.id));
}

#[test]
fn a_chooser_with_many_storeys_stays_on_the_screen() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    for n in 0..80 {
        app.run("storey.new", json!({ "name": format!("Level {n}") })).unwrap();
    }
    let mut h = harness(app);
    h.state_mut().run("ui.dialog.storeygoto", json!({})).unwrap();
    h.run_steps(4);
    let hint = h.get_by_label("Arrow keys choose, Enter applies, Esc closes").rect();
    assert!(hint.max.y <= 1000.0, "{hint:?}");
}

#[test]
fn the_storey_keys_leave_a_command_alone_when_there_is_no_storey_to_go_to() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("new", json!({ "metric": true })).unwrap();
    app.session.cmdline("line").unwrap();
    app.session.cmdline("0,0").unwrap();
    app.cmd.buffer = "10,".into();
    let goes_on = |app: &CadApp| app.session.active_command_id() == Some("line") && app.cmd.buffer == "10,";
    cadcraft_ui_egui::menus::activate(&mut app, "storey.up");
    assert!(goes_on(&app), "a drawing without storeys");
    let mut app = two_storeys();
    app.session.cmdline("line").unwrap();
    app.cmd.buffer = "10,".into();
    cadcraft_ui_egui::menus::activate(&mut app, "storey.up");
    assert!(goes_on(&app), "on the top storey");
    cadcraft_ui_egui::menus::activate(&mut app, "storey.down");
    assert_eq!(app.session.active_command_id(), None);
    let st = &app.session.doc().unwrap().storeys;
    assert_eq!(st.current_storey().map(|s| s.name.as_str()), Some("Below"));
}

#[test]
fn the_first_key_replaces_the_name_offered_for_a_new_storey() {
    let mut app = two_storeys();
    app.run("ui.panel.storeys", json!({})).unwrap();
    let mut h = harness(app);
    h.get_by_label("New Level").click();
    // The key comes right after the first frame that has the field.
    let field = |h: &Harness<'static, CadApp>| {
        h.query_all_by_role(egui::accesskit::Role::TextInput).any(|n| n.accesskit_node().value().as_deref() == Some("Level 3"))
    };
    for _ in 0..10 {
        if field(&h) {
            break;
        }
        h.step();
    }
    assert!(field(&h));
    h.event(egui::Event::Text("X".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert!(storeys(h.state()).contains(&"X".to_string()), "{:?}", storeys(h.state()));
}

#[test]
fn the_names_in_the_options_are_those_of_the_setup() {
    let mut app = two_storeys();
    app.ui.dialog = Some("options:storeys".into());
    let mut h = harness(app);
    h.state_mut().ui.storey_setup.template.names = vec!["Alpha".into(), "Beta".into()];
    h.run_steps(2);
    let shown = h.query_all_by_role(egui::accesskit::Role::MultilineTextInput).filter_map(|n| n.accesskit_node().value()).collect::<Vec<_>>();
    assert_eq!(shown, ["Alpha\nBeta"]);
}

#[test]
fn a_typed_storey_command_that_fails_says_so_once() {
    let mut app = two_storeys();
    app.cmdline("storey.new Above");
    let said = app.session.log.iter().filter(|m| m.contains("already exists")).count();
    assert_eq!(said, 1, "{:?}", app.session.log);
}

#[test]
fn a_plan_chosen_late_ends_no_command_started_meanwhile() {
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    for started_before in [false, true] {
        let answer: Rc<std::cell::RefCell<Option<Done>>> = Rc::default();
        let slot = answer.clone();
        let services = Services {
            pick_open: Some(Box::new(|| panic!("the blocking dialog"))),
            start_pick: Some(Box::new(move |_, done| *slot.borrow_mut() = Some(done))),
            ..Services::default()
        };
        let mut app = CadApp::new(Session::new(), services);
        app.run("new", json!({ "metric": true })).unwrap();
        let mut h = harness(app);
        let draw = |h: &mut Harness<'static, CadApp>| {
            h.state_mut().session.cmdline("pline").unwrap();
            h.state_mut().session.cmdline("0,0").unwrap();
        };
        if started_before {
            draw(&mut h);
        }
        h.state_mut().run("storey.import", Value::Null).unwrap();
        if !started_before {
            draw(&mut h);
        }
        answer.borrow_mut().take().unwrap()(Some("missing.dxf".into()));
        h.run_steps(2);
        let running = h.state().session.active_command_id();
        assert_eq!(running, (!started_before).then_some("pline"), "started before: {started_before}");
    }
}

#[test]
fn the_block_editor_on_the_drawing_itself_keeps_the_storeys() {
    let mut app = two_storeys();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("ui.panel.storeys", json!({})).unwrap();
    app.run("bedit", json!({ "name": "<Current Drawing>" })).unwrap();
    let mut h = harness(app);
    assert!(h.query_by_label_contains("A block has no").is_none());
    assert!(h.query_by_label_contains("New Level").is_some());
    h.state_mut().run("ui.dialog.storeygoto", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("storeygoto"), "the chooser stays open");
}

#[test]
fn a_storey_above_a_block_is_refused_with_the_reason() {
    let mut app = two_storeys();
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = app.session.doc().unwrap().model.last().unwrap().handle.hex();
    app.run("block", json!({ "name": "K", "base": [0, 0], "handles": [line] })).unwrap();
    cadcraft_ui_egui::menus::activate(&mut app, "storey.up");
    assert!(app.session.log.iter().any(|m| m == "already on the top level"), "{:?}", app.session.log);
    app.run("bedit", json!({ "name": "K" })).unwrap();
    cadcraft_ui_egui::menus::activate(&mut app, "storey.up");
    assert!(app.session.log.iter().any(|m| m.contains("A block has no levels")), "{:?}", app.session.log);
}
