//! Open Hyperlink in the window: a page or a drawing is opened only by the Open button of a
//! question that shows the address, and the right-click menu offers it for objects with a link.

use cadcraft_engine::Session;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, context_menu, menus};
use egui::{Key, OutputCommand, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// A window with one selected line that has the link `url`.
fn window(url: &str) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let h = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    app.run("hyperlink", json!({ "handles": [h], "url": url })).unwrap();
    app.run("select", json!({ "handles": [h] })).unwrap();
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

/// The pages opened and the texts copied over the next frames.
fn asked_of_the_system(h: &mut Harness<'static, CadApp>) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..4 {
        h.step();
        out.extend(h.output().platform_output.commands.iter().filter_map(|c| match c {
            OutputCommand::OpenUrl(u) => Some(format!("open {}", u.url)),
            OutputCommand::CopyText(t) => Some(format!("copy {t}")),
            _ => None,
        }));
    }
    out
}

#[test]
fn a_page_opens_only_once_it_is_agreed_to() {
    let url = "https://example.com/doors";
    let mut h = window(url);
    menus::activate(h.state_mut(), "hyperlink.open");
    assert_eq!(asked_of_the_system(&mut h), Vec::<String>::new());
    assert!(h.query_by_label_contains(url).is_some(), "the question shows the address");
    h.key_press(Key::Escape);
    assert_eq!(asked_of_the_system(&mut h), Vec::<String>::new());
    assert!(h.query_by_label_contains(url).is_none(), "Esc closed the question");

    menus::activate(h.state_mut(), "hyperlink.open");
    h.run_steps(3);
    h.get_by_label("Copy Address").click();
    assert_eq!(asked_of_the_system(&mut h), [format!("copy {url}")]);

    menus::activate(h.state_mut(), "hyperlink.open");
    h.run_steps(3);
    h.get_by_label("Open").click();
    assert_eq!(asked_of_the_system(&mut h), [format!("open {url}")]);
    // Once.
    assert_eq!(asked_of_the_system(&mut h), Vec::<String>::new());
}

/// What isn't opened is shown, without a button that would open it.
#[test]
fn a_program_can_only_be_copied() {
    let mut h = window("javascript:alert(1)");
    menus::activate(h.state_mut(), "hyperlink.open");
    h.run_steps(3);
    assert!(h.query_by_label_contains("javascript:alert(1)").is_some());
    assert!(h.query_by_label("Open").is_none() && h.query_by_label("Copy Address").is_some());
}

#[test]
fn a_place_in_the_drawing_is_shown_without_a_question() {
    let mut h = window("#Layout1");
    menus::activate(h.state_mut(), "hyperlink.open");
    h.run_steps(3);
    assert!(h.query_by_label("Copy Address").is_none());
    assert_eq!(h.state().session.space().layout(), Some("Layout1"));
}

/// What can't be shown is said, from the menu and typed.
#[test]
fn a_missing_place_is_reported() {
    let mut h = window("#Sheet 7");
    let said = |app: &CadApp| app.session.log.iter().filter(|l| l.contains("Sheet 7")).count();
    let before = said(h.state());
    menus::activate(h.state_mut(), "hyperlink.open");
    assert_eq!(said(h.state()), before + 1);
    h.state_mut().cmdline("HYPERLINK.OPEN");
    assert_eq!(said(h.state()), before + 2);
}

#[test]
fn the_right_click_menu_offers_it_for_a_link() {
    let h = window("https://example.com");
    let mut app = h.into_state();
    let offered = |app: &CadApp| context_menu::entries(app).iter().flatten().any(|e| matches!(e, Entry::Item { id, .. } if id == "hyperlink.open"));
    assert!(offered(&app));
    app.run("hyperlink", json!({ "remove": true })).unwrap();
    assert!(!offered(&app));
}
