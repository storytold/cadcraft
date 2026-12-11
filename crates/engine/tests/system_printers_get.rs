//! PLOTTERMANAGER `get` naming a system printer while the first listing is still under way (a
//! fresh CLI process) waits for the listing instead of reporting an unknown plotter. Its own test
//! binary: the system printers are set once per process, and the listing must not have run yet.

use cadcraft_doc::{DevicePaper, PlotterConfig};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::plotters::{PlotterStore, PrintJob, SystemPrinters, set_plotter_store, set_system_printers};
use serde_json::json;

/// A slow listing: the system answers after 300 ms.
fn printers() -> Vec<PlotterConfig> {
    std::thread::sleep(std::time::Duration::from_millis(300));
    vec![PlotterConfig {
        name: "Office_T120".into(),
        default_paper: "Letter".into(),
        papers: vec![DevicePaper { native_key: None, name: "Letter".into(), width: 215.9, height: 279.4, margins: [5.0; 4] }],
        system: true,
        ..PlotterConfig::default()
    }]
}

/// Refuses every job: this test never prints.
fn print(_: &PrintJob) -> Result<String, String> {
    Err("no printing in this test".into())
}

/// `get` and `save` wait (bounded) for the first listing, as PLOT does.
#[test]
fn get_waits_for_the_first_printer_listing() {
    set_plotter_store(PlotterStore::memory());
    set_system_printers(SystemPrinters { list: printers, print });
    let mut s = Session::new();
    let r = s.execute("plottermanager", &json!({ "action": "get", "name": "Office_T120" })).unwrap();
    assert_eq!((&r["name"], &r["system"]), (&json!("Office_T120"), &json!(true)), "{r}");
    let r = s.execute("plottermanager", &json!({ "action": "save", "name": "Office_T120" })).unwrap();
    assert!(r["text"].as_str().is_some_and(|t| t.contains("Letter")), "{r}");
}
