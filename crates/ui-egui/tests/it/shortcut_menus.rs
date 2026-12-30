//! Right-click menus outside the drawing area (#512): the command line, drawing tabs, layout
//! tabs, and the Layers and Properties palettes.

use cadcraft_engine::Session;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, shortcut_menus as sm};
use serde_json::json;

/// (label, id, enabled) of the items, with submenu items prefixed by "Sub/".
fn flatten(groups: &[Vec<Entry>]) -> Vec<(String, String, bool)> {
    fn walk(prefix: &str, es: &[Entry], out: &mut Vec<(String, String, bool)>) {
        for e in es {
            match e {
                Entry::Item { label, id, enabled, .. } => out.push((format!("{prefix}{label}"), id.clone(), *enabled)),
                Entry::Sub { label, children } => walk(&format!("{prefix}{label}/"), children, out),
            }
        }
    }
    let mut out = Vec::new();
    for g in groups {
        walk("", g, &mut out);
    }
    out
}

/// The id of the item labelled `label`, and whether it is enabled.
fn find(groups: &[Vec<Entry>], label: &str) -> Option<(String, bool)> {
    flatten(groups).into_iter().find(|(l, _, _)| l == label).map(|(_, id, e)| (id, e))
}

fn choose(app: &mut CadApp, groups: &[Vec<Entry>], label: &str) {
    let (id, enabled) = find(groups, label).unwrap_or_else(|| panic!("{label} missing from {:?}", flatten(groups)));
    assert!(enabled, "{label} is disabled");
    sm::choose(app, &egui::Context::default(), &id);
}

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn layout_names(app: &CadApp) -> Vec<String> {
    app.session.doc().unwrap().layouts.iter().map(|l| l.name.clone()).collect()
}

#[test]
fn command_line_menu() {
    let mut app = app();
    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    app.cmdline("CIRCLE 0,0 2");
    let g = sm::command_line_entries(&app);
    assert_eq!(find(&g, "Recent Commands/CIRCLE").map(|f| f.0).as_deref(), Some("circle"));
    assert!(find(&g, "Recent Commands/LINE").is_some());
    assert!(find(&g, "Dynamic Input").is_some() && find(&g, "Command History").is_some());
    assert!(find(&g, "Copy History").is_some_and(|(_, e)| e));
    choose(&mut app, &g, "Lines of Command History/5");
    assert_eq!(app.ui.history_lines, 5);
    choose(&mut app, &g, "Recent Commands/LINE");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    app.session.cancel();
    choose(&mut app, &g, "Clear Command History");
    assert!(app.session.log.is_empty());
    assert!(find(&sm::command_line_entries(&app), "Copy History").is_some_and(|(_, e)| !e), "nothing to copy");
}

#[test]
fn drawing_tab_menu() {
    let mut app = app();
    app.run("new", json!({})).unwrap();
    app.run("new", json!({})).unwrap();
    assert_eq!(app.session.docs.len(), 3);
    let g = sm::drawing_tab_entries(&app, 1);
    for l in ["New Drawing...", "Open...", "Save", "Save As...", "Close", "Close All Other Drawings"] {
        assert!(find(&g, l).is_some_and(|(_, e)| e), "{l} missing or disabled in {:?}", flatten(&g));
    }
    assert!(find(&g, "Copy Full File Path").is_some_and(|(_, e)| !e), "an unsaved drawing has no path");
    let keep = app.session.docs[1].uid;
    choose(&mut app, &g, "Close All Other Drawings");
    assert_eq!(app.session.docs.iter().map(|d| d.uid).collect::<Vec<_>>(), [keep]);
    let g = sm::drawing_tab_entries(&app, 0);
    assert!(find(&g, "Close All Other Drawings").is_some_and(|(_, e)| !e), "no other drawing");
    choose(&mut app, &g, "Close");
    assert!(app.session.docs.is_empty());
}

