//! Plotter configurations (issue #564): PLOTTERMANAGER keeps user devices in the host's folder,
//! PAGESETUP takes a device and its papers with their printable areas, and PLOT hands the
//! plotter the device's output, paper and margins.

use cadcraft_doc::{Drawing, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_decode, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, set_plotter_store};
use cadcraft_engine::snap::tracking::CursorQuery;
use cadcraft_engine::{Input, geom::Vec2};
use serde_json::{Value, json};

/// The plot hook echoes the options it gets.
fn echo_plot(_: &Drawing, _: &Space, opts: &Value) -> Result<Vec<u8>, String> {
    Ok(opts.to_string().into_bytes())
}

/// A session with in-memory plotters and I/O hooks, holding one line so layouts have content.
fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Err("no writer in this test".into()), plot: Some(echo_plot) });
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s
}

/// The device names the PLOTTERMANAGER report lists, in the order it lists them.
fn names(s: &mut Session) -> Vec<String> {
    let r = s.execute("plottermanager", &json!({})).unwrap();
    r["devices"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect()
}

/// The options the plot hook got.
fn plotted(r: Value) -> Value {
    let bytes = base64_decode(r["data"].as_str().unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
/// PLOTTERMANAGER creates, edits, saves, loads and deletes user devices; built-ins are fixed,
/// duplicate names and papers with margins larger than the page are refused.
fn manage_devices() {
    let mut s = session();
    let n = names(&mut s);
    assert_eq!(n[..4], ["CADCraft PDF", "CADCraft PNG", "CADCraft JPEG", "CADCraft SVG"], "built-in devices first");
    let pdf = s.execute("plottermanager", &json!({"action": "get", "name": "cadcraft pdf"})).unwrap();
    assert!(pdf["builtin"].as_bool().unwrap());
    let papers = pdf["papers"].as_array().unwrap();
    assert!(papers.iter().any(|p| p["name"] == "ISO B1 (707.00 x 1000.00 MM)"));
    let a4 = papers.iter().find(|p| p["name"] == "ISO A4 (210.00 x 297.00 MM)").unwrap();
    assert_eq!(a4["margins"], json!([5.0, 5.0, 5.0, 5.0]));
    let letter = papers.iter().find(|p| p["name"] == "ANSI A (8.50 x 11.00 Inches)").unwrap();
    assert_eq!(letter["margins"], json!([6.35, 6.35, 6.35, 6.35]));

    // A user device: a PNG copy with its own borderless paper.
    s.execute("plottermanager", &json!({"action": "new", "name": "Office Raster", "output": "png", "resolution": 150})).unwrap();
    let paper = json!({"name": "A3 borderless", "width": 420, "height": 297, "margins": [0, 0, 0, 0]});
    let r = s.execute("plottermanager", &json!({"action": "set", "name": "office raster", "paper": paper, "defaultPaper": "A3 borderless"})).unwrap();
    assert_eq!(r["defaultPaper"], "A3 borderless");
    assert_eq!(r["resolution"], 150);
    assert!(names(&mut s).contains(&"Office Raster".to_string()));
    assert!(s.execute("plottermanager", &json!({"action": "new", "name": "OFFICE RASTER"})).is_err(), "duplicate");
    assert!(s.execute("plottermanager", &json!({"action": "set", "name": "CADCraft PDF", "resolution": 100})).is_err(), "built-ins are fixed");
    assert!(s.execute("plottermanager", &json!({"action": "delete", "name": "CADCraft SVG"})).is_err());
    let bad_margins = json!({"name": "x", "width": 100, "height": 100, "margins": [60, 0, 60, 0]});
    assert!(s.execute("plottermanager", &json!({"action": "set", "name": "Office Raster", "paper": bad_margins})).is_err());

    // Save as text, load under another name, delete.
    let text = s.execute("plottermanager", &json!({"action": "save", "name": "Office Raster"})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.contains("\"cadcraftPlotter\": 1"), "{text}");
    s.execute("plottermanager", &json!({"action": "load", "text": text, "name": "Office Copy"})).unwrap();
    let copy = s.execute("plottermanager", &json!({"action": "get", "name": "Office Copy"})).unwrap();
    assert_eq!(copy["output"], "png");
    assert!(s.execute("plottermanager", &json!({"action": "load", "text": "{}"})).is_err());
    s.execute("plottermanager", &json!({"action": "delete", "name": "office copy"})).unwrap();
    assert!(!names(&mut s).contains(&"Office Copy".to_string()));
    assert!(s.execute("plottermanager", &json!({"action": "nope"})).is_err());
}

#[test]
/// PAGESETUP copies the device's papers and margins into the layout's page, keeps a paper the new
/// device also has, and falls back to the device default when it does not.
fn page_setup_takes_a_device_and_its_papers() {
    let mut s = session();
    s.execute("plottermanager", &json!({"action": "new", "name": "Plan Printer", "output": "pdf"})).unwrap();
    let paper = json!({"name": "Strip", "width": 200, "height": 600, "margins": [10, 20, 10, 20]});
    s.execute("plottermanager", &json!({"action": "set", "name": "Plan Printer", "paper": paper})).unwrap();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "device": "plan printer", "paper": "strip", "landscape": false})).unwrap();
    assert_eq!(r["page"]["device"], "Plan Printer");
    assert_eq!(r["page"]["paper"], "Strip");
    let page = &s.doc().unwrap().layout("Layout1").unwrap().page;
    assert_eq!((page.width_mm, page.height_mm, page.margins_mm), (200.0, 600.0, [10.0, 20.0, 10.0, 20.0]));
    // The printable area shown in the layout follows the device paper.
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    let mm = |v: f64| v * sheet.unit_mm;
    let got = [mm(sheet.printable.min.x), mm(sheet.printable.min.y), mm(sheet.printable.max.x), mm(sheet.printable.max.y)];
    assert!(got.iter().zip([10.0, 20.0, 190.0, 580.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}");

    // Switching to a built-in device keeps a paper it has, else takes its default (A4).
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "CADCraft PDF"})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.paper.as_str(), page.margins_mm), ("ISO A4 (210.00 x 297.00 MM)", [5.0; 4]));
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3"})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.width_mm, page.height_mm), (297.0, 420.0));

    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "device": "Nope"})).is_err());
    assert!(
        s.execute("pagesetup", &json!({"layout": "Layout1", "device": "Plan Printer", "paper": "Tabloid Extra"})).is_err(),
        "not a paper of the device"
    );
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "None", "paper": "Letter"})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.device.as_str(), page.paper.as_str()), ("None", "ANSI A (8.50 x 11.00 Inches)"));
    let report = s.execute("pagesetup", &Value::Null).unwrap();
    assert!(report["devices"].as_array().unwrap().iter().any(|d| d == "Plan Printer"));
}

