use super::*;

fn session_with_model() -> Session {
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("circle 50,25 20").unwrap();
    s
}

fn viewports(s: &Session, layout: &str) -> Vec<(Handle, Viewport)> {
    s.doc()
        .unwrap()
        .layout(layout)
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((e.handle, v.clone())) } else { None })
        .collect()
}

#[test]
fn new_layout_gets_viewport_zoomed_to_extents() {
    let mut s = session_with_model();
    let r = s.execute("layout.new", &json!({})).unwrap();
    assert_eq!(r["name"], "Layout3");
    let vps = viewports(&s, "Layout3");
    assert_eq!(vps.len(), 1);
    let (_, v) = &vps[0];
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout3").unwrap();
    assert!((v.width - sheet.printable.width()).abs() < 1e-9 && (v.height - sheet.printable.height()).abs() < 1e-9);
    assert!(v.id >= 2);
    // Model extents (0,0)..(100,45) are centred and fully visible.
    assert!(v.view_center.near(Vec2::new(50.0, 22.5), 1e-6));
    let model_w = v.view_height * v.width / v.height;
    assert!(model_w >= 100.0 && v.view_height >= 45.0);
    // The render shows model geometry inside the viewport only.
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Paper("Layout3".into()), &cadcraft_render::Options::default());
    let rect = Bounds2::new(v.center.xy() - Vec2::new(v.width, v.height) / 2.0, v.center.xy() + Vec2::new(v.width, v.height) / 2.0).expand(1e-9);
    let content: Vec<_> = list.prims.iter().filter(|p| p.handle == cadcraft_render::VIEWPORT_CONTENT).collect();
    assert!(content.len() >= 2);
    assert!(content.iter().all(|p| list.points(p).iter().all(|q| rect.contains(*q))));
    assert!(list.sheet.is_some());
    // Undo removes the layout.
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("Layout3").is_none());
}

#[test]
fn rename_keeps_the_active_layout_whatever_its_case() {
    let mut s = session_with_model();
    s.doc_mut().unwrap().active_layout = Some("layout1".into());
    s.execute("layout.rename", &json!({"from": "Layout1", "to": "Sheet A"})).unwrap();
    assert_eq!(s.doc().unwrap().active_layout.as_deref(), Some("Sheet A"));
}

#[test]
fn rename_copy_delete() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("layout.rename", &json!({"to": "Sheet A"})).unwrap();
    assert_eq!(s.space(), Space::Paper("Sheet A".into()));
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "Layout2"})).is_err(), "duplicate");
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "a/b"})).is_err(), "bad char");
    assert!(s.execute("layout.rename", &json!({"from": "Sheet A", "to": "model"})).is_err(), "reserved");
    s.execute("mview", &json!({"p1": [1, 1], "p2": [5, 4]})).unwrap();
    let r = s.execute("layout.copy", &json!({"from": "Sheet A"})).unwrap();
    assert_eq!(r["name"], "Sheet A (2)");
    let a = viewports(&s, "Sheet A");
    let b = viewports(&s, "Sheet A (2)");
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_ne!(a[0].0, b[0].0, "copied entities get new handles");
    s.execute("layout.delete", &json!({"name": "sheet a"})).unwrap();
    assert_eq!(s.space(), Space::Model, "deleting the current layout returns to Model");
    s.execute("layout", &json!({"option": "delete", "name": "Layout2"})).unwrap();
    assert!(s.execute("layout.delete", &json!({"name": "Sheet A (2)"})).is_err(), "last layout stays");
    let l = s.execute("layout", &json!({"option": "list"})).unwrap();
    assert_eq!(l.as_array().unwrap().len(), 1);
    assert!(s.execute("layout.delete", &json!({"name": "Model"})).is_err());
}

#[test]
fn new_layout_from_the_menu_asks_for_a_name() {
    let mut s = session_with_model();
    s.start("layout.new").unwrap();
    assert_eq!(s.current_prompt().map(|p| p.display()).as_deref(), Some("Enter name of new layout <Layout3>:"));
    s.cmdline("Layout1").unwrap();
    assert!(s.running.is_some(), "a taken name asks again");
    s.cmdline("Sheet A").unwrap();
    assert!(s.running.is_none());
    s.start("layout.new").unwrap();
    s.cmdline("").unwrap();
    let d = s.doc().unwrap();
    assert!(d.layout("Sheet A").is_some() && d.layout("Layout3").is_some(), "Enter takes the default name");
}

