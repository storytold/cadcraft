//! The templates on the start page (#1182).

use crate::temp_dir::TempDir;
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn start_page() -> Harness<'static, CadApp> {
    start_page_with(Services::default())
}

fn start_page_with(services: Services) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::empty(), services);
    app.ui.start_tab = true;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1200.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn metric(h: &Harness<'static, CadApp>) -> bool {
    h.state().session.doc().unwrap().header.i64("MEASUREMENT", 0) == 1
}

/// Opens the menu of the templates that are not the default one, by keyboard.
fn open_others(h: &mut Harness<'static, CadApp>) {
    h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Other Templates"))).focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The template buttons shown, by the name they start with.
fn shows(h: &Harness<'static, CadApp>, name: &str) -> bool {
    h.query_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(name))).is_some()
}

/// The checkbox on the page is the option that decides where the next start opens.
#[test]
fn always_open_to_start_is_switched_on_the_page() {
    let mut h = start_page();
    assert!(!h.state().options.open_to_start);
    h.get_by_role_and_label(Role::CheckBox, "Always open to Start").click();
    h.run_steps(3);
    assert!(h.state().options.open_to_start);
}

/// Metric for one drawing: it opens, and New still starts from the default.
#[test]
fn a_template_starts_a_drawing_without_becoming_the_default() {
    let mut h = start_page();
    // The default has its own button; the others take no room until asked for.
    assert!(shows(&h, "Imperial") && !shows(&h, "Metric"));
    open_others(&mut h);
    h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Metric"))).click();
    h.run_steps(3);
    assert!(metric(&h) && !h.state().ui.start_tab);
    assert!(!h.state().session.settings.measureinit);
}

/// By keyboard: Make Default is reached and pressed, and then it is the other one's turn.
#[test]
fn the_default_is_changed_on_the_page_by_keyboard() {
    let mut h = start_page();
    open_others(&mut h);
    assert!(h.query_by_label("Make Default: Imperial").is_none(), "it is the default already");
    h.get_by_role_and_label(Role::Button, "Make Default: Metric").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().session.settings.measureinit && h.state().session.docs.is_empty());
    assert!(shows(&h, "Metric") && !shows(&h, "Imperial"));
    open_others(&mut h);
    h.get_by_role_and_label(Role::Button, "Make Default: Imperial");
}

/// The line under each name is drawn whole, not cut off after the name.
#[test]
fn each_template_shows_its_description() {
    let mut h = start_page();
    open_others(&mut h);
    let mut drawn = Vec::new();
    for s in &h.output().shapes {
        if let egui::Shape::Text(t) = &s.shape {
            drawn.push((t.galley.text().to_string(), t.galley.elided, t.galley.rows.len()));
        }
    }
    for name in ["Imperial\n", "Metric\n"] {
        let (text, elided, rows) = drawn.iter().find(|(text, ..)| text.starts_with(name)).unwrap();
        assert!(!elided && *rows == 2, "{text:?}: {rows} rows");
    }
}

/// A template saved into the folder while the program is in the background is there on return.
#[test]
fn a_template_added_to_the_folder_appears_when_the_window_is_back() {
    let dir = TempDir::new("start-templates");
    let mut h = start_page();
    h.state_mut().run("options", serde_json::json!({ "TEMPLATEPATH": dir.to_str().unwrap() })).unwrap();
    h.run_steps(2);
    dir.file("plans.dwt", "");
    for focused in [false, true] {
        h.input_mut().focused = focused;
        h.input_mut().events.push(egui::Event::WindowFocused(focused));
        h.run_steps(2);
    }
    open_others(&mut h);
    assert!(shows(&h, "plans.dwt"));
}

/// A template picked with Browse opens its drawing; after Cancel, or a file that is no template, the page stays.
#[test]
fn browsing_for_a_template_leaves_the_page_only_with_a_drawing() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()), plot: None });
    let dir = TempDir::new("browse-template");
    let good = dir.file("plans.dxf", "");
    for (pick, opens) in [(None, false), (Some(dir.path_str("gone.dxf")), false), (Some(good), true)] {
        let services = Services { pick_open: Some(Box::new(move || pick.clone())), ..Services::default() };
        let mut h = start_page_with(services);
        h.get_by_role_and_label(Role::Button, "Browse for Template...").click();
        h.run_steps(3);
        assert_eq!((h.state().session.docs.len(), h.state().ui.start_tab), (usize::from(opens), !opens));
    }
}

/// A routine opened on the page with no drawing, as another launch hands it over, gets one to load into.
#[test]
fn a_lisp_file_opened_on_the_page_loads_into_a_new_drawing() {
    let dir = TempDir::new("start-lisp");
    let routine = dir.file("routine.lsp", "(setvar \"LTSCALE\" 7.0)");
    let mut h = start_page();
    h.state_mut().open_path(std::path::Path::new(&routine));
    h.run_steps(3);
    let app = h.state();
    assert!(app.session.docs.len() == 1 && !app.ui.start_tab);
    assert_eq!(app.session.doc().unwrap().header.f64("LTSCALE", 1.0), 7.0);
}

/// In the smallest window the last recent file is reached by scrolling.
#[test]
fn recent_files_scroll_in_a_low_window() {
    let mut h = start_page();
    h.set_size(vec2(900.0, 560.0));
    h.state_mut().ui.recent_files = (1..=9).map(|i| format!("no-such-folder/plan{i}.dxf")).collect();
    h.run_steps(3);
    let last = |h: &Harness<'static, CadApp>| {
        let shapes = &h.output().shapes;
        shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "plan9.dxf" && s.clip_rect.contains(t.pos) => Some(t.pos),
            _ => None,
        })
    };
    assert!(last(&h).is_none(), "below the window at first");
    h.hover_at(egui::pos2(600.0, 400.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::default(),
    });
    h.run_steps(30);
    let at = last(&h).expect("scrolled into view");
    assert!(at.y < 560.0);
}
