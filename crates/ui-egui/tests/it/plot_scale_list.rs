//! The scale of a plot is picked from a list or typed as `1 mm = 50 drawing units` (#3217), in the
//! Page Setup Manager and the Plot dialog.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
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

/// The value the field named `label` shows.
fn value(h: &Harness<'static, CadApp>, label: &str) -> String {
    h.get_by_label(label).accesskit_node().value().unwrap_or_default()
}

/// The scale the list shows.
fn listed(h: &Harness<'static, CadApp>) -> String {
    h.get(by().label("Scale").role(Role::ComboBox)).accesskit_node().value().unwrap_or_default()
}

fn saved_scale(h: &Harness<'static, CadApp>) -> f64 {
    h.state().session.doc().unwrap().layout("Layout1").unwrap().page.scale
}

#[test]
fn page_setup_picks_a_scale_or_takes_paper_and_drawing_units() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("pagesetup", json!({ "layout": "Layout1", "paper": "A3", "paperUnits": "mm", "scaleToFit": false, "scale": 1 })).unwrap();
    app.start("pagesetup");
    let mut h = harness(app);
    h.get(by().label("Scale").role(Role::ComboBox)).click();
    h.run_steps(3);
    // Where the interface font is taller (Windows), the row starts out below the part of the list in view.
    h.get_by_label("1:200").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("1:200").click();
    h.run_steps(5);
    assert_eq!(saved_scale(&h), 0.005);
    assert_eq!((value(&h, "Scale: mm on paper"), value(&h, "Scale: drawing units")), ("1".into(), "200".into()));
    // A drawing in metres at 1:50: a metre of paper shows 50 units, and stays written that way.
    type_in(&mut h, "Scale: mm on paper", "1000");
    type_in(&mut h, "Scale: drawing units", "50");
    assert_eq!(saved_scale(&h), 20.0);
    assert_eq!((value(&h, "Scale: mm on paper"), value(&h, "Scale: drawing units")), ("1000".into(), "50".into()));
    assert_eq!(listed(&h), "Custom");
    // A ratio in one field is the whole scale, and no scale leaves it as it was.
    type_in(&mut h, "Scale: drawing units", "1:50");
    assert_eq!((saved_scale(&h), listed(&h).as_str()), (0.02, "1:50"));
    // The field Tab goes to next shows the new scale, and leaving it keeps that scale.
    type_in(&mut h, "Scale: mm on paper", "1:200");
    assert_eq!(value(&h, "Scale: drawing units"), "200");
    h.key_press(egui::Key::Tab);
    h.run_steps(5);
    assert_eq!(saved_scale(&h), 0.005);
    // So does the field clicked while a ratio waits in the other.
    h.get_by_label("Scale: drawing units").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5:1".into()));
    h.run();
    h.get_by_label("Scale: mm on paper").click();
    h.run_steps(5);
    assert_eq!(value(&h, "Scale: mm on paper"), "5");
    h.key_press(egui::Key::Tab);
    h.run_steps(5);
    assert_eq!(saved_scale(&h), 5.0);
    type_in(&mut h, "Scale: drawing units", "1:50");
    type_in(&mut h, "Scale: drawing units", "0");
    assert_eq!((saved_scale(&h), value(&h, "Scale: drawing units").as_str()), (0.02, "50"));
}

/// Plot opened in a second app leaves this app's Plot dialog, and what was typed in it, alone.
/// Plot opened again in this app starts afresh.
#[test]
fn plot_opened_in_another_app_keeps_this_apps_plot_dialog() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.start("plot");
    let mut h = harness(app);
    h.get_by_label("Fit to paper").click();
    h.run_steps(5);
    type_in(&mut h, "Scale: in on paper", "0.25");
    type_in(&mut h, "Scale: drawing units", "12");
    assert_eq!(listed(&h), "1/4\" = 1'-0\"");
    let mut other = CadApp::new(Session::new(), Services::default());
    other.start("plot");
    h.run_steps(5);
    assert_eq!(listed(&h), "1/4\" = 1'-0\"");
    h.state_mut().start("plot");
    h.run_steps(5);
    assert_ne!(listed(&h), "1/4\" = 1'-0\"");
}

/// Use Close beside Print, independently of the title bar's close action.
fn close_preview(h: &Harness<'_, CadApp>) {
    let preview = h.get_by_role_and_label(Role::Dialog, "Plot Preview");
    let print = preview.get_by_role_and_label(Role::Button, "Print...").rect();
    let close =
        preview.get_all_by_role_and_label(Role::Button, "Close").find(|b| print.y_range().contains(b.rect().center().y)).expect("Close beside Print");
    assert!(print.is_positive() && close.rect().is_positive(), "both preview actions are visible");
    close.click();
}

