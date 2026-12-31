//! A printer listing that doesn't end within the wait: PLOT naming an unknown device waits for it
//! once, not again for its fallback and its error message. Its own test binary: the system
//! printers are set once per process.

use cadcraft_doc::{Drawing, PageSetup, PlotterConfig, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, PrintJob, SystemPrinters, page_device_listed, set_plotter_store, set_system_printers};
use serde_json::{Value, json};

/// A listing that hangs far past the wait.
fn printers() -> Vec<PlotterConfig> {
    std::thread::sleep(std::time::Duration::from_secs(120));
    Vec::new()
}

fn print(_: &PrintJob) -> Result<String, String> {
    Err("no printing in this test".into())
}

fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_system_printers(SystemPrinters { list: printers, print });
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Err("no writer in this test".into()), plot: Some(pdf) });
    Session::new()
}

fn pdf(_: &Drawing, _: &Space, _: &Value) -> Result<Vec<u8>, String> {
    Ok(b"%PDF-1.4".to_vec())
}

#[test]
fn what_names_no_printer_does_not_wait_for_a_hung_listing() {
    let mut s = session();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    let start = std::time::Instant::now();
    // A layout with no device plots at once.
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "None" })).unwrap();
    s.execute("exportpdf", &json!({ "layout": "Layout1" })).unwrap();
    // A dialog changing its device never waits.
    let mut page = PageSetup::default();
    assert!(page_device_listed("plot", &json!({ "device": "Nope" }), &mut page).is_err());
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

#[test]
fn an_unknown_device_waits_for_a_hung_listing_only_once() {
    let mut s = session();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    let start = std::time::Instant::now();
    let r = s.execute("plot", &json!({ "layout": "Model", "device": "Nope" }));
    let took = start.elapsed();
    assert!(r.unwrap_err().to_string().contains("unknown plotter `Nope`"));
    // One wait of PRINTERS_WAIT (10 s), not three.
    assert!(took < std::time::Duration::from_secs(15), "{took:?}");
}