#[test]
fn mview_arrangements_and_interactive() {
    let mut s = session_with_model();
    assert!(s.execute("mview", &json!({"p1": [0, 0], "p2": [1, 1]})).is_err(), "not in model space");
    s.execute("mview", &json!({"layout": "Layout2", "count": 4})).unwrap();
    assert_eq!(viewports(&s, "Layout2").len(), 4);
    s.execute("vports.3", &json!({"layout": "Layout2", "p1": [0, 0], "p2": [9, 6]})).unwrap();
    let v = viewports(&s, "Layout2");
    assert_eq!(v.len(), 7);
    let total: f64 = v[4..].iter().map(|(_, v)| v.width * v.height).sum();
    assert!((total - 54.0).abs() < 1e-9, "three viewports tile the window");
    // Interactive MVIEW: two corners.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.cmdline("mview").unwrap();
    s.cmdline("1,1").unwrap();
    s.cmdline("6,4").unwrap();
    assert!(s.running.is_none());
    let v = viewports(&s, "Layout1");
    assert_eq!(v.len(), 1);
    assert!((v[0].1.width - 5.0).abs() < 1e-9 && (v[0].1.height - 3.0).abs() < 1e-9);
    // MVIEW 2 → arrangement (Enter: Vertical) → Fit (Enter).
    s.cmdline("mview").unwrap();
    s.cmdline("2").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(viewports(&s, "Layout1").len(), 3);
    // One undo step per MVIEW.
    s.undo().unwrap();
    assert_eq!(viewports(&s, "Layout1").len(), 1);
    // In model space the interactive command ends at once.
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.cmdline("vports.4").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn viewport_scale_lock_and_layers() {
    let mut s = session_with_model();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let r = s.execute("mview", &json!({"p1": [1, 1], "p2": [5, 4]})).unwrap();
    let h = r["viewports"][0].as_str().unwrap().to_string();
    let out = s.execute("viewport.set", &json!({"handle": h, "scale": "1:20", "center": [50, 20]})).unwrap();
    assert!((out[0]["viewHeight"].as_f64().unwrap() - 60.0).abs() < 1e-9);
    assert!((out[0]["scale"].as_f64().unwrap() - 0.05).abs() < 1e-12);
    s.execute("viewport.set", &json!({"handle": h, "locked": true})).unwrap();
    assert!(s.execute("viewport.set", &json!({"handle": h, "scale": 0.1})).is_err(), "locked");
    s.execute("viewport.set", &json!({"handle": h, "scale": 0.1, "locked": false})).unwrap();
    s.execute("vplayer", &json!({"handle": h, "freeze": ["0", "Walls"]})).unwrap();
    s.execute("vplayer", &json!({"handle": h, "thaw": "walls"})).unwrap();
    let v = viewports(&s, "Layout1");
    assert_eq!(v[0].1.frozen_layers, vec!["0".to_string()]);
    s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": "red"}})).unwrap();
    assert!(s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": "bylayer"}})).is_err());
    assert!(s.execute("vplayer", &json!({"handle": h, "colors": {"Walls": [1]}})).is_err());
    let vv = viewports(&s, "Layout1");
    assert_eq!(vv[0].1.layer_colors, vec![("Walls".to_string(), cadcraft_color::Color::Index(1))]);
    s.execute("vplayer", &json!({"handle": h, "colors": {"walls": null}})).unwrap();
    assert!(viewports(&s, "Layout1")[0].1.layer_colors.is_empty());
    assert!((v[0].1.view_height - 30.0).abs() < 1e-9);
    // Layer 0 frozen in the viewport: nothing of the model shows.
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Paper("Layout1".into()), &cadcraft_render::Options::default());
    assert!(list.prims.iter().all(|p| p.handle != cadcraft_render::VIEWPORT_CONTENT));
    for bad_p in
        [json!({"handle": h, "scale": "0:0"}), json!({"handle": h, "scale": -1}), json!({"handle": h, "viewHeight": 0}), json!({"handle": "FFFFFF"})]
    {
        assert!(s.execute("viewport.set", &bad_p).is_err(), "{bad_p}");
    }
}

/// #2836: picking a paper sets the layout's paper units from it. In a new drawing (imperial,
/// MEASUREMENT 0) ISO A0 was 46.81 x 33.11 units, the inch equivalent; now it is 1189 x 841.
/// An inch paper gives the layout back the drawing's units.
#[test]
fn pagesetup_paper_sets_the_layout_paper_units() {
    let mut s = Session::new();
    assert_eq!(cadcraft_render::paper::paper_unit_mm(s.doc().unwrap()), 25.4, "a new drawing is imperial");
    let size = |s: &Session| {
        let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
        ((sheet.size.x * 100.0).round() / 100.0, (sheet.size.y * 100.0).round() / 100.0, sheet.unit_mm)
    };
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A0", "landscape": true})).unwrap();
    assert_eq!(r["page"]["paperMm"], true);
    assert_eq!(size(&s), (1189.0, 841.0, 1.0), "ISO A0 in millimetres");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ANSI D"})).unwrap();
    assert_eq!(size(&s), (34.0, 22.0, 25.4), "ANSI D in the drawing's inches");
    // A custom size replaces the named paper in the same call and keeps the layout's units.
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "width": 254, "height": 508})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, None, "the layout still follows MEASUREMENT");
    assert_eq!(size(&s), (20.0, 10.0, 25.4), "the custom size in the layout's inches");
}