#[test]
fn layout_tab_menu() {
    let mut app = app();
    let before = layout_names(&app);
    assert!(before.len() >= 2, "{before:?}");
    let model = sm::layout_tab_entries(&app, "Model");
    assert!(find(&model, "New Layout").is_some() && find(&model, "From Template...").is_some());
    assert!(find(&model, "Delete Layout").is_none() && find(&model, "Rename Layout").is_none(), "the model tab stays");

    // Rename asks for the new name on the command line.
    let first = before[0].clone();
    let g = sm::layout_tab_entries(&app, &first);
    choose(&mut app, &g, "Rename Layout");
    assert!(app.session.prompt_text().contains("new layout name"), "{}", app.session.prompt_text());
    app.cmdline("Sheet A");
    assert!(layout_names(&app).contains(&"Sheet A".to_string()), "{:?}", layout_names(&app));

    let second = before[1].clone();
    let g = sm::layout_tab_entries(&app, &second);
    choose(&mut app, &g, "Delete Layout");
    assert!(!layout_names(&app).contains(&second));

    let n = layout_names(&app).len();
    choose(&mut app, &model, "New Layout");
    assert_eq!(layout_names(&app).len(), n + 1);
    assert!(matches!(app.session.state().unwrap().space, cadcraft_doc::Space::Paper(_)), "the new layout is current");

    // "New Layout from Area..." takes the next free name, then asks for the part of the model to show.
    let n = layout_names(&app).len();
    choose(&mut app, &model, "New Layout from Area...");
    assert!(app.session.prompt_text().contains("first corner of the model area"), "{}", app.session.prompt_text());
    assert_eq!(app.session.state().unwrap().space, cadcraft_doc::Space::Model);
    app.cmdline("");
    assert_eq!(layout_names(&app).len(), n + 1);
    assert!(matches!(app.session.state().unwrap().space, cadcraft_doc::Space::Paper(_)), "the new layout is current");

    // Esc at the area prompt creates nothing and returns to the tab it started in.
    let g = sm::layout_tab_entries(&app, "Sheet A");
    choose(&mut app, &g, "New Layout from Area...");
    assert_eq!(app.session.state().unwrap().space, cadcraft_doc::Space::Model);
    app.session.cancel();
    assert_eq!(layout_names(&app).len(), n + 1, "cancelled: no layout added");
    assert!(matches!(app.session.state().unwrap().space, cadcraft_doc::Space::Paper(_)), "back in the layout it started from");

    // "New Viewport" opens that layout and asks for the viewport's corners there; not on the model tab.
    assert!(find(&model, "New Viewport").is_none());
    let g = sm::layout_tab_entries(&app, "Sheet A");
    app.run("layout.set", json!({ "name": "Model" })).unwrap();
    choose(&mut app, &g, "New Viewport");
    assert_eq!(app.session.state().unwrap().space, cadcraft_doc::Space::Paper("Sheet A".into()), "the layout is open");
    assert!(app.session.running.as_ref().is_some_and(|r| r.id == "mview"), "MVIEW asks for the corners");
    app.session.cancel();

    // Page Setup acts on the right-clicked tab.
    let g = sm::layout_tab_entries(&app, "Sheet A");
    assert!(find(&g, "Page Setup Manager...").is_some() && find(&g, "Print...").is_some());
}

#[test]
fn layer_and_properties_palette_menus() {
    let mut app = app();
    app.run("layer.new", json!({ "name": "Walls" })).unwrap();
    let g = sm::layer_entries(&app, "Walls");
    choose(&mut app, &g, "Turn Off Layer");
    let walls = |app: &CadApp| app.session.doc().unwrap().layers.iter().find(|l| l.name == "Walls").cloned().unwrap();
    assert!(!walls(&app).on);
    let g = sm::layer_entries(&app, "Walls");
    assert!(find(&g, "Turn On Layer").is_some() && find(&g, "Freeze Layer").is_some() && find(&g, "Lock Layer").is_some());
    choose(&mut app, &g, "Set Current");
    assert_eq!(app.session.doc().unwrap().header.str("CLAYER", "0"), "Walls");
    assert!(sm::layer_entries(&app, "NoSuchLayer").is_empty());

    let g = sm::properties_entries(&app);
    for l in ["Quick Select...", "Select All", "Deselect All", "Hide Palette"] {
        assert!(find(&g, l).is_some(), "{l} missing from {:?}", flatten(&g));
    }
}

