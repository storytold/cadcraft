//! System printers (#670 step 2): the host lists them as devices, and PLOT to one sends the
//! plotter's PDF to the host instead of returning a file.

use std::sync::Mutex;

use cadcraft_doc::{DevicePaper, Drawing, PlotterConfig, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, PrintJob, SystemPrinters, set_plotter_store, set_system_printers};
use serde_json::{Value, json};

/// One test at a time: they share the jobs printed.
static SERIAL: Mutex<()> = Mutex::new(());

/// The jobs printed: printer, paper, copies, title, the options the plot hook got.
static JOBS: Mutex<Vec<(String, String, u32, String, Value)>> = Mutex::new(Vec::new());

fn echo_plot(_: &Drawing, _: &Space, opts: &Value) -> Result<Vec<u8>, String> {
    Ok(opts.to_string().into_bytes())
}

fn printers() -> Vec<PlotterConfig> {
    vec![PlotterConfig {
        name: "Office_T120".into(),
        description: "HP DesignJet T120".into(),
        default_paper: "Letter".into(),
        papers: vec![
            DevicePaper { name: "Letter".into(), width: 215.9, height: 279.4, margins: [5.0; 4] },
            DevicePaper { name: "Roll 24 in".into(), width: 609.6, height: 914.4, margins: [5.0; 4] },
            DevicePaper { name: "A4 (borderless)".into(), width: 210.0, height: 297.0, margins: [0.0; 4] },
            DevicePaper { name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] },
        ],
        system: true,
        system_default: true,
        ..PlotterConfig::default()
    }]
}

fn print(j: &PrintJob) -> Result<String, String> {
    let opts = serde_json::from_slice(j.pdf).map_err(|e| e.to_string())?;
    JOBS.lock().unwrap().push((j.printer.into(), j.paper.into(), j.copies, j.title.into(), opts));
    Ok(format!("{}-7", j.printer))
}

fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_system_printers(SystemPrinters { list: printers, print });
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Err("no writer in this test".into()), plot: Some(echo_plot) });
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s
}

#[test]
fn system_printers_are_devices_and_plot_prints_on_them() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    let r = s.execute("plottermanager", &json!({})).unwrap();
    let names: Vec<&str> = r["devices"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["CADCraft PDF", "CADCraft PNG", "CADCraft JPEG", "CADCraft SVG", "Office_T120"]);

    let r = s.execute("plot", &json!({ "layout": "Model", "device": "office_t120", "paper": "Roll 24 in", "copies": 2 })).unwrap();
    assert_eq!(r["job"], "Office_T120-7");
    assert_eq!(r["copies"], 2);
    assert!(r.get("data").is_none());
    let (printer, paper, copies, title, opts) = JOBS.lock().unwrap().pop().unwrap();
    assert_eq!((printer.as_str(), paper.as_str(), copies), ("Office_T120", "Roll 24 in", 2));
    assert!(title.ends_with(" - Model"), "{title}");
    // The plotter wrote a PDF on the printer's paper.
    assert_eq!(opts["output"], "pdf");
    assert_eq!(opts["width"], 609.6);

    // EXPORTPDF to the same device still returns the PDF.
    let r = s.execute("exportpdf", &json!({ "layout": "Model", "device": "Office_T120" })).unwrap();
    assert!(r.get("data").is_some() && r.get("job").is_none());
    assert!(JOBS.lock().unwrap().is_empty());

    // A printer takes the PDF before the output's own checks: an SVG with a model-space offset
    // (which SVG refuses) still prints.
    let r = s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "output": "svg", "center": false, "offset": [5, 5] })).unwrap();
    assert_eq!(r["job"], "Office_T120-7", "{r}");
    assert_eq!(JOBS.lock().unwrap().pop().unwrap().4["output"], "pdf");

    // A `printer` passed with the call never prints: EXPORTPDF and PLOT without a printer
    // device write their file.
    let r = s.execute("exportpdf", &json!({ "layout": "Model", "printer": "Office_T120" })).unwrap();
    assert!(r.get("data").is_some() && r.get("job").is_none());
    let r = s.execute("plot", &json!({ "layout": "Model", "device": "CADCraft PDF", "printer": "Office_T120" })).unwrap();
    assert!(r.get("job").is_none(), "{r}");
    assert!(JOBS.lock().unwrap().is_empty());

    // An unknown printer is refused, and copies are bounded.
    assert!(s.execute("plot", &json!({ "layout": "Model", "device": "Nope" })).is_err());
    let r = s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "copies": 100000 })).unwrap();
    assert_eq!(r["copies"], 999);
    assert_eq!(JOBS.lock().unwrap().pop().unwrap().2, 999);

    // A system printer is listed as one, and PLOTTERMANAGER neither edits nor deletes it.
    let list = s.execute("plottermanager", &json!({ "action": "list" })).unwrap();
    let t120 = list["devices"].as_array().unwrap().iter().find(|d| d["name"] == "Office_T120").cloned().unwrap();
    assert_eq!(t120["system"], true);
    assert_eq!(t120["default"], true);
    // A copy of it is the user's own device, not the system's default printer.
    s.execute("plottermanager", &json!({ "action": "new", "name": "My T120", "from": "Office_T120" })).unwrap();
    let copy = s.execute("plottermanager", &json!({ "action": "get", "name": "My T120" })).unwrap();
    assert_eq!((&copy["system"], &copy["default"]), (&json!(false), &json!(false)));
    s.execute("plottermanager", &json!({ "action": "delete", "name": "My T120" })).unwrap();
    let set = s.execute("plottermanager", &json!({ "action": "set", "name": "Office_T120", "description": "x" }));
    assert!(set.unwrap_err().to_string().contains("system printer"));
    assert!(s.execute("plottermanager", &json!({ "action": "delete", "name": "Office_T120" })).is_err());
}

