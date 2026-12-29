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
            DevicePaper { name: "Roll 24 in".into(), width: 609.6, height: 914.4, margins: [1.0, 2.0, 3.0, 4.0] },
            DevicePaper { name: "A4 (borderless)".into(), width: 210.0, height: 297.0, margins: [0.0; 4] },
            DevicePaper { name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] },
        ],
        system: true,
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
fn caller_margins_do_not_override_system_printer_margins() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    s.execute("pagesetup", &json!({"layout":"Layout1","device":"Office_T120","paper":"A4","landscape":false})).unwrap();
    let saved = [9.0; 4];
    s.doc_mut().unwrap().layouts.by_name_mut("Layout1").unwrap().page.margins_mm = saved;

    // Even with no paper override, an actual print uses the driver's printable area.
    let params = json!({"layout":"Layout1","device":"Office_T120","margins":[0,0,0,0]});
    s.execute("plot", &params).unwrap();
    let opts = JOBS.lock().unwrap().pop().unwrap().4;
    let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_io::PdfOptions::from_json(&opts)).unwrap();
    assert_eq!(page.margins_mm, [5.0; 4]);
    // Exporting without a media override is not a print: it still uses the saved sheet.
    let r = s.execute("exportpdf", &params).unwrap();
    let data = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    let opts: Value = serde_json::from_slice(&data).unwrap();
    let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_io::PdfOptions::from_json(&opts)).unwrap();
    assert_eq!(page.margins_mm, saved);

    // A paper explicitly chosen on the printer takes the driver's margins instead.
    let mut params = params;
    params["paper"] = json!("A4");
    s.execute("plot", &params).unwrap();
    let opts = JOBS.lock().unwrap().pop().unwrap().4;
    assert_eq!(opts["margins"], json!([5.0, 5.0, 5.0, 5.0]));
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

#[test]
fn system_printer_margins_follow_each_sheet_orientation() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    for (name, landscape) in [("Layout1", false), ("Layout2", true)] {
        s.execute("pagesetup", &json!({"layout":name,"device":"Office_T120","paper":"Roll 24 in","landscape":landscape})).unwrap();
    }
    let r =
        s.execute("exportpdf", &json!({"layouts":["Layout1","Layout2"],"device":"Office_T120","paper":"Roll 24 in","margins":[0,0,0,0]})).unwrap();
    let data = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    let opts: Value = serde_json::from_slice(&data).unwrap();
    let options = cadcraft_io::PdfOptions::from_json(&opts);
    for (name, expected) in [("Layout1", [1.0, 2.0, 3.0, 4.0]), ("Layout2", [4.0, 1.0, 2.0, 3.0])] {
        let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper(name.into()), &options).unwrap();
        assert_eq!(page.margins_mm, expected);
    }
    s.execute("plot", &json!({"layout":"Layout1","device":"Office_T120","landscape":true,"margins":[0,0,0,0]})).unwrap();
    let opts = JOBS.lock().unwrap().pop().unwrap().4;
    let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_io::PdfOptions::from_json(&opts)).unwrap();
    assert_eq!(page.margins_mm, [4.0, 1.0, 2.0, 3.0]);
}

#[test]
fn resolved_driver_page_matches_the_print_after_saved_margins_change() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = session();
    let dev = printers().pop().unwrap();
    s.execute("pagesetup", &json!({"layout":"Layout1","device":"Office_T120","paper":"Roll 24 in","landscape":true})).unwrap();
    let saved = &mut s.doc_mut().unwrap().layouts.by_name_mut("Layout1").unwrap().page;
    saved.paper = "Old roll name".into();
    saved.width_mm += 0.2;
    saved.margins_mm = [9.0; 4];

    let effective = cadcraft_engine::cmd::plotters::system_printer_page(&dev, saved).unwrap();
    assert_eq!(effective.paper, "Roll 24 in");
    assert_eq!(effective.margins_mm, [4.0, 1.0, 2.0, 3.0]);
    // The dialog names the resolved driver media, but a direct print need not name it.
    for paper in [Some(effective.paper.as_str()), None] {
        let mut params = json!({"layout":"Layout1","device":dev.name,"landscape":effective.landscape,"margins":[9,9,9,9]});
        if let Some(paper) = paper {
            params["paper"] = json!(paper);
        }
        s.execute("plot", &params).unwrap();
        let opts = JOBS.lock().unwrap().pop().unwrap().4;
        let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_io::PdfOptions::from_json(&opts)).unwrap();
        assert_eq!(
            (page.width_mm, page.height_mm, page.landscape, page.margins_mm),
            (effective.width_mm, effective.height_mm, effective.landscape, effective.margins_mm)
        );
    }
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.margins_mm, [9.0; 4]);
}