#[test]
/// A paper stored portrait keeps its printable area when the page names it landscape: the margins
/// turn back to the axes the user gave, and PLOT hands them on that way (#1266).
fn a_landscape_page_gets_the_papers_margins_back() {
    let mut s = session();
    s.execute("plottermanager", &json!({"action": "new", "name": "Landscape Banner Printer", "output": "pdf"})).unwrap();
    let paper = json!({"name": "Banner", "width": 400, "height": 200, "margins": [150, 0, 150, 0]});
    s.execute("plottermanager", &json!({"action": "set", "name": "Landscape Banner Printer", "paper": paper})).unwrap();
    // Stored portrait, 200 x 400, the side margins on the long axis.
    let stored = |s: &mut Session| {
        let r = s.execute("plottermanager", &json!({"action": "get", "name": "Landscape Banner Printer"})).unwrap();
        r["papers"].as_array().unwrap().iter().find(|p| p["name"] == "Banner").cloned().unwrap()
    };
    let p = stored(&mut s);
    assert_eq!((p["width"].as_f64(), p["height"].as_f64()), (Some(200.0), Some(400.0)));
    assert_eq!(p["margins"], json!([0.0, 150.0, 0.0, 150.0]));

    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "Landscape Banner Printer", "paper": "Banner", "landscape": true})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.width_mm, page.height_mm, page.margins_mm), (200.0, 400.0, [150.0, 0.0, 150.0, 0.0]));
    // The 400 x 200 sheet's printable area is 100 x 200 mm, not the whole sheet.
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    let mm = |v: f64| v * sheet.unit_mm;
    assert_eq!((mm(sheet.size.x), mm(sheet.size.y)), (400.0, 200.0));
    assert_eq!((mm(sheet.printable.min.x), mm(sheet.printable.min.y)), (150.0, 0.0));
    assert_eq!((mm(sheet.printable.max.x), mm(sheet.printable.max.y)), (250.0, 200.0));

    // PLOT hands the margins on in the sheet's orientation.
    let o = plotted(s.execute("plot", &json!({"layout": "Layout1", "paper": "Banner"})).unwrap());
    assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(200.0), Some(400.0)));
    assert_eq!(o["margins"], json!([150.0, 0.0, 150.0, 0.0]));

    // Naming the paper landscape again at a new size keeps the margins' axes as well.
    s.execute(
        "plottermanager",
        &json!({"action": "set", "name": "Landscape Banner Printer", "paper": {"name": "Banner", "width": 500, "height": 200}}),
    )
    .unwrap();
    let p = stored(&mut s);
    assert_eq!((p["width"].as_f64(), p["height"].as_f64()), (Some(200.0), Some(500.0)));
    assert_eq!(p["margins"], json!([0.0, 150.0, 0.0, 150.0]), "the margins keep the short sides");
}

#[test]
/// A page set up on a landscape device paper keeps its printable area when a later PAGESETUP only
/// changes the orientation: no paper is copied, so the retained margins turn to the new sheet
/// instead of being saved against the wrong axes (#1266).
fn an_orientation_only_pagesetup_turns_the_retained_margins() {
    let mut s = session();
    s.execute("plottermanager", &json!({"action": "new", "name": "Turning Banner Printer", "output": "pdf"})).unwrap();
    let paper = json!({"name": "Banner", "width": 400, "height": 200, "margins": [150, 0, 150, 0]});
    s.execute("plottermanager", &json!({"action": "set", "name": "Turning Banner Printer", "paper": paper})).unwrap();
    // The landscape page carries the margins on its 400 mm sides: 150 mm left and right.
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "Turning Banner Printer", "paper": "Banner", "landscape": true})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.width_mm, page.height_mm, page.margins_mm), (200.0, 400.0, [150.0, 0.0, 150.0, 0.0]));

    // A second command changes only the orientation. The paper is not copied and no margins are
    // given, so the retained margins turn to the 200 x 400 portrait sheet: 150 mm top and bottom,
    // leaving the same 100 x 200 mm printable area rather than falling back to the whole sheet.
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": false})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.paper.as_str(), page.margins_mm), ("Banner", [0.0, 150.0, 0.0, 150.0]));
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    let mm = |v: f64| v * sheet.unit_mm;
    assert_eq!((mm(sheet.size.x), mm(sheet.size.y)), (200.0, 400.0));
    assert_eq!((mm(sheet.printable.min.x), mm(sheet.printable.min.y)), (0.0, 150.0));
    assert_eq!((mm(sheet.printable.max.x), mm(sheet.printable.max.y)), (200.0, 250.0));
}

