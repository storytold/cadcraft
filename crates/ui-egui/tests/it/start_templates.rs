//! The templates on the start page (#1182).

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn start_page() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::empty(), Services::default());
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
    let dir = std::env::temp_dir().join(format!("cadcraft-start-templates-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = start_page();
    h.state_mut().run("options", serde_json::json!({ "TEMPLATEPATH": dir.to_str().unwrap() })).unwrap();
    h.run_steps(2);
    std::fs::write(dir.join("plans.dwt"), "").unwrap();
    for focused in [false, true] {
        h.input_mut().focused = focused;
        h.input_mut().events.push(egui::Event::WindowFocused(focused));
        h.run_steps(2);
    }
    open_others(&mut h);
    let found = shows(&h, "plans.dwt");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(found);
}
