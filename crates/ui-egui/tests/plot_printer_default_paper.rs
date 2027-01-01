//! In the Plot dialog a printer chosen for Model brings the paper it is set to use (A4 on most
//! printers outside North America) instead of the one nearest the sheet the dialog starts with;
//! a paper chosen in the dialog stays, and so does a layout's own sheet.
//!
//! Its own test binary: the system printers are process-wide and set once.

use cadcraft_doc::{DevicePaper, PlotterConfig};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::plotters::{PlotterStore, SystemPrinters, set_plotter_store, set_system_printers, system_printers_pending};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

fn printers() -> Vec<PlotterConfig> {
    let paper = |name: &str, width, height| DevicePaper { name: name.into(), width, height, margins: [5.0; 4] };
    let papers = vec![paper("Letter", 215.9, 279.4), paper("A4", 210.0, 297.0)];
    vec![PlotterConfig { name: "Office".into(), default_paper: "A4".into(), papers, system: true, ..PlotterConfig::default() }]
}

fn pick(h: &mut Harness<'_, CadApp>, list: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

fn paper(h: &Harness<'_, CadApp>) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Paper size").accesskit_node().value().unwrap_or_default()
}

#[test]
fn a_printer_chosen_for_model_brings_its_default_paper() {
    set_plotter_store(PlotterStore::memory());
    set_system_printers(SystemPrinters { list: printers, print: |_| Ok("Office-1".into()) });
    let mut s = Session::new();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "Letter" })).unwrap();
    while system_printers_pending() || !cadcraft_engine::cmd::plotters::devices().iter().any(|d| d.name == "Office") {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        CadApp::new(s, Services::default()),
    );
    h.run_steps(5);
    menus::activate(h.state_mut(), "plot");
    h.run_steps(5);

    pick(&mut h, "Name", "Office");
    assert_eq!(paper(&h), "A4", "the printer's own default, not the paper nearest the first sheet");
    pick(&mut h, "Paper size", "Letter");
    pick(&mut h, "Name", "None");
    pick(&mut h, "Name", "Office");
    assert_eq!(paper(&h), "Letter", "a paper chosen here stays");

    pick(&mut h, "Layout", "Layout1");
    pick(&mut h, "Name", "Office");
    assert_eq!(paper(&h), "Letter", "a layout keeps its own sheet");
}