#[test]
fn a_layout_sheet_prints_on_the_printers_paper_of_its_size() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    // The layout's sheet named as the PDF plotter names it, not as the printer does.
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4" })).unwrap();
    let named = s.doc().unwrap().layout("Layout1").unwrap().page.paper.clone();
    assert_ne!(named, "A4", "the test needs a sheet named otherwise than the printer's paper");
    let r = s.execute("plot", &json!({ "layout": "Layout1", "device": "Office_T120" })).unwrap();
    assert_eq!(r["job"], "Office_T120-7", "{r}");
    // The printer's own A4, with its margins (not the borderless one).
    assert_eq!(JOBS.lock().unwrap().pop().unwrap().1, "A4");
}

#[test]
fn a_printed_model_plot_remembers_its_plot_style_table() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "plotStyleTable": "monochrome.ctb" })).unwrap();
    JOBS.lock().unwrap().pop().unwrap();
    let model = s.doc().unwrap().model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default();
    assert_eq!(model, "monochrome.ctb", "the next Model plot starts from the table printed with");
}

#[test]
fn only_a_printer_named_for_the_plot_prints() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "Office_T120" })).unwrap();
    // The layout as set up, and PUBLISH, write the PDF rather than print.
    let r = s.execute("plot", &json!({ "layout": "Layout1" })).unwrap();
    assert!(r.get("job").is_none() && r.get("data").is_some(), "{r}");
    let r = s.execute("publish", &json!({ "layouts": ["Layout1"] })).unwrap();
    assert!(!r.to_string().contains("\"job\""), "{r}");
    // A file asked for is written, even with the printer named.
    let path = std::env::temp_dir().join(format!("cadcraft-printer-{}.pdf", std::process::id()));
    let r = s.execute("plot", &json!({ "layout": "Layout1", "device": "Office_T120", "path": path })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(r.get("job").is_none() && r.get("path").is_some(), "{r}");
    assert!(JOBS.lock().unwrap().is_empty());
    // Several sheets in one job would share one paper: refused.
    let r = s.execute("plot", &json!({ "layouts": ["Layout1", "Layout2"], "device": "Office_T120" }));
    assert!(r.is_err(), "{r:?}");
    assert!(JOBS.lock().unwrap().is_empty());
}

#[test]
fn the_printer_paper_follows_the_sheet_plotted() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4" })).unwrap();
    // The one sheet `layouts` names, whatever tab is showing (Model here), not the printer's default.
    s.execute("plot", &json!({ "layouts": ["Layout1"], "device": "Office_T120" })).unwrap();
    assert_eq!(JOBS.lock().unwrap().pop().unwrap().1, "A4");
    // A sheet sized by hand is printed on the printer's paper of that size, or refused.
    s.execute("plot", &json!({ "layout": "Layout1", "device": "Office_T120", "width": 609.6, "height": 914.4 })).unwrap();
    assert_eq!(JOBS.lock().unwrap().pop().unwrap().1, "Roll 24 in");
    assert!(s.execute("plot", &json!({ "layout": "Layout1", "device": "Office_T120", "width": 123, "height": 456 })).is_err());
    // From Model too: the size given wins over the printer's default paper, and stays the sheet.
    s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "width": 609.6, "height": 914.4 })).unwrap();
    let job = JOBS.lock().unwrap().pop().unwrap();
    assert_eq!((job.1.as_str(), &job.4["width"], &job.4["height"]), ("Roll 24 in", &json!(609.6), &json!(914.4)), "{:?}", job.4);
    // A layout's sheet whose paper name the printer has, at another size, is refused, not
    // printed on the paper of that name.
    s.doc_mut().unwrap().layouts.by_name_mut("Layout1").unwrap().page.width_mm = 220.0;
    assert!(s.execute("plot", &json!({ "layout": "Layout1", "device": "Office_T120" })).is_err());
    assert!(JOBS.lock().unwrap().is_empty());
}

