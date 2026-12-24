//! Layout from Template (#1183) from the menus: the file dialog, the window that asks which
//! layouts to add, by mouse and keyboard, and what Cancel, a switched drawing and a missing file
//! dialog leave.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Drawing, Space};
use cadcraft_ui_egui::{CadApp, Services, menus, shortcut_menus};
use egui::accesskit::{Role, Toggled};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

/// The hooks every module of this binary installs: each file reads as a new metric drawing, with
/// the layouts Layout1 and Layout2.
fn hooks() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Err("no writer in this test".into()), plot: None });
}

/// An app whose file dialog answers with this source file, which exists; what it holds is up to
/// [`hooks`].
fn harness() -> Harness<'static, CadApp> {
    hooks();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let services = Services { pick_open: Some(Box::new(move || Some(file.to_string()))), ..Services::default() };
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        CadApp::new(Session::new(), services),
    );
    h.run_steps(3);
    h
}

fn names(h: &Harness<'_, CadApp>) -> Vec<String> {
    h.state().session.doc().unwrap().layouts.iter().map(|l| l.name.clone()).collect()
}

fn asking(h: &Harness<'_, CadApp>) -> bool {
    h.query_by_label("Layouts to add from Cargo.toml:").is_some()
}

#[test]
fn the_menu_asks_which_layouts_and_opens_the_first_added() {
    let mut h = harness();
    menus::activate(h.state_mut(), "layout.template");
    h.run_steps(3);
    assert!(asking(&h) && h.state().shows_modal());
    assert_eq!(names(&h).len(), 2, "nothing yet");
    // The first is ticked and has the keyboard: Tab and Space tick the second.
    assert!(h.get_by_role_and_label(Role::CheckBox, "Layout1").accesskit_node().is_focused());
    for key in [Key::Tab, Key::Space] {
        h.key_press(key);
        h.run_steps(2);
    }
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!asking(&h));
    assert_eq!(names(&h), ["Layout1", "Layout2", "Layout1 (2)", "Layout2 (2)"]);
    assert_eq!(h.state().session.state().unwrap().space, Space::Paper("Layout1 (2)".into()));
}

#[test]
fn cancel_and_esc_add_nothing_and_ok_needs_a_layout() {
    let mut h = harness();
    for esc in [false, true] {
        shortcut_menus::choose(h.state_mut(), &egui::Context::default(), "layout:template:Model");
        h.run_steps(3);
        assert!(asking(&h));
        // Select all ticks the other one too, then clears both.
        for on in [true, false] {
            h.get_by_label("Select all").click();
            h.run_steps(2);
            assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Layout2").accesskit_node().toggled() == Some(Toggled::True), on);
        }
        assert!(h.get_by_label("OK").accesskit_node().is_disabled());
        if esc {
            h.key_press(Key::Escape)
        } else {
            h.get_by_label("Cancel").click()
        }
        h.run_steps(3);
        assert!(!asking(&h));
    }
    assert_eq!(names(&h).len(), 2);
    assert!(!h.state().session.state().unwrap().is_dirty());
}

/// The layouts go into the drawing they were asked for, or nowhere.
#[test]
fn another_drawing_shown_meanwhile_ends_the_question() {
    let mut h = harness();
    menus::activate(h.state_mut(), "layout.template");
    h.run_steps(2);
    h.state_mut().run("new", serde_json::json!({})).unwrap();
    h.run_steps(3);
    assert!(!asking(&h) && !h.state().shows_modal());
    assert!(h.state().session.docs.iter().all(|d| d.doc.layouts.len() == 2));
}

#[test]
fn without_a_file_dialog_the_command_line_asks_and_the_web_says_so() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "layout.template");
    assert!(app.session.prompt_text().contains("Enter template or drawing file name"), "{}", app.session.prompt_text());

    let mut app = CadApp::new(Session::new(), Services { no_file_system: true, ..Services::default() });
    menus::activate(&mut app, "layout.template");
    assert!(!app.session.prompting());
    assert!(app.session.log.iter().any(|l| l.contains("not available in the browser")), "{:?}", app.session.log);
}