#[test]
/// Asymmetric retained margins turn with an orientation-only PAGESETUP in the direction the page
/// turns — a portrait page turning landscape re-measures them on the landscape axes, and turning
/// back restores the stored margins — so the printable area does not depend on how the
/// orientation was reached (#1266).
fn an_orientation_turn_turns_asymmetric_margins_the_way_the_page_turns() {
    let mut s = session();
    // A page setup's default orientation is landscape, so the page is named portrait first.
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "landscape": false, "margins": [10, 20, 30, 80]})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.width_mm, page.height_mm, page.margins_mm), (210.0, 297.0, [10.0, 20.0, 30.0, 80.0]));

    // Portrait to landscape: the margins turn the way `set_paper` turns a device paper's, so the
    // 10 mm left margin becomes the landscape sheet's 80 mm top margin and the printable area is
    // the same rectangle on the turned sheet.
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": true})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!(page.margins_mm, [80.0, 10.0, 20.0, 30.0], "the margins turn to the landscape axes");

    // Landscape back to portrait restores the margins the page was set up with.
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": false})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!(page.margins_mm, [10.0, 20.0, 30.0, 80.0], "the round trip keeps the margins");

    // A landscape page turns the other way when it goes portrait: the margins are re-measured on
    // the portrait sheet's axes, and turning back gives them the landscape reading again.
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": true, "margins": [1, 2, 3, 4]})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": false})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!(page.margins_mm, [2.0, 3.0, 4.0, 1.0], "the landscape margins turn back to the portrait axes");
    s.execute("pagesetup", &json!({"layout": "Layout1", "landscape": true})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!(page.margins_mm, [1.0, 2.0, 3.0, 4.0], "the second turn restores the landscape margins");
}

#[test]
/// PLOT and EXPORTPDF hand the hook the device's output, resolution, paper and margins, and a
/// layout plots with its own page setup; unknown devices and papers are refused.
fn plot_uses_the_device() {
    let mut s = session();
    s.execute("plottermanager", &json!({"action": "new", "name": "Sketch PNG", "output": "png", "resolution": 96})).unwrap();
    let o = plotted(s.execute("plot", &json!({"layout": "Model", "device": "Sketch PNG", "paper": "A3"})).unwrap());
    assert_eq!(o["output"], "png");
    assert_eq!(o["resolution"], 96);
    assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(297.0), Some(420.0)));
    assert_eq!(o["margins"], json!([5.0, 5.0, 5.0, 5.0]));
    assert_eq!(o["landscape"], true, "the device's default orientation");
    assert!(o.get("paper").is_none() && o.get("device").is_none());
    // EXPORTPDF always writes PDF.
    let o = plotted(s.execute("exportpdf", &json!({"layout": "Model", "device": "Sketch PNG"})).unwrap());
    assert_eq!(o["output"], "pdf");
    // ... also without a device, whatever `output` the call carries.
    for asked in ["jpg", "png", "svg"] {
        let o = plotted(s.execute("exportpdf", &json!({"layout": "Model", "output": asked})).unwrap());
        assert_eq!(o["output"], "pdf", "output {asked}");
    }
    // A layout plots with its page setup's device and paper.
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "Sketch PNG", "paper": "A4"})).unwrap();
    let o = plotted(s.execute("plot", &json!({"layout": "Layout1"})).unwrap());
    assert_eq!(o["output"], "png");
    assert!(o.get("width").is_none(), "the page setup already holds the paper");
    // No device: options pass through unchanged.
    let o = plotted(s.execute("plot", &json!({"layout": "Model", "paper": "A4"})).unwrap());
    assert!(o.get("output").is_none());
    assert!(s.execute("plot", &json!({"layout": "Model", "device": "Nope"})).is_err());
    assert!(s.execute("plot", &json!({"layout": "Model", "device": "Sketch PNG", "paper": "Nope"})).is_err());
}

#[test]
fn a_named_virtual_paper_preserves_explicit_margins() {
    let mut s = session();
    let margins = json!([10.0, 15.0, 20.0, 25.0]);
    let opts = json!({"layout": "Layout1", "device": "CADCraft PDF", "paper": "A3", "landscape": true, "margins": margins});
    let o = plotted(s.execute("plot", &opts).unwrap());
    assert_eq!(o["margins"], margins, "explicit margins are already in the oriented sheet's axes");
    assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(297.0), Some(420.0)));
    let mut bad = opts.clone();
    bad["margins"] = json!([0, 200, 0, 100]);
    assert!(s.execute("plot", &bad).is_err(), "no printable height");
    s.execute("pagesetup", &opts).unwrap();
    let saved = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!(json!(saved.margins_mm), margins);
    assert!(s.execute("pagesetup", &bad).is_err());
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page, saved, "an invalid margin edit leaves the page alone");
}

#[test]
fn paper_change_rejects_retained_margins_that_do_not_fit() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout":"Layout1","device":"None","paper":"A3","landscape":false,"margins":[150,0,100,0]})).unwrap();
    let before = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    for change in [json!({"layout":"Layout1","paper":"A4"}), json!({"layout":"Layout1","width":200,"height":300})] {
        let err = s.execute("pagesetup", &change).unwrap_err();
        assert!(err.to_string().contains("printable area"));
        assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page, before);
    }
    s.execute("pagesetup", &json!({"layout":"Layout1","paper":"A4","margins":[10,10,10,10]})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.margins_mm, [10.0; 4]);
}

