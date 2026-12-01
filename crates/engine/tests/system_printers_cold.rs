//! Commands that name a system printer while a listing is still under way, and a listing whose
//! host hook fails (#2171 review). Its own test binary: the system printers are set once per
//! process, and each step needs a listing that has not ended yet.

use std::sync::atomic::{AtomicUsize, Ordering};

use cadcraft_doc::{DevicePaper, PlotterConfig};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::plotters::{
    PlotterStore, PrintJob, SystemPrinters, refresh_system_printers, set_plotter_store, set_system_printers, system_printers_pending,
};
use serde_json::json;

static LISTINGS: AtomicUsize = AtomicUsize::new(0);

fn printer(name: &str, papers: &[(&str, f64, f64)]) -> PlotterConfig {
    PlotterConfig {
        name: name.into(),
        default_paper: papers[0].0.into(),
        papers: papers
            .iter()
            .map(|(n, w, h)| DevicePaper { native_key: None, name: (*n).into(), width: *w, height: *h, margins: [5.0; 4] })
            .collect(),
        system: true,
        ..PlotterConfig::default()
    }
}

/// The first listing fails (the host's hook panics); the next ones answer after 300 ms, the
/// second with `Office` only, later ones with the roll plotter `Office_T120` as well.
fn printers() -> Vec<PlotterConfig> {
    let n = LISTINGS.fetch_add(1, Ordering::SeqCst);
    assert!(n > 0, "the first listing fails");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut v = vec![printer("Office", &[("Tabloid", 279.4, 431.8)])];
    if n > 1 {
        v.push(printer("Office_T120", &[("Letter", 215.9, 279.4), ("Roll 24 in", 609.6, 914.4)]));
    }
    v
}

fn print(_: &PrintJob) -> Result<String, String> {
    Err("no printing in this test".into())
}

/// Wait (at most `limit`) for the listing under way to end.
fn until_listed(limit: std::time::Duration) -> std::time::Duration {
    let start = std::time::Instant::now();
    while system_printers_pending() && start.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    start.elapsed()
}

#[test]
fn commands_naming_a_printer_wait_for_the_listing_under_way() {
    set_plotter_store(PlotterStore::memory());
    // A user device named like a system printer, kept before anything is listed.
    let user = PlotterConfig {
        name: "Office".into(),
        papers: vec![DevicePaper { native_key: None, name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] }],
        ..PlotterConfig::default()
    };
    let file = cadcraft_doc::plotter_file_name("Office").unwrap();
    (PlotterStore::memory().write)(&file, &user.to_file_text()).unwrap();
    set_system_printers(SystemPrinters { list: printers, print });

    // A listing whose hook fails ends at once: nothing waits for it the full ten seconds, and the
    // next device list starts another.
    assert!(refresh_system_printers());
    let took = until_listed(std::time::Duration::from_secs(9));
    assert!(took < std::time::Duration::from_secs(5), "a failed listing is not waited for: {took:?}");
    assert_eq!(LISTINGS.load(Ordering::SeqCst), 1);

    // `new` copies the system printer `Office`, not the user device of that name, though the
    // listing it starts has not ended when the copy is asked for.
    let mut s = Session::new();
    let r = s.execute("plottermanager", &json!({ "action": "new", "name": "Office copy", "from": "Office" })).unwrap();
    assert_eq!(r["defaultPaper"], "Tabloid", "a copy of the system printer: {r}");

    // PAGESETUP changing the paper of the printer a layout already uses waits for the listing
    // under way, as it would with the printer named: the roll is that printer's paper.
    let layout = s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").map(|l| l.page.device = "Office_T120".into());
    assert!(layout.is_some(), "the drawing has Layout1");
    assert!(refresh_system_printers());
    assert!(system_printers_pending(), "a listing is under way");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "Roll 24 in" })).unwrap();
    let page = &s.doc().unwrap().layout("Layout1").unwrap().page;
    assert_eq!((page.device.as_str(), page.paper.as_str()), ("Office_T120", "Roll 24 in"));
}