/// A copy of a system printer made with PLOTTERMANAGER `new` is a user device; the printer keeps
/// its flag.
#[test]
fn a_copy_of_a_system_printer_is_a_user_device() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    let made = s.execute("plottermanager", &json!({ "action": "new", "name": "My T120", "from": "Office_T120" })).unwrap();
    let got = s.execute("plottermanager", &json!({ "action": "get", "name": "My T120" })).unwrap();
    for r in [&made, &got] {
        assert_eq!(r["system"], json!(false), "{r}");
    }
    let printer = s.execute("plottermanager", &json!({ "action": "get", "name": "Office_T120" })).unwrap();
    assert_eq!(printer["system"], json!(true), "the printer keeps its flag");
    // The device store is shared by the tests: leave it as it was.
    s.execute("plottermanager", &json!({ "action": "delete", "name": "My T120" })).unwrap();
}

/// The sheets `layouts` names decide the device, not the layout shown: several sheets with the
/// printer's layout shown make one PDF, and nothing is printed.
#[test]
fn the_sheets_named_decide_the_device_not_the_layout_shown() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    JOBS.lock().unwrap().clear();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "Office_T120" })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout2", "device": "CADCraft PDF", "paper": "A3" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("plot", &json!({ "layouts": ["Layout2"] })).unwrap();
    assert!(r.get("job").is_none() && r.get("data").is_some(), "{r}");
    let r = s.execute("plot", &json!({ "layouts": ["Layout1", "Layout2"] })).unwrap();
    assert_eq!(r["pages"], 2);
    assert!(r.get("job").is_none() && r.get("data").is_some(), "{r}");
    assert!(JOBS.lock().unwrap().is_empty());
}

/// The plot stamp: the drawing and the device are filled in by PLOT, the device's paper by its
/// name, the rest left to the plotter; a drawing named like a field keeps its name.
#[test]
fn the_plot_stamp_names_the_drawing_device_and_paper() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    JOBS.lock().unwrap().clear();
    s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "stamp": true })).unwrap();
    let stamp = JOBS.lock().unwrap().pop().unwrap().4["stamp"].as_str().unwrap().to_string();
    let title = s.state().unwrap().title.clone();
    assert_eq!(stamp, format!("{title}, {{layout}}, Office_T120, Letter, {{scale}}"), "the device's paper by its name");
    let r = s.execute("exportpdf", &json!({ "layout": "Model", "stamp": "Checked {device}\u{7}" })).unwrap();
    let opts: Value = serde_json::from_slice(&cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(opts["stamp"], "Checked CADCraft PDF");
    // Without a device, the stamp names the built-in device of the format written.
    let r = s.execute("plot", &json!({ "layout": "Model", "output": "png", "stamp": "Checked {device}" })).unwrap();
    let opts: Value = serde_json::from_slice(&cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(opts["stamp"], "Checked CADCraft PNG");
    let r = s.execute("exportpdf", &json!({ "layout": "Model", "stamp": false })).unwrap();
    let opts: Value = serde_json::from_slice(&cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(opts.get("stamp").is_none());
    assert!(s.execute("plot", &json!({ "layout": "Model", "stamp": 5 })).is_err());
    s.state_mut().unwrap().title = "Plan {paper} {layout}.dwg".into();
    s.execute("plot", &json!({ "layout": "Model", "device": "Office_T120", "stamp": "{drawing} | {paper}" })).unwrap();
    let stamp = JOBS.lock().unwrap().pop().unwrap().4["stamp"].as_str().unwrap().to_string();
    let sheet = cadcraft_doc::fill_stamp(&stamp, &[("layout", "Model"), ("paper", "A4"), ("scale", "1:1")], true);
    assert_eq!(sheet, "Plan {paper} {layout}.dwg | Letter");
}

/// PLOTTERMANAGER `refresh` asks the system for its printers again; they stay listed.
#[test]
fn plottermanager_refresh_lists_the_printers_again() {
    let _one = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    let r = s.execute("plottermanager", &json!({ "action": "refresh" })).unwrap();
    assert_eq!(r["printers"], true);
    let list = s.execute("plottermanager", &json!({ "action": "list" })).unwrap();
    assert!(list["devices"].as_array().unwrap().iter().any(|d| d["name"] == "Office_T120"));
}