#[test]
fn multi_sheet_margins_respect_each_saved_orientation() {
    let mut s = session();
    for name in ["Layout1", "Layout2"] {
        s.execute("pagesetup", &json!({"layout":name,"device":"None","paper":"A4","landscape":false,"margins":[10,10,10,10]})).unwrap();
    }
    // The device defaults to landscape, but both saved sheets are portrait.
    // These margins only fit the portrait height of 297 mm.
    let mut params = json!({"layouts":["Layout1","Layout2"],"device":"CADCraft PDF","paper":"A4","margins":[0,110,0,110]});
    let opts = plotted(s.execute("plot", &params).unwrap());
    assert!(opts.get("landscape").is_none());
    let d = s.doc().unwrap();
    let options = cadcraft_io::PdfOptions::from_json(&opts);
    for name in ["Layout1", "Layout2"] {
        let page = cadcraft_io::pdf::page_for(d, &Space::Paper(name.into()), &options).unwrap();
        assert!(!page.landscape);
        assert_eq!(page.margins_mm, [0.0, 110.0, 0.0, 110.0]);
    }
    assert!(cadcraft_io::plotter::plot(d, &Space::Model, &opts).unwrap().starts_with(b"%PDF"));
    // An explicitly requested landscape orientation applies to every sheet.
    params["landscape"] = json!(true);
    assert!(s.execute("plot", &params).is_err());

    // Including Model keeps the device's orientation for it, but not for the layouts.
    params["layouts"] = json!(["Model", "Layout1", "Layout2"]);
    params["landscape"] = Value::Null;
    params["margins"] = json!([10, 15, 20, 25]);
    let opts = plotted(s.execute("plot", &params).unwrap());
    let d = s.doc().unwrap();
    let options = cadcraft_io::PdfOptions::from_json(&opts);
    assert!(cadcraft_io::pdf::page_for(d, &Space::Model, &options).unwrap().landscape);
    assert!(!cadcraft_io::pdf::page_for(d, &Space::Paper("Layout1".into()), &options).unwrap().landscape);
    assert!(cadcraft_io::plotter::plot(d, &Space::Model, &opts).unwrap().starts_with(b"%PDF"));
}

#[test]
fn explicit_margins_override_selected_layouts_but_device_defaults_do_not() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout":"Layout1","device":"None","paper":"A4","landscape":false,"margins":[10,15,20,25]})).unwrap();
    let space = Space::Paper("Layout1".into());
    let saved = s.doc().unwrap().layout("Layout1").unwrap().page.margins_mm;
    let mut params = json!({"layouts":["Layout1"],"device":"CADCraft PDF","paper":"A3"});
    let defaults = plotted(s.execute("plot", &params).unwrap());
    let d = s.doc().unwrap();
    assert_eq!(cadcraft_io::pdf::page_for(d, &space, &cadcraft_io::PdfOptions::from_json(&defaults)).unwrap().margins_mm, saved);
    params["margins"] = json!([30, 20, 10, 5]);
    let opts = plotted(s.execute("plot", &params).unwrap());
    let d = s.doc().unwrap();
    assert_eq!(cadcraft_io::pdf::page_for(d, &space, &cadcraft_io::PdfOptions::from_json(&opts)).unwrap().margins_mm, [30.0, 20.0, 10.0, 5.0]);
    assert!(cadcraft_io::plotter::plot(d, &Space::Model, &opts).unwrap().starts_with(b"%PDF"));
    // No device: the renderer resolves the named size itself and checks explicit margins on
    // the sheet actually selected, not the Model tab the command happens to run from.
    let bad = json!({"layouts":["Layout1"],"device":"None","paper":"A4","landscape":false,"margins":[100,0,111,0]});
    let opts = plotted(s.execute("plot", &bad).unwrap());
    let err = cadcraft_io::plotter::plot(s.doc().unwrap(), &Space::Model, &opts).unwrap_err();
    assert!(err.to_string().contains("printable area"));
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.margins_mm, saved);
    // A no-device plot cannot silently discard malformed explicit margins.
    assert!(s.execute("plot", &json!({"layout":"Layout1","device":"None","margins":[1001,0,0,0]})).is_err());
}

#[test]
fn a_virtual_devices_implicit_paper_does_not_resize_saved_layouts() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout":"Layout1","device":"None","paper":"A3","landscape":false,"margins":[150,0,100,0]})).unwrap();
    let saved = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    let model_opts = plotted(s.execute("plot", &json!({"layout":"Model","device":"CADCraft PDF"})).unwrap());
    let model = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Model, &cadcraft_io::PdfOptions::from_json(&model_opts)).unwrap();
    assert!(!cadcraft_render::paper::retained_margins_fit(saved.margins_mm, model.width_mm, model.height_mm, saved.landscape));

    for layouts in [json!(["Layout1", "Layout2"]), json!(["Model", "Layout1"]), json!("all")] {
        let params = json!({"layouts":layouts,"device":"CADCraft PDF"});
        let opts = plotted(s.execute("plot", &params).unwrap());
        let d = s.doc().unwrap();
        let options = cadcraft_io::PdfOptions::from_json(&opts);
        let page = cadcraft_io::pdf::page_for(d, &Space::Paper("Layout1".into()), &options).unwrap();
        assert_eq!(
            (page.width_mm, page.height_mm, page.landscape, page.margins_mm),
            (saved.width_mm, saved.height_mm, saved.landscape, saved.margins_mm)
        );
        if layouts != json!(["Layout1", "Layout2"]) {
            let page = cadcraft_io::pdf::page_for(d, &Space::Model, &options).unwrap();
            assert_eq!(
                (page.width_mm, page.height_mm, page.landscape, page.margins_mm),
                (model.width_mm, model.height_mm, model.landscape, model.margins_mm)
            );
        }
        assert!(cadcraft_io::plotter::plot(d, &Space::Model, &opts).unwrap().starts_with(b"%PDF"));
    }

    // Explicit margins can still override the saved printable bounds without resizing the layout.
    let opts = plotted(s.execute("plot", &json!({"layouts":["Model","Layout1"],"device":"CADCraft PDF","margins":[10,20,30,40]})).unwrap());
    let page = cadcraft_io::pdf::page_for(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_io::PdfOptions::from_json(&opts)).unwrap();
    assert_eq!((page.width_mm, page.height_mm, page.margins_mm), (saved.width_mm, saved.height_mm, [10.0, 20.0, 30.0, 40.0]));

    // An explicit paper override still applies to all selected sheets.
    let opts = plotted(s.execute("plot", &json!({"layouts":["Model","Layout1"],"device":"CADCraft PDF","paper":"A4"})).unwrap());
    assert!(cadcraft_io::plotter::plot(s.doc().unwrap(), &Space::Model, &opts).is_err());
}

