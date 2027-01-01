//! File ▸ Page Setup Manager: a sheet of the user's own size (#4080), for a road or railway strip
//! printed on paper cut to length, typed by keyboard in the layout's paper units.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        // The dialog's other combo boxes have no accessible name yet; not this test's subject.
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

/// Type `text` into the field named `label` and leave it with Tab.
fn type_in(h: &mut Harness<'static, CadApp>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run();
    h.key_press(egui::Key::Tab);
    h.run_steps(5);
}

fn page(h: &Harness<'static, CadApp>) -> cadcraft_doc::PageSetup {
    h.state().session.doc().unwrap().layout("Layout1").unwrap().page.clone()
}

#[test]
fn page_setup_takes_a_typed_strip_and_refuses_no_size() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("pagesetup", json!({ "layout": "Layout1", "device": "CADCraft PDF", "paperUnits": "mm" })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    h.get_by_role_and_label(Role::ComboBox, "Paper size").click();
    h.run_steps(3);
    // The list opens scrolled to the current sheet. Custom size is the first entry.
    h.key_press(egui::Key::Home);
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Custom size").click();
    h.run_steps(5);
    assert!(page(&h).paper.starts_with("User ("), "{}", page(&h).paper);
    type_in(&mut h, "Width (mm)", "5000");
    type_in(&mut h, "Height (mm)", "594");
    let p = page(&h);
    assert_eq!((p.device.as_str(), p.width_mm, p.height_mm, p.landscape), ("CADCraft PDF", 594.0, 5000.0, true), "{}", p.paper);
    // No size: the text stays with an error, announced, and the sheet is unchanged.
    type_in(&mut h, "Width (mm)", "0");
    let error = h.get_by_label_contains("Type a size from 1 to");
    assert_eq!(error.accesskit_node().live(), egui::accesskit::Live::Polite);
    assert_eq!(h.get_by_label("Width (mm)").value().as_deref(), Some("0"));
    assert_eq!((page(&h).width_mm, page(&h).height_mm), (594.0, 5000.0));
    // Typing the size it had clears the error.
    type_in(&mut h, "Width (mm)", "5000");
    assert!(h.query_by_label_contains("Type a size from 1 to").is_none());
    assert_eq!((page(&h).width_mm, page(&h).height_mm, page(&h).landscape), (594.0, 5000.0, true));
    // Text left with an error does not come back when the manager opens again.
    type_in(&mut h, "Width (mm)", "0");
    assert!(h.query_by_label_contains("Type a size from 1 to").is_some());
    // Opened again on the very next pass.
    h.get_by_role_and_label(Role::Dialog, "Page Setup Manager").get_by_role_and_label(Role::Button, "Close").click();
    h.step();
    h.state_mut().start("pagesetup");
    h.run_steps(5);
    assert!(h.query_by_label_contains("Type a size from 1 to").is_none());
    assert_eq!(h.get_by_label("Width (mm)").value().as_deref(), Some("5000"));
    // A size typed and left by clicking another control is kept, not lost to the click.
    h.get_by_label("Width (mm)").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("4000".into()));
    h.run();
    h.get_by_label("Portrait").click();
    h.run_steps(5);
    assert_eq!((page(&h).width_mm, page(&h).height_mm, page(&h).landscape), (594.0, 4000.0, true));
    // So is one left by picking another layout in the list.
    h.get_by_label("Width (mm)").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("3000".into()));
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Page Setup Manager").get_by_label("Layout2").click();
    h.run_steps(5);
    assert_eq!(page(&h).height_mm, 3000.0, "Layout1 kept the width typed before Layout2 was picked");
}

#[test]
fn an_inch_layout_types_its_sheet_in_inches() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let custom = json!({ "layout": "Layout1", "device": "CADCraft PDF", "width": 300.0, "height": 600.0, "landscape": false });
    app.run("pagesetup", custom).unwrap();
    app.run("pagesetup", json!({ "layout": "Layout1", "paperUnits": "inches" })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    assert!(h.query_by_label("Width (mm)").is_none());
    // Shown rounded (11.811 in); moving through it without typing leaves the 300 mm as it is.
    assert_eq!(h.get_by_label("Width (in)").value().as_deref(), Some("11.811"));
    h.get_by_label("Width (in)").focus();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run_steps(5);
    assert_eq!(page(&h).width_mm, 300.0);
    type_in(&mut h, "Height (in)", "100");
    let p = page(&h);
    assert_eq!(p.width_mm, 300.0);
    assert!((p.height_mm - 2540.0).abs() < 1e-9, "{}", p.height_mm);
}

#[test]
fn a_size_typed_in_one_drawing_stays_out_of_the_next() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let strip = json!({ "layout": "Layout1", "device": "CADCraft PDF", "paperUnits": "mm", "width": 594.0, "height": 5000.0 });
    app.run("pagesetup", strip.clone()).unwrap();
    app.run("new", json!({})).unwrap();
    app.run("pagesetup", strip).unwrap();
    app.run("document.switch", json!({ "index": 0 })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    type_in(&mut h, "Width (mm)", "0");
    assert!(h.query_by_label_contains("Type a size from 1 to").is_some());
    // The manager stays open on the other drawing's Layout1, same device and units.
    h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
    h.run_steps(5);
    assert!(h.query_by_label_contains("Type a size from 1 to").is_none());
    assert_eq!(h.get_by_label("Width (mm)").value().as_deref(), Some("5000"));
}
