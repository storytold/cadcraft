//! While the system's printers are still being listed, the Plot dialog's OK waits when the device
//! named may turn out a printer (review of #2171): it neither saves a file nor prints.
//!
//! Its own test binary: the system printers are process-wide and set once.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use cadcraft_doc::{DevicePaper, PlotterConfig};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, SystemPrinters, set_plotter_store, set_system_printers, system_printers_pending};
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

/// The system has answered.
static ANSWERED: AtomicBool = AtomicBool::new(false);
/// The jobs sent to the printer.
static JOBS: AtomicUsize = AtomicUsize::new(0);

fn printers() -> Vec<PlotterConfig> {
    while !ANSWERED.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let papers = vec![DevicePaper { name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] }];
    vec![PlotterConfig { name: "Office".into(), default_paper: "A4".into(), papers, system: true, ..PlotterConfig::default() }]
}

#[test]
fn ok_waits_for_the_printer_list_then_prints() {
    set_plotter_store(PlotterStore::memory());
    set_io(IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |_, _| Err("no writer in this test".into()),
        plot: Some(|_, _, _| Ok(b"%PDF-1.4 test".to_vec())),
    });
    // The page setup names a user plotter; a printer of its name is listed later.
    let mut s = Session::new();
    s.execute("plottermanager", &json!({ "action": "new", "name": "Office" })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "Office", "paper": "A4" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    set_system_printers(SystemPrinters {
        list: printers,
        print: |_| {
            JOBS.fetch_add(1, Ordering::Relaxed);
            Ok("Office-1".into())
        },
    });
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = asked.clone();
    let pick_save = move |name: &str| {
        log.borrow_mut().push(name.to_string());
        None
    };
    let app = CadApp::new(s, Services { pick_save: Some(Box::new(pick_save)), ..Services::default() });
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    menus::activate(h.state_mut(), "plot");
    h.run_steps(5);
    assert!(h.get_by_label("OK").accesskit_node().is_disabled(), "the device may yet turn out a printer");
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert!(asked.borrow().is_empty() && JOBS.load(Ordering::Relaxed) == 0);

    ANSWERED.store(true, Ordering::Relaxed);
    let started = std::time::Instant::now();
    while system_printers_pending() || h.get_by_label("OK").accesskit_node().is_disabled() {
        assert!(started.elapsed() < Duration::from_secs(30), "the list never came");
        std::thread::sleep(Duration::from_millis(20));
        h.run_steps(1);
    }
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_eq!(JOBS.load(Ordering::Relaxed), 1, "it prints");
    assert!(asked.borrow().is_empty(), "no file is asked for");
}