#[test]
fn every_id_is_a_command() {
    let mut app = app();
    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    let mut all = flatten(&sm::command_line_entries(&app));
    all.extend(flatten(&sm::drawing_tab_entries(&app, 0)));
    all.extend(flatten(&sm::layout_tab_entries(&app, "Model")));
    all.extend(flatten(&sm::layout_tab_entries(&app, "Layout1")));
    all.extend(flatten(&sm::layer_entries(&app, "0")));
    all.extend(flatten(&sm::properties_entries(&app)));
    for (label, id, _) in &all {
        let command = id.strip_prefix("run:").and_then(|r| r.split_once(':')).map_or(id.as_str(), |(c, _)| c);
        let special = ["drawing:", "layout:", "cmdline:"].iter().any(|p| id.starts_with(p));
        assert!(
            special || cadcraft_engine::find_command(command).is_some() || cadcraft_ui_egui::menus::is_ui_command(command),
            "{label}: {id} isn't a command"
        );
    }
}

#[test]
fn properties_background_opens_only_its_shortcut_menu() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{Queryable, by};

    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            CadApp::new(Session::new(), Services::default()),
        );
    h.run_steps(5);
    let hide = || by().role(Role::MenuItem).label("Hide Palette");
    assert!(h.query(hide()).is_none());
    h.get(by().role(Role::Label).label("Plot style table")).click_secondary();
    h.run_steps(4);
    h.get(hide()).click();
    h.run_steps(5);
    assert!(h.query(hide()).is_none());
    assert!(h.query(by().role(Role::ComboBox).label("Plot style table")).is_none());
}

fn shortcut_harness(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
    egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1280.0, 840.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        )
}

#[test]
fn right_clicking_a_layout_tab_opens_its_menu_without_switching_layouts() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut h = shortcut_harness(CadApp::new(Session::new(), Services::default()));
    h.run_steps(6);
    h.get_by_role_and_label(Role::Tab, "Layout1").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Rename Layout");
    assert_eq!(h.state().session.layout_space(), cadcraft_engine::doc::Space::Model);
}

#[test]
fn right_clicking_a_layer_changes_it_only_after_set_current() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("ui.sample", json!({})).unwrap();
    app.ui.show_layer_list = true;
    let mut h = shortcut_harness(app);
    h.run_steps(8);
    let current = |app: &CadApp| app.session.doc().unwrap().header.str("CLAYER", "0").to_owned();
    let before = current(h.state());
    assert_ne!(before, "Center");
    h.get_by_role_and_label(Role::Button, "Center").click_secondary();
    h.run_steps(5);
    assert_eq!(current(h.state()), before);
    h.get_by_role_and_label(Role::MenuItem, "Set Current").click();
    h.run_steps(5);
    assert_eq!(current(h.state()), "Center");
}

#[test]
fn clicking_a_command_line_submenu_row_keeps_the_menu_open() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.start_tab = false;
    app.cmdline("LINE 0,0 10,0");
    app.cmdline("");
    let mut h = shortcut_harness(app);
    h.run_steps(6);
    // Right-click the floating command bar (bottom-centre of the canvas) to open its Craft context menu.
    let canvas = h.state().canvas.rect.expect("canvas rect");
    let bar = egui::pos2(canvas.center().x, canvas.bottom() - 24.0);
    h.event(egui::Event::PointerMoved(bar));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: bar, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    }
    h.get_by_role_and_label(Role::MenuItem, "Recent Commands").click();
    h.run_steps(3);
    assert!(
        h.query_by_role_and_label(Role::MenuItem, "LINE").is_some(),
        "clicking Recent Commands keeps the command line menu open with its submenu"
    );
}

#[test]
fn layout_list_menu_preserves_ampersands_in_layout_names() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("layout.new", json!({ "name": "A&B" })).unwrap();
    let mut h = shortcut_harness(app);
    h.run_steps(6);
    h.get_by_role_and_label(Role::Button, "Layout list").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::MenuItemRadio, "A&B").is_some(), "layout name with & is not stripped as a mnemonic");
}