#[test]
/// The typed -PLOTTERMANAGER prompt machine creates a device, adds a paper to it and deletes it.
fn typed_plotter_manager() {
    let mut s = session();
    for line in ["-plottermanager", "New", "Typed Plotter", "Svg"] {
        s.cmdline(line).unwrap();
    }
    let d = s.execute("plottermanager", &json!({"action": "get", "name": "Typed Plotter"})).unwrap();
    assert_eq!(d["output"], "svg");
    for line in ["-plottermanager", "Paper", "Typed Plotter", "Card", "100,150"] {
        s.cmdline(line).unwrap();
    }
    let d = s.execute("plottermanager", &json!({"action": "get", "name": "Typed Plotter"})).unwrap();
    assert!(d["papers"].as_array().unwrap().iter().any(|p| p["name"] == "Card" && p["width"] == 100.0));
    for line in ["-plottermanager", "Delete", "Typed Plotter"] {
        s.cmdline(line).unwrap();
    }
    assert!(!names(&mut s).contains(&"Typed Plotter".to_string()));
}

#[test]
/// Hostile names and values (empty or path-like names, unknown output, huge resolution, negative
/// or enormous paper sizes, oversized loads) are refused instead of panicking.
fn hostile_names_and_values_are_refused() {
    let mut s = session();
    let r = s.execute("plottermanager", &json!({"action": "new", "name": "../../etc/passwd"})).unwrap();
    assert_eq!(r["name"], "../../etc/passwd", "the name is kept; only the file name is cleaned");
    for p in [
        json!({"action": "new", "name": ""}),
        json!({"action": "new", "name": "x", "output": "dwf"}),
        json!({"action": "new", "name": "y", "resolution": 1e12}),
        json!({"action": "set", "name": "../../etc/passwd", "paper": {"name": "p", "width": f64::MAX, "height": 1}}),
        json!({"action": "set", "name": "../../etc/passwd", "paper": {"name": "p", "width": -1, "height": 1}}),
        json!({"action": "set", "name": "../../etc/passwd", "removePaper": "nope"}),
        json!({"action": "load", "text": "x".repeat(2 << 20)}),
        json!({"action": "get"}),
    ] {
        assert!(s.execute("plottermanager", &p).is_err(), "{p}");
    }
}

#[test]
/// PLOTWINDOW keeps both picked corners for the plot dialog, previews the rubber-band rectangle
/// after the first pick, and refuses a window with no area (JSON form included).
fn plotwindow_keeps_the_picked_window_for_the_plot_dialog() {
    let mut s = Session::new();
    // Typed: two corners, with the window's rectangle following the cursor after the first.
    s.cmdline("plotwindow").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify first corner");
    s.cmdline("10,20").unwrap();
    assert_eq!(s.preview(cadcraft_engine::geom::Vec2::new(40.0, 5.0)).len(), 4, "the rubber-band rectangle");
    s.cmdline("40,5").unwrap();
    assert!(s.running.is_none());
    let ([lo, hi], _) = s.plot_window.expect("the picked window");
    assert_eq!((lo.x, lo.y, hi.x, hi.y), (10.0, 5.0, 40.0, 20.0));
    // JSON, and a window without area is refused.
    let r = s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [3, 4]})).unwrap();
    assert_eq!(r["window"], json!([[0.0, 0.0], [3.0, 4.0]]));
    assert!(s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [3, 0]})).is_err());
}

/// Snap `raw` at the current prompt the way the canvas does, so a test sees the pick ORTHO and
/// object snap would really produce.
fn hover(s: &mut Session, raw: Vec2) -> Vec2 {
    let p = s.current_prompt().expect("a prompt");
    let q = CursorQuery { base: p.base, deferred: p.deferred, corner: p.corner, aperture: 1e-6, tol: 1e-6, now: 0.0, shift: false };
    s.snap_cursor(raw, &q).point
}

#[test]
/// Regression (#1641): with ORTHO on, PLOTWINDOW's opposite corner stays where the cursor is so
/// the window keeps both extents, while an ordinary point prompt still follows ortho.
fn plotwindow_picks_both_corners_with_ortho_on() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "OSMODE", "value": 0})).unwrap();
    s.execute("setvar", &json!({"name": "ORTHOMODE", "value": 1})).unwrap();
    s.cmdline("plotwindow").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify first corner");
    let a = hover(&mut s, Vec2::new(10.0, 20.0));
    s.input(Input::Point(a)).unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify opposite corner");
    let c = hover(&mut s, Vec2::new(40.0, 5.0));
    assert!(c.near(Vec2::new(40.0, 5.0), 1e-9), "the opposite corner is where the cursor is: {c:?}");
    s.input(Input::Point(c)).unwrap();
    assert!(s.running.is_none());
    let ([lo, hi], _) = s.plot_window.expect("the picked window");
    assert_eq!((lo.x, lo.y, hi.x, hi.y), (10.0, 5.0, 40.0, 20.0), "the window has both extents");

    // An ordinary point prompt still follows ortho: a line's next point stays on its axis.
    s.cmdline("line 0,0").unwrap();
    let c = hover(&mut s, Vec2::new(10.0, 4.0));
    assert!(c.near(Vec2::new(10.0, 0.0), 1e-9), "ortho keeps the line horizontal: {c:?}");
}