/// #2836 through a device: the built-in devices list every standard size, so a paper picked in
/// Page Setup with CADCraft PDF as the device comes from the device's list. It sets the layout's
/// paper units as a paper picked with no device does.
#[test]
fn pagesetup_device_paper_sets_the_layout_paper_units() {
    let mut s = Session::new();
    let size = |s: &Session| {
        let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
        ((sheet.size.x * 100.0).round() / 100.0, (sheet.size.y * 100.0).round() / 100.0, sheet.unit_mm)
    };
    s.execute("pagesetup", &json!({"layout": "Layout1", "device": "CADCraft PDF", "landscape": true})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ISO A0 (841.00 x 1189.00 MM)"})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.device, "CADCraft PDF");
    assert_eq!(size(&s), (1189.0, 841.0, 1.0), "ISO A0 from the device's list in millimetres");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ANSI D"})).unwrap();
    assert_eq!(size(&s), (34.0, 22.0, 25.4), "ANSI D from the device's list in the drawing's inches");
    // An explicit choice in the same call wins over the paper's own units (#3249).
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "paperUnits": "mm"})).unwrap();
    assert_eq!(size(&s), (914.4, 609.6, 1.0));
}

#[test]
fn pagesetup_paper_table() {
    let mut s = Session::new();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3", "landscape": true, "margins": [5, 5, 5, 5]})).unwrap();
    assert_eq!(r["page"]["widthMm"], 297.0);
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    // An imperial drawing, but a metric paper: the layout's paper units are millimetres (#2836).
    assert!((sheet.size.x - 420.0).abs() < 1e-9 && (sheet.size.y - 297.0).abs() < 1e-9);
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "Z12"})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "margins": [1, 2]})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "width": 1e308, "height": 5})).is_err());
    assert!(s.execute("pagesetup", &json!({"paper": "A4"})).is_err(), "model tab needs a layout");
    for area in ["extents", "display", "window", "layout"] {
        let r = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": area})).unwrap();
        assert_eq!(r["page"]["plotArea"], area);
    }
    let e = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "limits"})).unwrap_err();
    assert!(e.to_string().contains("limits"), "{e}");
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "window", "plotWindow": [4388.0, -1253.0, 5229.0, -659.0]})).unwrap();
    assert_eq!(r["page"]["plotArea"], "window");
    assert_eq!(r["page"]["plotWindow"], json!([4388.0, -1253.0, 5229.0, -659.0]));
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "Layout"})).unwrap();
    assert_eq!(r["page"]["plotArea"], "layout");
    let report = s.execute("pagesetup", &Value::Null).unwrap();
    assert!(report["papers"].as_array().unwrap().len() >= 10);
    s.execute("pagesetup", &json!({"layout": "Layout2", "width": 500, "height": 300})).unwrap();
    let p = &s.doc().unwrap().layout("Layout2").unwrap().page;
    assert_eq!((p.width_mm, p.height_mm), (300.0, 500.0));
}