/// PREVIEW in a second app leaves the preview this app's Plot dialog opened alone: it still goes
/// back to the dialog. PREVIEW started in this app makes it a preview of its own.
#[test]
fn preview_opened_in_another_app_keeps_this_apps_way_back_to_plot() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.start("plot");
    let mut h = harness(app);
    h.get_by_label("Preview").click();
    h.run_steps(5);
    let mut other = CadApp::new(Session::new(), Services::default());
    other.start("preview");
    h.run_steps(5);
    close_preview(&h);
    h.run_steps(5);
    assert!(h.query_by_label("Fit to paper").is_some(), "back in the Plot dialog");
    h.get_by_label("Preview").click();
    h.run_steps(5);
    h.state_mut().start("preview");
    h.run_steps(5);
    close_preview(&h);
    h.run_steps(5);
    assert!(h.query_by_label("Fit to paper").is_none(), "PREVIEW's own window does not open Plot");
}

/// Model has no page setup: its paper says that the scale is in inches.
#[test]
fn a_model_plot_on_an_inch_sheet_takes_its_scale_in_inches() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.start("plot");
    let mut h = harness(app);
    h.get_by_label("Fit to paper").click();
    h.run_steps(5);
    type_in(&mut h, "Scale: in on paper", "0.25");
    type_in(&mut h, "Scale: drawing units", "12");
    assert_eq!(listed(&h), "1/4\" = 1'-0\"");
}

/// An SVG of a layout's whole sheet is drawn at 1:1, and the dialogs with the fit and the scale say
/// so; not on another device, at 1:1, or over a plot window, which SVG scales (#5063).
#[test]
fn a_layout_on_an_svg_device_says_that_its_scale_does_not_apply() {
    let said = |dialog: &str, device: &str, fit: bool, scale: f64, window: Option<[f64; 4]>| {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
        app.run("pagesetup", json!({ "layout": "Layout1", "device": device, "scaleToFit": fit, "scale": scale })).unwrap();
        if let Some(window) = window {
            let page = &mut app.session.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            (page.plot_area, page.plot_window) = ("window".into(), window);
        }
        app.start(dialog);
        harness(app).query_by_label_contains("SVG draws the sheet at 1:1").is_some()
    };
    for dialog in ["pagesetup", "plot"] {
        assert!(said(dialog, "CADCraft SVG", false, 0.5, None), "{dialog}: scale");
        assert!(said(dialog, "CADCraft SVG", true, 1.0, None), "{dialog}: fit");
        assert!(!said(dialog, "CADCraft SVG", false, 1.0, None), "{dialog}: 1:1");
        assert!(!said(dialog, "CADCraft PDF", false, 0.5, None), "{dialog}: PDF");
        assert!(!said(dialog, "CADCraft SVG", true, 1.0, Some([1.0, 1.0, 5.0, 5.0])), "{dialog}: fitted window");
    }
    // With the fit off, both keep the window and its scale (#5064).
    for dialog in ["pagesetup", "plot"] {
        assert!(!said(dialog, "CADCraft SVG", false, 0.5, Some([1.0, 1.0, 5.0, 5.0])), "{dialog}: window at a scale");
    }
}

/// An SVG plot of a layout's extents shows the whole sheet: the dialogs say so also at 1:1, and the
/// Plot dialog offers no centring there.
#[test]
fn a_layouts_extents_on_an_svg_device_say_that_the_sheet_is_drawn() {
    for (dialog, device, said, centred) in [
        ("plot", "CADCraft SVG", true, false),
        ("plot", "CADCraft PDF", false, true),
        ("pagesetup", "CADCraft SVG", true, true),
        ("pagesetup", "CADCraft PDF", false, true),
    ] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
        app.run("pagesetup", json!({ "layout": "Layout1", "device": device, "plotArea": "extents", "scaleToFit": false, "scale": 1 })).unwrap();
        app.start(dialog);
        let h = harness(app);
        assert_eq!(h.query_by_label_contains("SVG draws the whole sheet").is_some(), said, "{dialog}, {device}");
        assert_eq!(h.query_by_label("Center the plot").is_some(), centred, "{dialog}, {device}: centring");
    }
}

/// Each field of the plot window is named by its corner and its axis.
#[test]
fn the_corners_of_the_plot_window_have_names_of_their_own() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
    app.run("pagesetup", json!({ "layout": "Layout1", "plotArea": "window", "window": [[1, 2], [5, 4]] })).unwrap();
    app.start("plot");
    let mut h = harness(app);
    let names = ["First corner: X", "First corner: Y", "Opposite corner: X", "Opposite corner: Y"];
    assert_eq!(names.map(|n| value(&h, n)), ["1", "2", "5", "4"]);
    type_in(&mut h, "Opposite corner: X", "6");
    assert_eq!(names.map(|n| value(&h, n)), ["1", "2", "6", "4"]);
}