#[test]
fn paper_margins_are_checked_against_their_own_axis() {
    let mut s = session();
    s.execute("plottermanager", &json!({"action": "new", "name": "Margin Banner Printer", "output": "png"})).unwrap();
    let paper = |margins: Value| json!({"action": "set", "name": "Margin Banner Printer", "paper": {"name": "Banner", "width": 400, "height": 200, "margins": margins}});
    // 250 mm of bottom + top margin leaves no printable height on a 200 mm paper.
    assert!(s.execute("plottermanager", &paper(json!([0, 250, 0, 0]))).is_err());
    // 300 mm of left + right margin still leaves 100 mm of printable width on a 400 mm paper.
    assert!(s.execute("plottermanager", &paper(json!([150, 0, 150, 0]))).is_ok());
    // The paper is stored portrait and the margins turn with it: the 100 x 200 printable area
    // of the requested sheet stays 200 x 100 on the stored 200 x 400 one.
    let stored = s.execute("plottermanager", &json!({"action": "get", "name": "Margin Banner Printer"})).unwrap();
    let banner = stored["papers"].as_array().unwrap().iter().find(|p| p["name"] == "Banner").unwrap().clone();
    assert_eq!((banner["width"].as_f64().unwrap(), banner["height"].as_f64().unwrap()), (200.0, 400.0));
    assert_eq!(banner["margins"], json!([0.0, 150.0, 0.0, 150.0]));
    // Setting the same sheet again without margins keeps them: the stored margins belong to the
    // portrait sheet and turn back before the per-axis check.
    s.execute("plottermanager", &json!({"action": "set", "name": "Margin Banner Printer", "paper": {"name": "Banner", "width": 400, "height": 200}}))
        .unwrap();
    let stored = s.execute("plottermanager", &json!({"action": "get", "name": "Margin Banner Printer"})).unwrap();
    let banner = stored["papers"].as_array().unwrap().iter().find(|p| p["name"] == "Banner").unwrap().clone();
    assert_eq!(banner["margins"], json!([0.0, 150.0, 0.0, 150.0]));
}

#[test]
/// #3401: in a turned view (PLAN to a rotated UCS, DVIEW TWist) the plot window is square to the
/// screen. PLOTWINDOW's rubber band runs along the view, and PLOT gets the window in the view's
/// frame with the twist, so the sheet shows the drawing as the view does.
fn a_plot_window_in_a_turned_view_is_square_to_the_screen() {
    let mut s = session();
    let t = 30f64.to_radians();
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 30})).unwrap();
    // The corners seen on screen at (10, 20) and (40, 5), picked in the drawing.
    let (a, b) = (Vec2::new(10.0, 20.0).rotate(-t), Vec2::new(40.0, 5.0).rotate(-t));
    s.cmdline("plotwindow").unwrap();
    s.input(Input::Point(a)).unwrap();
    let band = s.preview(b);
    assert_eq!(band.len(), 4, "the rubber-band rectangle");
    for e in &band {
        let cadcraft_doc::EntityKind::Line(l) = &e.kind else { panic!("{:?}", e.kind) };
        let side = (l.b.xy() - l.a.xy()).rotate(t);
        assert!(side.x.abs() < 1e-9 || side.y.abs() < 1e-9, "a side square to the screen: {side:?}");
    }
    s.input(Input::Point(b)).unwrap();
    let ([p, q], twist) = s.plot_window.expect("the picked window");
    assert!((twist - t).abs() < 1e-12, "the pick keeps its view's twist");
    // A caller that sends no `twist` (a script, an MCP client) gets its corners as given, as on
    // main: the view's twist is not read in.
    let o = plotted(s.execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[10, 5], [40, 20]]})).unwrap());
    assert!(o.get("twist").is_none(), "{o}");
    assert_eq!(o["window"], json!([[10.0, 5.0], [40.0, 20.0]]));
    // The pick's twist, as the Plot dialog and -PLOT send it.
    let r = s
        .execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[p.x, p.y], [q.x, q.y]], "twist": twist.to_degrees()}))
        .unwrap();
    let o = plotted(r);
    assert!((o["twist"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{o}");
    let w: Vec<f64> = o["window"].as_array().unwrap().iter().flat_map(|c| c.as_array().unwrap().iter().map(|v| v.as_f64().unwrap())).collect();
    for (got, want) in w.iter().zip([10.0, 5.0, 40.0, 20.0]) {
        assert!((got - want).abs() < 1e-9, "the window as the view shows it: {w:?}");
    }
    // The window keeps the twist it was picked in after the view turns back.
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 0})).unwrap();
    let o = plotted(s.execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[p.x, p.y], [q.x, q.y]], "twist": 30})).unwrap());
    assert!((o["twist"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{o}");
    let w2: Vec<f64> = o["window"].as_array().unwrap().iter().flat_map(|c| c.as_array().unwrap().iter().map(|v| v.as_f64().unwrap())).collect();
    assert_eq!(w2, w, "the same window as the pick's view shows it");
    // The two sent without `plotArea` are the same window plot; a layout still plots its sheet.
    let bare = |layout: &str| json!({"layout": layout, "window": [[p.x, p.y], [q.x, q.y]], "twist": 30});
    let o2 = plotted(s.execute("plot", &bare("Model")).unwrap());
    assert_eq!((&o2["window"], &o2["twist"]), (&o["window"], &o["twist"]), "`plotArea` left out");
    let o2 = plotted(s.execute("plot", &bare("Layout1")).unwrap());
    assert!(o2.get("twist").is_none(), "{o2}");
    // They are Model's among several sheets too, whatever tab is showing.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    for sheets in [json!(["Model"]), json!(["Layout1", "Model"])] {
        let o2 = plotted(s.execute("plot", &json!({"layouts": sheets, "window": [[p.x, p.y], [q.x, q.y]], "twist": 30})).unwrap());
        assert_eq!((&o2["window"], &o2["twist"]), (&o["window"], &o["twist"]), "{sheets}");
    }
    assert!(s.execute("plot", &json!({"layouts": ["Model"], "plotArea": "layout"})).is_ok(), "without a `twist`, as before");
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    // A null `twist` alone does not make it one.
    let o2 = plotted(s.execute("plot", &json!({"layout": "Model", "window": [[0, 0], [10, 10]], "twist": null})).unwrap());
    assert!(o2.get("twist").is_none(), "{o2}");
    // A pick with no area on screen is refused, as the plot would refuse it: at 90° two points
    // level in the drawing stand one above the other on screen.
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 90})).unwrap();
    assert!(s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [10, 0]})).is_err());
    assert!(s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [20_000_000, 0]})).is_err(), "far from the origin too");
    // A level pick at an angle whose degree round trip moves by an ulp is refused too.
    let t2 = 269.5f64.to_radians();
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 269.5})).unwrap();
    let (p1, p2) = (Vec2::new(-16_777_216.0, 0.0).rotate(-t2), Vec2::new(16_777_216.0, 0.0).rotate(-t2));
    assert!(s.execute("plotwindow", &json!({"p1": [p1.x, p1.y], "p2": [p2.x, p2.y]})).is_err(), "a line on screen at 269.5°");
    // An unturned window keeps the plain check, however far from the origin.
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 0})).unwrap();
    assert!(s.execute("plotwindow", &json!({"p1": [1e12, 0], "p2": [1e12 + 1.0, 1]})).is_ok());
    // A window's `twist` must be a number.
    assert!(s.execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[0, 0], [10, 10]], "twist": "30"})).is_err());
    // Whole turns are no turn: a level segment is still no area after two of them.
    assert!(s.execute("plot", &json!({"layout": "Model", "plotArea": "window", "window": [[-2e7, 0], [2e7, 0]], "twist": 720})).is_err());
    // A caller's `twist` turns only a window plot.
    let o = plotted(s.execute("plot", &json!({"layout": "Model", "plotArea": "extents", "twist": 30})).unwrap());
    assert!(o.get("twist").is_none(), "{o}");
}