#[test]
fn pagesetup_paper_units_make_an_inch_sheet_metric() {
    // An ARCH D sheet in a drawing that measures in millimetres (#3249): the page setup's paper
    // units decide the paper-space unit, so the sheet can be 914.4 x 609.6 mm.
    let mut s = Session::new();
    s.execute("units", &json!({"insunits": 4})).unwrap();
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "paperUnits": "mm"})).unwrap();
    assert_eq!(r["page"]["paperMm"], true);
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((sheet.size.x - 914.4).abs() < 1e-9 && (sheet.size.y - 609.6).abs() < 1e-9, "{:?}", sheet.size);
    s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "Inches"})).unwrap();
    let sheet = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((sheet.size.x - 36.0).abs() < 1e-9 && (sheet.size.y - 24.0).abs() < 1e-9, "{:?}", sheet.size);
    s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "millimeters"})).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, Some(true));
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "feet"})).is_err());
    assert!(s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": 4})).is_err());
}

#[test]
fn pagesetup_paper_units_inches_overrides_metric_measurement() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "MEASUREMENT", "value": 1})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true})).unwrap();
    // Without an explicit paperUnits choice, MEASUREMENT = 1 keeps the sheet in millimetres.
    let metric = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((metric.size.x - 914.4).abs() < 1e-9 && (metric.size.y - 609.6).abs() < 1e-9, "{:?}", metric.size);
    let r = s.execute("pagesetup", &json!({"layout": "Layout1", "paperUnits": "inches"})).unwrap();
    assert_eq!(r["page"]["paperMm"], false);
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm, Some(false));
    let inch = cadcraft_render::sheet(s.doc().unwrap(), "Layout1").unwrap();
    assert!((inch.size.x - 36.0).abs() < 1e-9 && (inch.size.y - 24.0).abs() < 1e-9, "{:?}", inch.size);
}

/// The Plot dialog's Apply to Layout sends the layout's paper every time. Resubmitting the paper
/// the layout already has keeps an explicit paper-units choice; a different paper still sets
/// the units from that paper (#2836, #3249).
#[test]
fn pagesetup_same_paper_keeps_explicit_paper_units() {
    let mut s = Session::new();
    let units = |s: &Session| s.doc().unwrap().layout("Layout1").unwrap().page.paper_mm;
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "paperUnits": "mm"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ARCH D", "landscape": true, "lineweights": true})).unwrap();
    assert_eq!(units(&s), Some(true), "millimetres on an inch paper survive resubmitting it");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "paperUnits": "inches"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "ISO A4 (210.00 x 297.00 MM)"})).unwrap();
    assert_eq!(units(&s), Some(false), "inches on a metric paper survive resubmitting it by its full name");
    s.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A3"})).unwrap();
    assert_eq!(units(&s), Some(true), "a different paper still sets the units");
}

fn fake_plot(d: &Drawing, space: &Space, opts: &Value) -> std::result::Result<Vec<u8>, String> {
    let _ = d;
    Ok(format!("%PDF-1.4 fake {space:?} {opts}").into_bytes())
}

#[test]
fn plot_goes_through_the_hook() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    let mut s = session_with_model();
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let r = s.execute("plot", &json!({"layout": "Layout1", "paper": "A4"})).unwrap();
    let data = super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    let text = String::from_utf8(data).unwrap();
    assert!(text.starts_with("%PDF") && text.contains("Paper(\"Layout1\")") && text.contains("A4"));
    let r = s.execute("exportpdf", &json!({})).unwrap();
    assert_eq!(r["layout"], "Model");
    let baseline = String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(!baseline.contains("\"center\"") && !baseline.contains("\"offset\""), "omitted options remain omitted: {baseline}");
    assert!(s.execute("plot", &json!({"layout": "Nope"})).is_err());
    // Plot area and a ratio scale reach the plotter as a model-space window and a number.
    let opts = |r: Value| String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    let p = json!({"layout": "Model", "plotArea": "window", "window": [[10, 0], [0, 5]], "fit": false, "scale": "1:2"});
    let text = opts(s.execute("plot", &p).unwrap());
    assert!(text.contains(r#""window":[[0.0,0.0],[10.0,5.0]]"#) && text.contains(r#""scale":0.5"#), "{text}");
    let text = opts(s.execute("plot", &json!({"layout": "Model", "center": false, "offset": [12.5, -7.0]})).unwrap());
    assert!(text.contains(r#""center":false"#) && text.contains(r#""offset":[12.5,-7.0]"#), "{text}");
    for offset in [json!([1]), json!([1, 2, 3]), json!([f64::NAN, 0]), json!([100_001, 0])] {
        assert!(s.execute("plot", &json!({"layout": "Model", "center": false, "offset": offset})).is_err());
    }
    assert!(s.execute("plot", &json!({"layout": "Model", "output": "svg", "center": false, "offset": [0, 0]})).is_err());
    assert!(opts(s.execute("plot", &json!({"layout": "Model", "plotArea": "limits"})).unwrap()).contains(r#""window":[[0.0,0.0],"#));
    assert!(s.execute("plot", &json!({"layout": "Model", "plotArea": "window"})).is_err(), "window needs corners");
    assert!(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "limits"})).is_err(), "limits is model-only");
    let text = opts(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "window", "window": [[4388, -1253], [5229, -659]]})).unwrap());
    assert!(text.contains(r#""window":[[4388.0,-1253.0],[5229.0,-659.0]]"#), "{text}");
    assert!(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "extents"})).is_ok());
    assert!(s.execute("plot", &json!({"layout": "Model", "scale": -1})).is_err());
    // Image output holds one sheet: several `layouts` would report pages:N but write one render.
    for out in ["x.png", "x.svg"] {
        let e = s.execute("plot", &json!({"path": out, "layouts": ["Layout1", "Layout2"]})).unwrap_err();
        assert!(e.to_string().contains("layouts"), "{e}");
    }
    assert!(s.execute("plot", &json!({"output": "png", "layouts": ["Layout1", "Layout2"]})).is_err());
    // `layout` and `layouts` naming different sheets are refused (the reply would name one sheet and the render another); agreeing ones pass.
    for p in
        [json!({"output": "png", "layout": "Model", "layouts": ["Layout1"]}), json!({"output": "pdf", "layout": "Layout1", "layouts": ["Model"]})]
    {
        let e = s.execute("plot", &p).unwrap_err().to_string();
        assert!(e.contains("different"), "{e}");
    }
    assert_eq!(s.execute("plot", &json!({"output": "png", "layout": "layout1", "layouts": ["Layout1"]})).unwrap()["layout"], "Layout1");
    let one = s.execute("plot", &json!({"output": "png", "layouts": ["Layout1"]})).unwrap();
    assert_eq!(one["layout"], "Layout1");
    let text = String::from_utf8(super::super::file::base64_decode(one["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(text.contains("Paper(\"Layout1\")"), "one sheet renders that layout, not the session space: {text}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = std::env::temp_dir().join(format!("cadcraft-plot-test-{}.pdf", std::process::id()));
        let ps = path.to_string_lossy().to_string();
        let r = s.execute("plot", &json!({"path": ps})).unwrap();
        assert!(r["bytes"].as_u64().unwrap() > 0);
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&path);
    }
}

#[test]
fn hostile_layout_params() {
    let mut s = session_with_model();
    let long = "x".repeat(300);
    for (c, p) in [
        ("layout.new", json!({"name": ""})),
        ("layout.new", json!({"name": long})),
        ("layout.new", json!({"name": "a\u{0}b"})),
        ("layout.new", json!({"name": "Layout1"})),
        ("mview", json!({"layout": "Layout1", "p1": [1e308, -1e308], "p2": [-1e308, 1e308]})),
        ("mview", json!({"layout": "Layout1", "p1": [1, 1], "p2": [1, 1]})),
        ("mview", json!({"layout": "Layout1", "count": 99})),
        ("mview", json!({"layout": "Layout1", "count": -1})),
        ("layout.rename", json!({"from": "Layout1"})),
        ("layout.copy", json!({"from": "nope"})),
        ("viewport.set", json!({"handles": ["zz"]})),
    ] {
        assert!(s.execute(c, &p).is_err(), "{c} {p}");
    }
}