#[test]
/// #3401: inside an active layout viewport the screen shows that viewport's turn, not the Model
/// tab's, so a window picked there keeps the viewport's twist.
fn a_plot_window_picked_in_a_turned_viewport_keeps_its_twist() {
    let mut s = session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    s.execute("mspace", &json!({ "handle": r["viewports"][0] })).unwrap();
    s.execute("dview", &json!({ "twist": 30 })).unwrap();
    let r = s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap();
    assert!((r["twist"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{r}");
    let (_, twist) = s.plot_window.expect("the picked window");
    assert!((twist.to_degrees() - 30.0).abs() < 1e-9);
    // The Plot dialog's default window takes the Model tab's twist, as a plot of Model does: not
    // the viewport's, nor the layout sheet's.
    assert_eq!(cadcraft_engine::cmd::plotters::view_twist(&s), 0.0);
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 20})).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    assert!((cadcraft_engine::cmd::plotters::view_twist(&s).to_degrees() - 20.0).abs() < 1e-9);
    // A window picked on the sheet itself is square to the sheet on screen, not to the turned
    // Model tab: an upright pick there keeps its area and takes no twist.
    let r = s.execute("plotwindow", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap();
    assert!(r["twist"].as_f64().is_some_and(|t| t.abs() < 1e-9), "{r}");
    s.cmdline("plotwindow").unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    let band = s.preview(Vec2::new(10.0, 10.0));
    assert_eq!(band.len(), 4, "the rubber-band rectangle");
    for e in &band {
        let cadcraft_doc::EntityKind::Line(l) = &e.kind else { panic!("{:?}", e.kind) };
        let side = l.b.xy() - l.a.xy();
        assert!(side.x.abs() < 1e-9 || side.y.abs() < 1e-9, "a side square to the sheet: {side:?}");
    }
    s.input(Input::Cancel).unwrap();
}

/// A sheet of the user's own size (#4080) is no paper of any device: choosing a device that
/// writes a file, or choosing the same device again, keeps its size, orientation and margins,
/// while a paper named in the same call still wins.
#[test]
fn a_custom_sheet_survives_a_change_of_device() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout": "Layout1", "width": 594, "height": 5000, "landscape": false, "margins": [1, 2, 3, 4]})).unwrap();
    let before = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    for device in ["CADCraft PDF", "CADCraft PDF", "CADCraft PNG"] {
        s.execute("pagesetup", &json!({"layout": "Layout1", "device": device})).unwrap();
        let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
        assert_eq!(page.device, device);
        assert_eq!(
            (&page.paper, page.width_mm, page.height_mm, page.landscape, page.margins_mm),
            (&before.paper, before.width_mm, before.height_mm, before.landscape, before.margins_mm),
            "{device} keeps the custom sheet"
        );
    }
    // What the Plot dialog sends for it: the device and the sheet's size and margins.
    let o = plotted(
        s.execute("plot", &json!({"layout": "Layout1", "device": "CADCraft PDF", "width": 594, "height": 5000, "margins": [1, 2, 3, 4]})).unwrap(),
    );
    assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(594.0), Some(5000.0)));
    assert_eq!(o["margins"], json!([1, 2, 3, 4]));
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "CADCraft PDF", "paper": "A3"})).unwrap();
    let page = s.doc().unwrap().layout("Layout1").unwrap().page.clone();
    assert_eq!((page.width_mm, page.height_mm), (297.0, 420.0), "a named paper still replaces it");
}