#[test]
fn mspace_edits_model_through_viewport() {
    let mut s = session_with_model();
    let before = s.doc().unwrap().model.len();
    s.execute("layout.new", &json!({"name": "L"})).unwrap();
    s.execute("layout.set", &json!({"name": "L"})).unwrap();
    assert!(s.execute("mspace", &json!({"at": [-1000, -1000]})).is_err());
    let vps = viewports(&s, "L");
    let (h, vp) = vps.iter().find(|(_, v)| v.id != 1).cloned().unwrap();
    s.execute("mspace", &json!({"at": [vp.center.x, vp.center.y]})).unwrap();
    assert_eq!(s.space(), Space::Model);
    assert_eq!(s.layout_space(), Space::Paper("L".into()));
    // The screen view in MSPACE maps the viewport centre to its model view centre.
    let st = s.state().unwrap();
    let (pv, v) = (st.paper_view(), st.view());
    let k = vp.view_height / vp.height;
    assert!((v.height - pv.height * k).abs() < 1e-9);
    // New geometry goes to model space.
    s.cmdline("circle 10,10 3").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), before + 1);
    // Zooming changes the viewport's model view, not the sheet.
    s.state_mut().unwrap().set_view(crate::View { center: v.center, height: v.height / 2.0, twist: v.twist });
    let vp2 = viewports(&s, "L").into_iter().find(|(x, _)| *x == h).unwrap().1;
    assert!((vp2.view_height - vp.view_height / 2.0).abs() < 1e-9);
    assert_eq!(s.state().unwrap().paper_view(), pv);
    s.execute("pspace", &json!({})).unwrap();
    assert_eq!(s.space(), Space::Paper("L".into()));
    s.execute("mspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    assert!(s.state().unwrap().mspace.is_none());
}

/// PLOT and EXPORTPDF help name the `device` parameter, and PLOT's help every built-in device (#2557).
#[test]
fn plot_help_names_the_device_and_the_built_in_devices() {
    for id in ["plot", "exportpdf"] {
        let help = crate::find_command(id).map(|c| c.params).unwrap_or_default();
        assert!(help.contains("device?"), "{id}: {help}");
    }
    let help = crate::find_command("plot").map(|c| c.params).unwrap_or_default();
    for name in ["CADCraft PDF", "CADCraft PNG", "CADCraft SVG"] {
        assert!(super::super::plotters::find_device(name).is_some(), "{name} is not a device");
        assert!(help.contains(name), "plot help lacks {name}");
    }
}

/// The path's extension picks the plot format as EXPORT does, in any case; one that names no
/// format (or none) is refused instead of writing a PDF under that name, and a device that writes
/// another format is refused.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn plot_path_extension_picks_the_format_like_export() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let mut s = session_with_model();
    let dir = std::env::temp_dir().join(format!("cadcraft-plot-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: &str| dir.join(n).to_string_lossy().to_string();
    let upper = s.execute("plot", &json!({"path": path("X.PNG")})).unwrap();
    assert_eq!(upper["format"], "png", "an upper-case extension still picks png");
    let e = s.execute("plot", &json!({"path": path("x.txt")})).unwrap_err().to_string();
    assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
    assert!(!dir.join("x.txt").exists(), "nothing written under an unknown extension");
    let e = s.execute("plot", &json!({"path": path("noext")})).unwrap_err().to_string();
    assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
    assert!(!dir.join("noext").exists());
    let e = s.execute("plot", &json!({"path": path("y.png"), "device": "CADCraft PDF"})).unwrap_err().to_string();
    assert!(e.contains("writes pdf") && e.contains("png"), "{e}");
    // A device that resolves to none, or a null/unknown `output`, names no format: the refusal stands.
    for p in [
        json!({"path": path("x.txt"), "device": "None"}),
        json!({"path": path("x.txt"), "output": null}),
        json!({"path": path("x.txt"), "output": "bogus"}),
    ] {
        let e = s.execute("plot", &p).unwrap_err().to_string();
        assert!(e.contains("png") && e.contains("svg") && e.contains("pdf"), "{e}");
        assert!(!dir.join("x.txt").exists(), "nothing written under an unknown extension");
    }
    // An explicit output still decides for an odd name.
    assert_eq!(s.execute("plot", &json!({"path": path("z.txt"), "output": "pdf"})).unwrap()["format"], "pdf");
    // But one that contradicts the extension is refused, as a device that does is (#2585 review).
    let e = s.execute("plot", &json!({"path": path("w.png"), "output": "svg"})).unwrap_err().to_string();
    assert!(e.contains("svg") && e.contains("png"), "{e}");
    assert!(!dir.join("w.png").exists(), "nothing written when `output` and the path disagree");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn plot_layout_saved_area_and_explicit_window_precedence() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let mut s = session_with_model();
    let opts = |r: Value| String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();

    // Saved plot_window is used as fallback for explicit `plotArea: "window"` even when saved plot_area is "layout".
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "layout", "plotWindow": [10.0, 20.0, 110.0, 80.0]})).unwrap();
    let text = opts(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "window"})).unwrap());
    assert!(text.contains(r#""window":[[10.0,20.0],[110.0,80.0]]"#), "fallback to saved plot_window: {text}");

    // Saved `plotArea: "display"` resolves the layout's current view window when `plot` omits `plotArea`,
    // leaves `fit` unset in shared options so each sheet resolves its own saved scale-to-fit,
    // and lets an explicit `window` without `plotArea` take precedence over saved `"display"`.
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "display", "scaleToFit": true})).unwrap();
    let text = opts(s.execute("plot", &json!({"layout": "Layout1"})).unwrap());
    assert!(
        text.contains(r#""window":[["#) && !text.contains(r#""fit":"#),
        "saved display resolves window without leaking fit into shared opts: {text}"
    );
    let text = opts(s.execute("plot", &json!({"layout": "Layout1", "fit": false, "scale": 0.5})).unwrap());
    assert!(text.contains(r#""fit":false"#) && text.contains(r#""scale":0.5"#), "explicit fit/scale preserved: {text}");
    let text = opts(s.execute("plot", &json!({"layout": "Layout1", "window": [[15, 25], [85, 75]]})).unwrap());
    assert!(text.contains(r#""window":[[15.0,25.0],[85.0,75.0]]"#), "explicit window beats saved display default: {text}");
    let text = opts(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "display", "window": [[15, 25], [85, 75]]})).unwrap());
    assert!(
        text.contains(r#""window":[["#) && !text.contains(r#""window":[[15.0,25.0],[85.0,75.0]]"#) && !text.contains(r#""window":[[15,25],[85,75]]"#),
        "explicit plotArea display still resolves current view: {text}"
    );

    // Multi-sheet plot when active tab has saved `plotArea: "display"`: view window is scoped
    // under `displayWindows` for that layout rather than leaking into shared `window`.
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout2", "plotArea": "window", "plotWindow": [10.0, 20.0, 110.0, 80.0]})).unwrap();
    let multi = opts(s.execute("plot", &json!({"layouts": ["Layout1", "Layout2"]})).unwrap());
    assert!(!multi.contains(r#""window":"#), "multi-sheet plot must not leak active tab display into shared window: {multi}");
    assert!(multi.contains(r#""displayWindows":{"Layout1":[["#), "display window scoped to Layout1: {multi}");
    assert!(!multi.contains(r#""Layout2":[["#), "Layout2 does not get a display window: {multi}");
    // An explicit caller-supplied `window` remains a shared override across sheets.
    let explicit_multi = opts(s.execute("plot", &json!({"layouts": ["Layout1", "Layout2"], "window": [[15, 25], [85, 75]]})).unwrap());
    assert!(explicit_multi.contains(r#""window":[[15.0,25.0],[85.0,75.0]]"#), "explicit window stays shared: {explicit_multi}");

    // Explicit `plotArea: "display"` on multi-sheet plots resolves per-sheet display windows (using paper
    // sheet bounds for unvisited Layout2 rather than View::default()) and strips spoofed `displayWindows`.
    let disp_multi = opts(
        s.execute("plot", &json!({"layouts": ["Layout1", "Layout2"], "plotArea": "display", "displayWindows": {"Layout2": [[1, 2], [3, 4]]}}))
            .unwrap(),
    );
    assert!(!disp_multi.contains(r#""window":"#), "explicit multi-sheet display must not write shared window: {disp_multi}");
    assert!(
        disp_multi.contains(r#""Layout1":[["#) && disp_multi.contains(r#""Layout2":[[0.0,0.0],"#),
        "unvisited Layout2 uses paper bounds: {disp_multi}"
    );
    assert!(!disp_multi.contains("[[1,2],[3,4]]"), "caller-supplied displayWindows is stripped: {disp_multi}");

    // Explicit `plotArea: "window"` (no `window`) on multi-sheet plots validates each sheet without leaking s.space()'s window.
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotWindow": [1.0, 2.0, 50.0, 40.0]})).unwrap();
    let win_multi = opts(s.execute("plot", &json!({"layouts": ["Layout1", "Layout2"], "plotArea": "window"})).unwrap());
    assert!(!win_multi.contains(r#""window":"#), "multi-sheet saved window does not copy active tab into shared window: {win_multi}");
    assert!(
        s.execute("plot", &json!({"layouts": ["Model", "Layout1"], "plotArea": "window"})).is_err(),
        "multi-sheet plotArea window without corners rejects Model"
    );

    // Explicit `plotArea: "limits"` rejects multi-sheet plots containing any paper-space layout even when Model is active.
    assert!(
        s.execute("plot", &json!({"layouts": ["Model", "Layout1"], "plotArea": "limits"})).is_err(),
        "limits is invalid when any target sheet is a layout"
    );
}

#[test]
fn plot_rejects_invalid_explicit_window_even_when_saved_plot_window_exists() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let mut s = session_with_model();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotArea": "window", "plotWindow": [10.0, 20.0, 110.0, 80.0]})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout2", "plotArea": "window", "plotWindow": [1.0, 2.0, 50.0, 40.0]})).unwrap();

    // Supplied-but-invalid `window` (degenerate zero-width or malformed) must error instead of
    // falling back to the layout's saved `plot_window`, in both single-sheet and multi-sheet plots.
    for p in [
        json!({"layout": "Layout1", "plotArea": "window", "window": [[1, 2], [1, 5]]}),
        json!({"layout": "Layout1", "plotArea": "window", "window": [[1, 2], [3, 4], [5, 6]]}),
        json!({"layout": "Layout1", "plotArea": "window", "window": "bad"}),
        json!({"layout": "Layout1", "window": [[1, 2], [1, 5]]}),
        json!({"layout": "Layout1", "window": [[1, 2], [3, 4], [5, 6]]}),
        json!({"layouts": ["Layout1", "Layout2"], "plotArea": "window", "window": [[1, 2], [1, 5]]}),
        json!({"layouts": ["Layout1", "Layout2"], "plotArea": "window", "window": [[1, 2], [3, 4], [5, 6]]}),
        json!({"layouts": ["Layout1", "Layout2"], "plotArea": "window", "window": "bad"}),
        json!({"layouts": ["Layout1", "Layout2"], "window": [[1, 2], [1, 5]]}),
        json!({"layouts": ["Layout1", "Layout2"], "window": [[1, 2], [3, 4], [5, 6]]}),
    ] {
        assert!(s.execute("plot", &p).is_err(), "invalid explicit window should error: {p}");
    }

    // Explicit `window: null` is treated as absent and still falls back to saved `plot_window`.
    assert!(s.execute("plot", &json!({"layout": "Layout1", "plotArea": "window", "window": null})).is_ok());
    assert!(s.execute("plot", &json!({"layouts": ["Layout1", "Layout2"], "plotArea": "window", "window": null})).is_ok());
}

#[test]
fn plot_extents_and_layout_strip_caller_window() {
    super::super::file::set_io(super::super::file::IoHooks {
        read: |_, _| Err("no reader in tests".into()),
        write: |_, _| Err("no writer in tests".into()),
        plot: Some(fake_plot),
    });
    if io().and_then(|h| h.plot).is_none() {
        return; // another test installed hooks without a plotter first
    }
    let mut s = session_with_model();
    let opts = |r: Value| String::from_utf8(super::super::file::base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();

    for p in [
        json!({"layout": "Model", "plotArea": "extents", "window": [[15, 25], [85, 75]]}),
        json!({"layout": "Layout1", "plotArea": "layout", "window": [[15, 25], [85, 75]]}),
        json!({"layout": "Layout1", "plotArea": "extents", "window": [[15, 25], [85, 75]]}),
    ] {
        let text = opts(s.execute("plot", &p).unwrap());
        assert!(!text.contains(r#""window":"#), "explicit extents/layout must strip caller window for {p}: {text}");
    }

    // Omitting `plotArea` or passing `plotArea: "window"` still forwards the caller window.
    for p in [
        json!({"layout": "Model", "window": [[15, 25], [85, 75]]}),
        json!({"layout": "Layout1", "plotArea": "window", "window": [[15, 25], [85, 75]]}),
    ] {
        let text = opts(s.execute("plot", &p).unwrap());
        assert!(text.contains(r#""window":[[15.0,25.0],[85.0,75.0]]"#), "window should be forwarded for {p}: {text}");
    }
}