#[test]
fn plotting_smaller_paper_rejects_retained_margins() {
    let mut s = session();
    s.execute(
        "pagesetup",
        &json!({
            "layout": "Layout1",
            "device": "None",
            "paper": "A3",
            "landscape": false,
            "margins": [150, 0, 100, 0]
        }),
    )
    .unwrap();

    let d = s.doc().unwrap();
    let space = Space::Paper("Layout1".into());

    let valid = cadcraft_io::PdfOptions::from_json(&json!({
        "paper": "A3"
    }));
    assert!(cadcraft_io::pdf::page_for(d, &space, &valid).is_ok());

    let invalid = cadcraft_io::PdfOptions::from_json(&json!({
        "paper": "A4"
    }));
    let err = cadcraft_io::pdf::page_for(d, &space, &invalid).unwrap_err();
    assert!(err.to_string().contains("printable area"));

    let corrected = cadcraft_io::PdfOptions::from_json(&json!({
        "paper": "A4",
        "margins": [10, 10, 10, 10]
    }));
    assert!(cadcraft_io::pdf::page_for(d, &space, &corrected).is_ok());
}

#[test]
fn frame_margins_are_validated_on_each_frame_not_the_device_default() {
    let mut s = session();
    let mut params = json!({
        "layout": "Model", "device": "CADCraft PDF", "paper": "A4", "margins": [0, 110, 0, 110],
        "pages": [{"paper": "A4", "landscape": false, "window": [[0, 0], [10, 10]]}]
    });
    for cmd in ["plot", "exportpdf"] {
        let opts = plotted(s.execute(cmd, &params).unwrap());
        assert!(cadcraft_io::plotter::plot(s.doc().unwrap(), &Space::Model, &opts).unwrap().starts_with(b"%PDF"));
    }
    // The same margins are invalid for a landscape A4 frame, even in a mixed-orientation job.
    params["pages"].as_array_mut().unwrap().push(json!({"paper": "A4", "landscape": true, "window": [[0, 0], [10, 10]]}));
    let opts = plotted(s.execute("plot", &params).unwrap());
    let err = cadcraft_io::plotter::plot(s.doc().unwrap(), &Space::Model, &opts).unwrap_err();
    assert!(err.to_string().contains("printable area"), "{err}");
    params["margins"] = json!([0, -1, 0, 0]);
    assert!(s.execute("plot", &params).is_err(), "malformed explicit margins are still refused up front");
}

#[test]
fn retained_large_margins_are_not_subject_to_the_explicit_input_cap() {
    let mut s = session();
    let page = &mut s.doc_mut().unwrap().layouts.by_name_mut("Layout1").unwrap().page;
    page.device = "None".into();
    page.landscape = false;
    page.width_mm = 2000.0;
    page.height_mm = 6000.0;
    page.margins_mm = [1200.0, 0.0, 100.0, 0.0];

    // The plotting clamp changes the saved height but leaves a printable area.
    let space = Space::Paper("Layout1".into());
    let got = cadcraft_io::pdf::page_for(s.doc().unwrap(), &space, &cadcraft_io::PdfOptions::default()).unwrap();
    assert_eq!(got.margins_mm, [1200.0, 0.0, 100.0, 0.0]);
    assert_eq!(got.height_mm, 5080.0);

    s.execute("pagesetup", &json!({"layout":"Layout1","width":2000,"height":4000})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.margins_mm, got.margins_mm);
    assert!(s.execute("pagesetup", &json!({"layout":"Layout1","width":1000,"height":4000})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout":"Layout1","margins":[1200,0,100,0]})).is_err());
}

#[test]
fn an_unchanged_sheet_can_recover_margins_after_the_pdf_size_limit() {
    let mut s = session();
    let saved = &mut s.doc_mut().unwrap().layouts.by_name_mut("Layout1").unwrap().page;
    saved.device = "None".into();
    saved.landscape = false;
    saved.width_mm = 2000.0;
    saved.height_mm = 6000.0;
    // The imported bounds fit the original sheet but not the output-size limit.
    saved.margins_mm = [0.0, 2600.0, 0.0, 2600.0];

    let opts = plotted(s.execute("plot", &json!({"layouts":["Layout1","Layout2"],"device":"None"})).unwrap());
    let d = s.doc().unwrap();
    let space = Space::Paper("Layout1".into());
    let options = cadcraft_io::PdfOptions::from_json(&opts);
    let got = cadcraft_io::pdf::page_for(d, &space, &options).unwrap();
    assert!(got.height_mm < d.layout("Layout1").unwrap().page.height_mm);
    let sheet = cadcraft_render::paper::Sheet::from_page(&got, 1.0);
    assert_eq!(sheet.printable, sheet.bounds());
    assert!(cadcraft_io::plotter::plot(d, &Space::Model, &opts).unwrap().starts_with(b"%PDF"));

    // Explicitly changing the saved dimensions is still rejected.
    let smaller = cadcraft_io::PdfOptions::from_json(&json!({"width":2000,"height":4000}));
    assert!(cadcraft_io::pdf::page_for(d, &space, &smaller).is_err());
}
