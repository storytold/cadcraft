//! LAYOUT Template (`layout.template`, #1183): layouts of a template or drawing file added to the
//! open drawing with their page setup, objects and the named objects they use, read from real DXF
//! and DWG files.

use cadcraft_engine::doc::{Drawing, Entity, EntityKind, Handle, Layout, PlotStyleTable, RawTag, Space, Ucs, Viewport};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec3;
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn hooks() {
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    cadcraft_io::dwg_worker::allow_in_process();
    // One set for the whole test binary, plotting included: the first one installed stays.
    crate::refedit_xref::hooks();
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// An office template (metric): layout "A1 Sheet" with a viewport clipped to a circle, a title
/// block with an attribute, an associative hatch, a dimension of a line and a group of two
/// circles; layout "A3 Sheet" with a line on a layer of its own; and things neither uses.
fn office() -> Session {
    let mut s = Session::new();
    run(&mut s, "new", json!({ "metric": true }));
    for layer in ["TITLE", "FROZEN", "SMALL", "UNUSED"] {
        run(&mut s, "layer.new", json!({ "name": layer, "color": 3 }));
    }
    // The title block, defined in model space, where a line stays behind.
    run(&mut s, "layer.current", json!({ "name": "TITLE" }));
    let frame = run(&mut s, "circle", json!({ "center": [0, 0], "radius": 5 }))["handle"].clone();
    let tag = run(&mut s, "attdef", json!({ "tag": "PROJECT", "prompt": "Project", "default": "-", "at": [0, 0], "height": 2 }))["handle"].clone();
    run(&mut s, "block", json!({ "name": "TB", "base": [0, 0], "handles": [frame, tag], "keep": "delete" }));
    run(&mut s, "line", json!({ "points": [[0, 0], [1000, 0]] }));

    let vp = run(&mut s, "layout.new", json!({ "name": "A1 Sheet" }))["viewport"].clone();
    run(&mut s, "layout.new", json!({ "name": "A3 Sheet" }));
    run(&mut s, "layout.set", json!({ "name": "A3 Sheet" }));
    run(&mut s, "layer.current", json!({ "name": "SMALL" }));
    run(&mut s, "line", json!({ "points": [[0, 0], [7, 0]] }));

    run(&mut s, "layout.set", json!({ "name": "A1 Sheet" }));
    run(&mut s, "layer.current", json!({ "name": "TITLE" }));
    run(&mut s, "viewport.set", json!({ "handle": vp, "freeze": ["FROZEN"] }));
    let clip = run(&mut s, "circle", json!({ "center": [100, 100], "radius": 40 }))["handle"].clone();
    run(&mut s, "vpclip", json!({ "handle": vp, "object": clip }));
    run(&mut s, "insert", json!({ "name": "TB", "at": [200, 20], "attribs": { "PROJECT": "Bridge" } }));
    let edge = run(&mut s, "circle", json!({ "center": [30, 30], "radius": 10 }))["handle"].clone();
    run(&mut s, "hatch", json!({ "pattern": "ANSI31", "handles": [edge] }));
    let line = run(&mut s, "line", json!({ "points": [[50, 10], [80, 10]] }))["handles"][0].clone();
    run(&mut s, "dimlinear", json!({ "object": line, "at": [65, 20] }));
    let a = run(&mut s, "circle", json!({ "center": [10, 200], "radius": 1 }))["handle"].clone();
    let b = run(&mut s, "circle", json!({ "center": [20, 200], "radius": 2 }))["handle"].clone();
    run(&mut s, "group", json!({ "name": "SCREWS", "handles": [a, b] }));
    // This one reaches into model space, which stays behind.
    let model = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    run(&mut s, "group", json!({ "name": "MIXED", "handles": [line, model] }));
    s
}

fn save(s: &mut Session, dir: &TempDir, name: &str) -> String {
    let path = dir.path_str(name);
    run(s, "saveas", json!({ "path": path }));
    path
}

fn names(d: &Drawing) -> Vec<String> {
    let mut ls: Vec<&Layout> = d.layouts.iter().collect();
    ls.sort_by_key(|l| l.tab_order);
    ls.into_iter().map(|l| l.name.clone()).collect()
}

fn of_kind(l: &Layout, f: impl Fn(&EntityKind) -> bool) -> Vec<&Entity> {
    l.entities.iter().map(|e| &**e).filter(|e| f(&e.kind)).collect()
}

fn viewport(l: &Layout) -> &Viewport {
    l.entities.iter().find_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(v).filter(|v| !v.is_sheet()) } else { None }).unwrap()
}

/// The layout arrives whole from each format: its page, its objects linked to one another here,
/// and the named objects it uses but no others.
#[test]
fn a_layout_comes_with_what_it_uses_and_nothing_else() {
    hooks();
    let dir = TempDir::new("layout-template");
    for file in ["office.dxf", "office.dwg", "office.dwt"] {
        let path = save(&mut office(), &dir, file);
        let mut s = Session::new();
        run(&mut s, "line", json!({ "points": [[0, 0], [1, 0]] }));
        let floor = s.doc().unwrap().model.iter().map(|e| e.handle.0).max().unwrap();
        let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["a1 sheet"] }));
        assert_eq!(r["layouts"], json!([{ "name": "A1 Sheet", "from": "A1 Sheet" }]), "{file}");
        assert_eq!(r["notes"], json!([]), "{file}");

        let d = s.doc().unwrap();
        assert_eq!(names(d), ["Layout1", "Layout2", "A1 Sheet"], "{file}: the last tab");
        assert_eq!(d.model.iter().count(), 1, "{file}: the file's model space stays behind");
        assert!(d.layer("TITLE").is_some() && d.layer("FROZEN").is_some() && d.block("TB").is_some(), "{file}");
        assert!(d.layer("UNUSED").is_none() && d.layer("SMALL").is_none(), "{file}: only what the layout uses");

        let l = d.layout("A1 Sheet").unwrap();
        assert!(l.entities.iter().all(|e| e.handle.0 > floor), "{file}: handles of its own");
        let v = viewport(l);
        assert_eq!(v.frozen_layers, ["FROZEN"], "{file}");
        let clip = l.entities.get(v.clip.expect("still clipped")).expect("by an object of this layout");
        assert!(matches!(&clip.kind, EntityKind::Circle(c) if c.radius == 40.0), "{file}");
        let title = of_kind(l, |k| matches!(k, EntityKind::Insert(_)))[0];
        assert!(matches!(&title.kind, EntityKind::Insert(i) if i.block == "TB" && i.attribs[0].text.value == "Bridge"), "{file}");
        let hatch = of_kind(l, |k| matches!(k, EntityKind::Hatch(_)))[0];
        let EntityKind::Hatch(h) = &hatch.kind else { unreachable!() };
        assert!(h.associative && matches!(&l.entities.get(h.loops[0].sources[0]).unwrap().kind, EntityKind::Circle(c) if c.radius == 10.0), "{file}");
        let dim = of_kind(l, |k| matches!(k, EntityKind::Dimension(_)))[0];
        let EntityKind::Dimension(dm) = &dim.kind else { unreachable!() };
        let line = of_kind(l, |k| matches!(k, EntityKind::Line(_)))[0].handle;
        assert!(!dm.assoc.is_empty() && dm.assoc.iter().all(|a| a.handle == line), "{file}: {:?}", dm.assoc);
        let g = d.groups.iter().find(|g| g.name == "SCREWS").expect("the group");
        assert_eq!(d.groups.len(), 1, "{file}: not a part of a group");
        assert!(g.members.len() == 2 && g.members.iter().all(|h| l.entities.contains(*h)), "{file}");

        // The links work: moving the hatch's circle moves the hatch.
        let (hatch, edge) = (hatch.handle, h.loops[0].sources[0]);
        let before = s.doc().unwrap().entity(hatch).unwrap().clone();
        run(&mut s, "layout.set", json!({ "name": "A1 Sheet" }));
        run(&mut s, "move", json!({ "handles": [edge], "from": [0, 0], "to": [5, 0] }));
        assert_ne!(s.doc().unwrap().entity(hatch).unwrap().kind, before.kind, "{file}");
    }
}

/// Layouts keep their order, a name in use gets a number, this drawing's definitions win, and it is
/// all one undo step.
#[test]
fn names_in_use_keep_this_drawings_definitions_and_one_undo_takes_all_back() {
    hooks();
    let dir = TempDir::new("layout-template");
    let path = save(&mut office(), &dir, "office.dxf");
    let mut s = Session::new();
    run(&mut s, "layer.new", json!({ "name": "TITLE", "color": 5 }));
    run(&mut s, "layout.new", json!({ "name": "a1 sheet" }));
    run(&mut s, "layout.template", json!({ "path": path }));
    let d = s.doc().unwrap();
    let all = names(d);
    assert_eq!(all[2..4], ["a1 sheet", "Layout1 (2)"], "{all:?}");
    assert_eq!(all.last().unwrap(), "A3 Sheet");
    assert!(all.contains(&"A1 Sheet (2)".to_string()), "{all:?}");
    assert_eq!(d.layer("TITLE").unwrap().color, cadcraft_engine::doc::color::Color::Index(5));

    // The same file again: the group's name is taken, so its copy has none.
    run(&mut s, "layout.template", json!({ "path": path, "layouts": "A1*" }));
    let d = s.doc().unwrap();
    assert!(d.layout("A1 Sheet (3)").is_some());
    assert_eq!(d.groups.iter().filter(|g| g.name == "SCREWS").count(), 1);
    assert_eq!(d.groups.len(), 2);

    run(&mut s, "undo", json!({}));
    run(&mut s, "undo", json!({}));
    let d = s.doc().unwrap();
    assert_eq!(names(d), ["Layout1", "Layout2", "a1 sheet"]);
    assert!(d.layer("SMALL").is_none() && d.block("TB").is_none() && d.groups.is_empty());
}

/// What the file's units, plot style table, named UCS and extended data mean stays the same here.
#[test]
fn a_layout_means_the_same_in_a_drawing_with_other_settings() {
    hooks();
    let mut src = Drawing::new_metric();
    let axes = Ucs { name: "SITE".into(), origin: Vec3::new(5.0, 5.0, 0.0), x_axis: Vec3::new(0.0, 1.0, 0.0), y_axis: Vec3::new(-1.0, 0.0, 0.0) };
    src.ucss.push(axes.clone());
    src.plot_style_tables.push(PlotStyleTable::color_dependent("office.ctb", "", |_| None));
    let sheet = Space::Paper("Layout1".into());
    let point = |x: f64| EntityKind::Point(cadcraft_engine::doc::Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 });
    let a = src.add(&sheet, Default::default(), point(1.0)).unwrap();
    let b = src.add(&sheet, Default::default(), point(2.0)).unwrap();
    let gone = src.add(&Space::Model, Default::default(), point(3.0)).unwrap();
    let l = src.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
    l.ucs = Some(axes.clone());
    l.page.plot_style_table = "office.ctb".into();
    l.page.paper_mm = None;
    l.entities.modify(a, |e| {
        let tag = |code, value: String| RawTag { code, value };
        e.common.xdata = vec![tag(1001, "OFFICE".into()), tag(1005, b.hex()), tag(1005, gone.hex())];
    });
    let bytes = cadcraft_io::write(&src, "office.dxf").unwrap();
    let data = cadcraft_engine::cmd::file::base64_encode(&bytes);

    let mut s = Session::new();
    assert_eq!(s.doc().unwrap().header.i64("MEASUREMENT", 0), 0, "an inch drawing");
    let r = run(&mut s, "layout.template", json!({ "data": data, "name": "office.dxf", "layouts": ["Layout1"] }));
    assert_eq!(r["layouts"][0]["name"], json!("Layout1 (2)"));
    let d = s.doc().unwrap();
    let l = d.layout("Layout1 (2)").unwrap();
    assert_eq!(cadcraft_render::paper::page_unit_mm(d, &l.page), 1.0, "still a sheet in millimetres");
    assert_eq!(l.ucs.as_ref().map(|u| (u.name.as_str(), u.origin)), Some(("SITE", axes.origin)));
    assert!(d.ucss.iter().any(|u| u.name == "SITE"));
    let points = of_kind(l, |k| matches!(k, EntityKind::Point(_)));
    let named: Vec<&str> = points[0].common.xdata.iter().filter(|t| t.code == 1005).map(|t| t.value.as_str()).collect();
    assert_eq!(named, [points[1].handle.hex().as_str(), "0"], "the other point's copy, and nothing for what stayed behind");
}

#[test]
fn typed_template_asks_for_the_file_and_its_layouts() {
    hooks();
    let dir = TempDir::new("layout-template");
    let path = save(&mut office(), &dir, "office.dwt");
    let mut s = Session::new();
    let prompt = |s: &Session| s.current_prompt().map(|p| p.display()).unwrap_or_default();
    s.cmdline("LAYOUT T").unwrap();
    assert_eq!(prompt(&s), "Enter template or drawing file name:");
    // A file that can't be read asks again; one without an extension is a .dwt.
    s.input(Input::Text(dir.path_str("none.dwt"))).unwrap();
    assert_eq!(prompt(&s), "Enter template or drawing file name:");
    assert!(s.log.iter().any(|l| l.contains("none.dwt")), "{:?}", s.log);
    s.input(Input::Text(path.trim_end_matches(".dwt").into())).unwrap();
    assert_eq!(prompt(&s), "Enter layout name(s) to add or [?] <*>:");
    s.input(Input::Text("?".into())).unwrap();
    assert!(s.log.iter().any(|l| l == "Layout: A3 Sheet"), "{:?}", s.log);
    s.input(Input::Text("B*".into())).unwrap();
    assert_eq!(prompt(&s), "Enter layout name(s) to add or [?] <*>:");
    assert!(s.log.iter().any(|l| l.contains("has no layout `B*`")), "{:?}", s.log);
    s.input(Input::Text("a3 sheet".into())).unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(names(s.doc().unwrap()), ["Layout1", "Layout2", "A3 Sheet"]);
    assert!(s.log.iter().any(|l| l == "Layout \"A3 Sheet\" added from office.dwt."), "{:?}", s.log);

    // The menu command is LAYOUT Template; Enter adds every layout. Esc adds none.
    s.start("layout.template").unwrap();
    s.input(Input::Text(path.clone())).unwrap();
    s.input(Input::Cancel).unwrap();
    assert_eq!(s.doc().unwrap().layouts.len(), 3);
    s.start("layout.template").unwrap();
    s.input(Input::Text(path)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(names(s.doc().unwrap()).contains(&"A1 Sheet".to_string()));
}

#[test]
fn a_listing_or_a_refusal_changes_nothing() {
    hooks();
    let dir = TempDir::new("layout-template");
    let path = save(&mut office(), &dir, "office.dxf");
    let junk = dir.file("junk.dwt", b"not a drawing");
    let mut s = Session::new();
    let before = s.doc().unwrap().clone();
    let r = run(&mut s, "layout.template", json!({ "path": path, "list": true }));
    let one = |n: &str| r["layouts"].as_array().unwrap().iter().find(|l| l["name"] == json!(n)).unwrap().clone();
    assert_eq!((one("Layout1")["as"].clone(), one("A3 Sheet")["as"].clone()), (json!("Layout1 (2)"), json!("A3 Sheet")));
    assert_eq!((one("A3 Sheet")["viewports"].clone(), one("A3 Sheet")["objects"].clone()), (json!(1), json!(1)));
    for bad in [
        json!({}),
        json!({ "path": "" }),
        json!({ "path": junk }),
        json!({ "path": dir.path_str("none.dwt") }),
        json!({ "data": "%%" }),
        json!({ "path": path, "layouts": [] }),
        json!({ "path": path, "layouts": "" }),
        json!({ "path": path, "layouts": ["A3 Sheet", "Nope"] }),
        json!({ "path": path, "layouts": "A3*,B*" }),
        json!({ "path": path, "layouts": [3] }),
        json!({ "path": path, "layouts": 3 }),
    ] {
        assert!(s.execute("layout.template", &bad).is_err(), "{bad}");
    }
    assert!(*s.doc().unwrap() == before);
    assert!(!s.state().unwrap().is_dirty());
}

/// Images and xrefs named from the template's folder are found from this drawing too.
#[test]
fn images_and_xrefs_are_found_from_the_templates_folder() {
    hooks();
    cadcraft_engine::cmd::file::set_image_decoder(|bytes| cadcraft_io::raster::decode(bytes).map_err(|e| e.to_string()));
    let dir = TempDir::new("layout-template");
    std::fs::create_dir_all(dir.path_str("office")).unwrap();
    std::fs::create_dir_all(dir.path_str("job")).unwrap();
    let logo = cadcraft_io::raster::encode_png(&cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap()).unwrap();
    dir.file("office/logo.png", &logo);
    let mut stamp = Session::new();
    run(&mut stamp, "circle", json!({ "center": [0, 0], "radius": 3 }));
    // The xref shows a picture of its own.
    dir.file("office/seal.png", &logo);
    let seal = dir.path_str("office/seal.png");
    run(&mut stamp, "imageattach", json!({ "path": seal, "at": [0, 0], "width": 2 }));
    save(&mut stamp, &dir, "office/stamp.dxf");
    let mut office = Session::new();
    let path = save(&mut office, &dir, "office/office.dxf");
    run(&mut office, "layout.set", json!({ "name": "Layout1" }));
    run(&mut office, "imageattach", json!({ "path": "logo.png", "at": [0, 0], "width": 10 }));
    run(&mut office, "xattach", json!({ "path": "stamp.dxf" }));
    run(&mut office, "qsave", json!({}));

    let mut s = Session::new();
    save(&mut s, &dir, "job/job.dxf");
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["Layout1"] }));
    let d = s.doc().unwrap();
    let l = d.layout("Layout1 (2)").unwrap();
    let image = l.entities.iter().find_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.path.clone()) } else { None }).unwrap();
    assert!(d.rasters.get(&image).is_some(), "{image}: {r}");
    let stamp = d.block("stamp").unwrap();
    assert_eq!((stamp.xref_status, stamp.entities.iter().count()), (cadcraft_engine::doc::XrefStatus::Loaded, 2), "{r}");
    let shown = stamp.entities.iter().find_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.path.clone()) } else { None }).unwrap();
    assert!(d.rasters.get(&shown).is_some(), "the xref's picture {shown}: {r}");
    assert_eq!(r["notes"].as_array().unwrap().iter().filter(|n| n.as_str().unwrap().contains("instead")).count(), 0, "{r}");
    // Saved and opened again they are still found.
    run(&mut s, "qsave", json!({}));
    let job = s.state().unwrap().path.clone().unwrap();
    run(&mut s, "open", json!({ "path": job }));
    let d = s.doc().unwrap();
    assert!(d.rasters.get(&image).is_some());
    assert_eq!(d.block("stamp").unwrap().xref_status, cadcraft_engine::doc::XrefStatus::Loaded);
}

/// The layers of an xref on the sheet keep the settings the template has for them, also when the xref has to get
/// another name here.
#[test]
fn the_layers_of_an_xref_keep_the_templates_settings() {
    hooks();
    // The second is a generated name: where it is taken, the template's gets another.
    for (name, taken) in [("title", false), ("$TD_AUDIT_GENERATED_(1)", true)] {
        let dir = TempDir::new("layout-template-xref-layers");
        let mut title = Session::new();
        for layer in ["Guides", "Frame", "Text"] {
            run(&mut title, "layer.new", json!({ "name": layer, "color": 1, "current": true }));
            run(&mut title, "line", json!({ "points": [[0, 0], [9, 9]] }));
        }
        save(&mut title, &dir, "title.dxf");
        let mut office = Session::new();
        let path = save(&mut office, &dir, "office.dxf");
        let viewport = run(&mut office, "layout.new", json!({ "name": "A1" }))["viewport"].clone();
        run(&mut office, "layout.set", json!({ "name": "A1" }));
        run(&mut office, "xattach", json!({ "path": "title.dxf", "name": name }));
        run(&mut office, "linetype", json!({ "load": "HIDDEN" }));
        run(&mut office, "layer.set", json!({ "name": format!("{name}|Guides"), "frozen": true }));
        run(&mut office, "layer.set", json!({ "name": format!("{name}|Frame"), "color": 6, "linetype": "HIDDEN" }));
        run(&mut office, "viewport.set", json!({ "handle": viewport, "freeze": [format!("{name}|Text")] }));
        // A note on the sheet that sits on one of the xref's layers.
        let note = run(&mut office, "line", json!({ "points": [[1, 1], [2, 2]] }));
        let note = note["handle"].as_str().or_else(|| note["handles"][0].as_str()).unwrap().to_string();
        let xdata = json!({ "DEMOAPP": [[1003, format!("{name}|Frame")]] });
        run(&mut office, "properties.set", json!({ "handles": [note], "layer": format!("{name}|Frame"), "xdata": xdata }));
        run(&mut office, "qsave", json!({}));

        let mut s = Session::new();
        save(&mut s, &dir, "job.dxf");
        if taken {
            run(&mut s, "xattach", json!({ "path": "title.dxf", "name": name }));
        }
        let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A1"] }));
        let d = s.doc().unwrap();
        let l = d.layout("A1").unwrap();
        let xref = l.entities.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).unwrap();
        assert_eq!(xref != name, taken, "{r}");
        let layer = |x: &str, n: &str| d.layer(&format!("{x}|{n}")).unwrap_or_else(|| panic!("{x}|{n}: {r}")).clone();
        assert!(layer(&xref, "Guides").frozen);
        let frame = layer(&xref, "Frame");
        assert_eq!((frame.color, frame.linetype.as_str()), (cadcraft_engine::doc::color::Color::Index(6), "HIDDEN"));
        assert!(d.linetype("HIDDEN").is_some());
        let of_sheet = l.entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(&v.frozen_layers) } else { None });
        assert_eq!(of_sheet.flatten().collect::<Vec<_>>(), [&format!("{xref}|Text")]);
        // The object follows the layer's name, so it keeps the template's settings for it.
        let on_layer = l.entities.iter().find_map(|e| matches!(e.kind, EntityKind::Line(_)).then(|| e.common.layer.clone())).unwrap();
        assert_eq!(on_layer, format!("{xref}|Frame"), "{r}");
        let in_xdata: Vec<_> = l.entities.iter().flat_map(|e| e.common.xdata.iter()).filter(|t| t.code == 1003).map(|t| t.value.clone()).collect();
        assert_eq!(in_xdata, [format!("{xref}|Frame")], "{r}");
        if taken {
            assert!(!layer(name, "Guides").frozen, "this drawing's own xref keeps its settings");
        }
    }
}

/// What a file keeps for an attribute is copied after the xrefs' layers are renamed, so its XDATA
/// follows them.
#[test]
fn an_attributes_kept_xdata_follows_a_renamed_xrefs_layers() {
    use cadcraft_engine::doc::foreign::ForeignExtra;
    hooks();
    // A generated name: where it is taken, the template's gets another.
    let name = "$TD_AUDIT_GENERATED_(1)";
    let frame = format!("{name}|Frame");
    let dir = TempDir::new("layout-template-attrib-xdata");
    let mut title = Session::new();
    run(&mut title, "layer.new", json!({ "name": "Frame", "current": true }));
    run(&mut title, "line", json!({ "points": [[0, 0], [9, 9]] }));
    save(&mut title, &dir, "title.dxf");
    let mut office = Session::new();
    save(&mut office, &dir, "office.dxf");
    let tag = run(&mut office, "attdef", json!({ "tag": "PROJECT", "prompt": "Project", "default": "-", "at": [0, 0], "height": 2 }));
    run(&mut office, "block", json!({ "name": "TAGGED", "base": [0, 0], "handles": [tag["handle"]], "keep": "delete" }));
    run(&mut office, "layout.new", json!({ "name": "A1", "viewport": false }));
    run(&mut office, "layout.set", json!({ "name": "A1" }));
    run(&mut office, "xattach", json!({ "path": "title.dxf", "name": name }));
    let insert = run(&mut office, "insert", json!({ "name": "TAGGED", "at": [50, 20], "attribs": { "PROJECT": "Bridge" } }));
    let mut src = office.doc().unwrap().clone();
    let group = |code, value: &str| RawTag { code, value: value.into() };
    let kept = ForeignExtra { xdata: vec![group(1001, "DEMOAPP"), group(1003, &frame), group(1000, &frame)], ..Default::default() };
    let key = |insert: &str| ("ATTRIB".to_string(), format!("{insert}/PROJECT/0"));
    std::sync::Arc::make_mut(&mut src.foreign).records.insert(key(insert["handle"].as_str().unwrap()), kept);
    let path = dir.file("tagged.dxf", cadcraft_io::write(&src, "tagged.dxf").unwrap());

    let mut s = Session::new();
    save(&mut s, &dir, "job.dxf");
    run(&mut s, "xattach", json!({ "path": "title.dxf", "name": name }));
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A1"] }));
    let d = s.doc().unwrap();
    let inserts = of_kind(d.layout("A1").unwrap(), |k| matches!(k, EntityKind::Insert(_)));
    let block = |e: &Entity| if let EntityKind::Insert(i) = &e.kind { i.block.clone() } else { String::new() };
    let xref = inserts.iter().map(|e| block(e)).find(|b| b != "TAGGED").unwrap();
    assert_ne!(xref, name, "{r}");
    let tagged = inserts.iter().find(|e| block(e) == "TAGGED").unwrap();
    let xdata = &d.foreign.records[&key(&tagged.handle.hex())].xdata;
    let of = |code| xdata.iter().find(|t| t.code == code).map(|t| t.value.as_str());
    assert_eq!(of(1003), Some(format!("{xref}|Frame").as_str()), "{r}");
    assert_eq!(of(1000), Some(frame.as_str()), "text stays as written");
}

/// A damaged file with two layouts of one name gives both, each once.
#[test]
fn two_layouts_of_one_name_both_come() {
    hooks();
    let dir = TempDir::new("layout-template-twice");
    let mut two = Session::new();
    for (name, x) in [("One", 3), ("Two", 7)] {
        run(&mut two, "layout.new", json!({ "name": name }));
        run(&mut two, "layout.set", json!({ "name": name }));
        run(&mut two, "line", json!({ "points": [[0, 0], [x, 0]] }));
    }
    let path = save(&mut two, &dir, "two.dxf");
    let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(&path, text.replace("\nTwo\n", "\nOne\n").replace("\r\nTwo\r\n", "\r\nOne\r\n")).unwrap();
    let mut s = Session::new();
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": "One" }));
    let d = s.doc().unwrap();
    let ends = |n: &str| -> Vec<f64> {
        d.layout(n).unwrap().entities.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.x) } else { None }).collect()
    };
    // As opening the file shows them: what both hold is read onto the first.
    assert_eq!((ends("One"), ends("One (2)")), (vec![3.0, 7.0], vec![]), "{r}");
    assert_eq!(r["layouts"].as_array().unwrap().len(), 2, "{r}");
    // Without names every layout of the file comes, these two once each as well.
    let r = run(&mut Session::new(), "layout.template", json!({ "path": path }));
    assert_eq!(r["layouts"].as_array().unwrap().iter().filter(|l| l["from"] == "One").count(), 2, "{r}");
}

/// In a title block that comes along, a hatch and a dimension stay attached to the block's own objects.
#[test]
fn a_hatch_and_a_dimension_in_a_block_keep_their_objects() {
    hooks();
    let dir = TempDir::new("layout-template-block-links");
    let mut t = Session::new();
    let edge = run(&mut t, "circle", json!({ "center": [0, 0], "radius": 5 }))["handle"].clone();
    let hatch = run(&mut t, "hatch", json!({ "pattern": "ANSI31", "handles": [edge] }))["handle"].clone();
    let line = run(&mut t, "line", json!({ "points": [[10, 0], [40, 0]] }))["handles"][0].clone();
    let dim = run(&mut t, "dimlinear", json!({ "object": line, "at": [25, 10] }))["handle"].clone();
    run(&mut t, "block", json!({ "name": "TB", "base": [0, 0], "handles": [edge, hatch, line, dim], "keep": "delete" }));
    run(&mut t, "layout.new", json!({ "name": "Sheet" }));
    run(&mut t, "layout.set", json!({ "name": "Sheet" }));
    run(&mut t, "insert", json!({ "name": "TB", "at": [20, 20] }));
    let path = save(&mut t, &dir, "links.dxf");

    // More objects than the file has, so that no copy gets a handle the file uses.
    let mut s = Session::new();
    (0..200).for_each(|i| drop(run(&mut s, "circle", json!({ "center": [i, 0], "radius": 1 }))));
    run(&mut s, "layout.template", json!({ "path": path, "layouts": ["Sheet"] }));
    let b = s.doc().unwrap().block("TB").unwrap().clone();
    let (mut hatches, mut dims) = (0, 0);
    for e in b.entities.iter() {
        match &e.kind {
            EntityKind::Hatch(h) => {
                hatches += 1;
                let of = h.loops.iter().flat_map(|l| &l.sources).map(|h| b.entities.get(*h)).collect::<Vec<_>>();
                assert!(h.associative && !of.is_empty(), "{h:?}");
                assert!(of.iter().all(|e| e.is_some_and(|e| matches!(e.kind, EntityKind::Circle(_)))), "{of:?}");
            }
            EntityKind::Dimension(dm) => {
                dims += 1;
                assert!(!dm.assoc.is_empty(), "{dm:?}");
                let on_line = |h| b.entities.get(h).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)));
                assert!(dm.assoc.iter().all(|a| on_line(a.handle)), "{dm:?}");
            }
            _ => {}
        }
    }
    assert_eq!((hatches, dims), (1, 1));
}

/// A room label drawn on the sheet itself goes on measuring its outline, which came along too. A block of the same name
/// here whose area attribute is another one is refused, as INSERT and IMPORT refuse it.
#[test]
fn a_room_label_on_the_sheet_follows_its_outline() {
    hooks();
    let dir = TempDir::new("layout-template-room");
    let metres = |s: &mut Session| drop(run(s, "setvar", json!({ "name": "INSUNITS", "value": 6 })));
    let area = |s: &Session, layout: &str| -> Vec<String> {
        let labels =
            s.doc().unwrap().layout(layout).unwrap().entities.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None });
        labels.flat_map(|i| &i.attribs).filter(|a| a.tag == "AREA").map(|a| a.text.value.clone()).collect()
    };
    let mut t = Session::new();
    metres(&mut t);
    run(&mut t, "layout.new", json!({ "name": "Sheet" }));
    run(&mut t, "layout.set", json!({ "name": "Sheet" }));
    let room = run(&mut t, "pline", json!({ "points": [[0, 0], [5, 0], [5, 4], [0, 4]], "closed": true }));
    let outline = room["handle"].as_str().or_else(|| room["handles"][0].as_str()).unwrap().to_string();
    run(&mut t, "roomtag", json!({ "block": "Starter", "height": 0.3, "outline": outline }));
    let shown = area(&t, "Sheet");
    assert!(shown.len() == 1 && shown[0].starts_with("20"), "{shown:?}");
    let path = save(&mut t, &dir, "rooms.dxf");

    // More objects than the file has, so that no copy gets a handle the file uses.
    let mut s = Session::new();
    metres(&mut s);
    (0..200).for_each(|i| drop(run(&mut s, "circle", json!({ "center": [i, 0], "radius": 1 }))));
    run(&mut s, "layout.template", json!({ "path": path, "layouts": ["Sheet"] }));
    assert_eq!(area(&s, "Sheet"), shown);
    let outline = s.doc().unwrap().layout("Sheet").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().handle;
    run(&mut s, "layout.set", json!({ "name": "Sheet" }));
    run(&mut s, "scale", json!({ "handles": [outline.hex()], "base": [0, 0], "factor": 2 }));
    assert!(area(&s, "Sheet")[0].starts_with("80"), "{:?}", area(&s, "Sheet"));

    let block = t
        .doc()
        .unwrap()
        .layout("Sheet")
        .unwrap()
        .entities
        .iter()
        .find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None });
    let mut s = Session::new();
    let other = run(&mut s, "attdef", json!({ "tag": "AREA", "prompt": "Area", "default": "0 ft²", "at": [0, 0], "height": 2 }))["handle"].clone();
    run(&mut s, "block", json!({ "name": block, "base": [0, 0], "handles": [other], "keep": "delete" }));
    let before = names(s.doc().unwrap());
    let refused = s.execute("layout.template", &json!({ "path": path, "layouts": ["Sheet"] }));
    assert!(refused.is_err() && names(s.doc().unwrap()) == before, "{refused:?}");
}

/// A text another program typed over the area of a room label stays, and the command says that the label no longer
/// follows its outline. A label like that on a sheet that is not asked for is not reported.
#[test]
fn an_area_another_program_typed_on_a_room_label_stays_and_is_reported() {
    hooks();
    let dir = TempDir::new("layout-template-typed");
    let areas = |s: &Session| -> Vec<String> {
        let sheet = &s.doc().unwrap().layout("Sheet").unwrap().entities;
        let labels = sheet.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None });
        labels.flat_map(|i| &i.attribs).filter(|a| a.tag == "AREA").map(|a| a.text.value.clone()).collect()
    };
    let mut t = Session::new();
    run(&mut t, "setvar", json!({ "name": "INSUNITS", "value": 6 }));
    run(&mut t, "layout.new", json!({ "name": "Other" }));
    run(&mut t, "layout.new", json!({ "name": "Sheet" }));
    run(&mut t, "layout.set", json!({ "name": "Sheet" }));
    for (x, width) in [(0, 5), (10, 3)] {
        let room = run(&mut t, "pline", json!({ "points": [[x, 0], [x + width, 0], [x + width, 4], [x, 4]], "closed": true }));
        let outline = room["handle"].as_str().or_else(|| room["handles"][0].as_str()).unwrap().to_string();
        run(&mut t, "roomtag", json!({ "block": "Starter", "height": 0.3, "outline": outline }));
    }
    let shown = areas(&t);
    let path = save(&mut t, &dir, "rooms.dxf");
    let text = std::fs::read_to_string(&path).unwrap();
    let typed: Vec<&str> = text.split('\n').map(|l| if l.trim_end() == shown[0] { "TBD" } else { l }).collect();
    std::fs::write(&path, typed.join("\n")).unwrap();

    let mut s = Session::new();
    run(&mut s, "setvar", json!({ "name": "INSUNITS", "value": 6 }));
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["Sheet"] }));
    assert_eq!(areas(&s), ["TBD", shown[1].as_str()], "only the typed one is kept");
    let said = |r: &Value| r["notes"].as_array().unwrap().iter().filter(|n| n.as_str().is_some_and(|n| n.contains("room label"))).count();
    assert_eq!(said(&r), 1, "{r}");
    let other = run(&mut Session::new(), "layout.template", json!({ "path": path, "layouts": ["Other"] }));
    assert_eq!(said(&other), 0, "{other}");
    // It no longer follows its outline; the other one does.
    let rooms: Vec<String> = s
        .doc()
        .unwrap()
        .layout("Sheet")
        .unwrap()
        .entities
        .iter()
        .filter(|e| matches!(e.kind, EntityKind::LwPolyline(_)))
        .map(|e| e.handle.hex())
        .collect();
    run(&mut s, "layout.set", json!({ "name": "Sheet" }));
    run(&mut s, "scale", json!({ "handles": rooms, "base": [0, 0], "factor": 2 }));
    let after = areas(&s);
    assert!(after[0] == "TBD" && after[1].starts_with("48"), "{after:?}");
}

/// Layouts whose names differ only in letter case are asked for by their own spelling: ticking one brings that one.
#[test]
fn layouts_named_in_other_letter_case_come_as_asked() {
    hooks();
    let dir = TempDir::new("layout-template-case");
    let mut two = Session::new();
    for (name, x) in [("Sheet", 3), ("Other", 7)] {
        run(&mut two, "layout.new", json!({ "name": name }));
        run(&mut two, "layout.set", json!({ "name": name }));
        run(&mut two, "line", json!({ "points": [[0, 0], [x, 0]] }));
    }
    let path = save(&mut two, &dir, "case.dxf");
    let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(&path, text.replace("\nOther\n", "\nSHEET\n").replace("\r\nOther\r\n", "\r\nSHEET\r\n")).unwrap();
    let listed = run(&mut Session::new(), "layout.template", json!({ "path": path, "list": true }));
    let listed: Vec<&str> = listed["layouts"].as_array().unwrap().iter().filter_map(|l| l["name"].as_str()).collect();
    assert_eq!(listed[listed.len() - 2..], ["Sheet", "SHEET"], "the file keeps both: {listed:?}");
    for (asked, line) in [(json!(["SHEET"]), 7.0), (json!(["Sheet"]), 3.0), (json!("SHEET"), 7.0), (json!("Sheet"), 3.0)] {
        let mut s = Session::new();
        let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": asked }));
        let added = r["layouts"].as_array().unwrap();
        assert_eq!(added.len(), 1, "{asked}: {r}");
        let name = added[0]["name"].as_str().unwrap();
        let ends: Vec<f64> = s
            .doc()
            .unwrap()
            .layout(name)
            .unwrap()
            .entities
            .iter()
            .filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.x) } else { None })
            .collect();
        assert_eq!(ends, vec![line], "{asked}: {r}");
    }
}

/// A reference whose file is gone from the template's folder shows this drawing's file of the same
/// name, as any reference does, and the command says so.
#[test]
fn a_file_of_the_same_name_shown_instead_is_reported() {
    hooks();
    let dir = TempDir::new("layout-template");
    std::fs::create_dir_all(dir.path_str("office")).unwrap();
    std::fs::create_dir_all(dir.path_str("job")).unwrap();
    let mut stamp = Session::new();
    run(&mut stamp, "circle", json!({ "center": [0, 0], "radius": 3 }));
    let gone = save(&mut stamp, &dir, "office/stamp.dxf");
    save(&mut stamp, &dir, "job/stamp.dxf");
    let mut office = Session::new();
    let path = save(&mut office, &dir, "office/office.dxf");
    run(&mut office, "layout.set", json!({ "name": "Layout1" }));
    run(&mut office, "xattach", json!({ "path": "stamp.dxf" }));
    run(&mut office, "qsave", json!({}));
    std::fs::remove_file(gone).unwrap();
    let mut s = Session::new();
    save(&mut s, &dir, "job/job.dxf");
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["Layout1"] }));
    let reported = |r: &Value| r["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().starts_with("stamp.dxf: not found"));
    assert!(reported(&r), "{r}");
    // Not where this drawing's own block of that name is what the layout shows.
    let mut own = Session::new();
    let circle = run(&mut own, "circle", json!({ "center": [0, 0], "radius": 1 }))["handle"].clone();
    run(&mut own, "block", json!({ "name": "stamp", "base": [0, 0], "handles": [circle] }));
    save(&mut own, &dir, "job/own.dxf");
    let r = run(&mut own, "layout.template", json!({ "path": path, "layouts": ["Layout1"] }));
    assert!(!reported(&r), "{r}");
}

/// Where this drawing keeps its own block, one that only the file's block used still comes along, but what it shows
/// is not on the sheet: no note says that a file is shown instead for it.
#[test]
fn a_file_shown_instead_is_not_reported_for_a_block_nothing_shows() {
    hooks();
    cadcraft_engine::cmd::file::set_image_decoder(|bytes| cadcraft_io::raster::decode(bytes).map_err(|e| e.to_string()));
    let dir = TempDir::new("layout-template");
    std::fs::create_dir_all(dir.path_str("office")).unwrap();
    std::fs::create_dir_all(dir.path_str("job")).unwrap();
    let logo = cadcraft_io::raster::encode_png(&cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap()).unwrap();
    dir.file("job/logo.png", &logo);
    let mut office = Session::new();
    let path = save(&mut office, &dir, "office/office.dxf");
    dir.file("office/logo.png", &logo);
    let last = |s: &Session| s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    run(&mut office, "imageattach", json!({ "path": "logo.png", "at": [0, 0], "width": 10 }));
    let image = last(&office);
    run(&mut office, "block", json!({ "name": "CHILD", "base": [0, 0], "handles": [image], "keep": "delete" }));
    run(&mut office, "insert", json!({ "name": "CHILD", "at": [0, 0] }));
    let child = last(&office);
    run(&mut office, "block", json!({ "name": "PARENT", "base": [0, 0], "handles": [child], "keep": "delete" }));
    run(&mut office, "layout.set", json!({ "name": "Layout1" }));
    run(&mut office, "insert", json!({ "name": "PARENT", "at": [0, 0] }));
    run(&mut office, "qsave", json!({}));
    std::fs::remove_file(dir.path_str("office/logo.png")).unwrap();
    let reported = |r: &Value| r["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().starts_with("logo.png: not found"));

    let mut plain = Session::new();
    save(&mut plain, &dir, "job/job.dxf");
    let r = run(&mut plain, "layout.template", json!({ "path": path, "layouts": ["Layout1"] }));
    assert!(reported(&r), "the picture is shown where the block comes along: {r}");

    let mut own = Session::new();
    let circle = run(&mut own, "circle", json!({ "center": [0, 0], "radius": 1 }))["handle"].clone();
    run(&mut own, "block", json!({ "name": "PARENT", "base": [0, 0], "handles": [circle] }));
    save(&mut own, &dir, "job/own.dxf");
    let r = run(&mut own, "layout.template", json!({ "path": path, "layouts": ["Layout1"] }));
    assert!(own.doc().unwrap().block("CHILD").is_some(), "{r}");
    assert!(!reported(&r), "{r}");
}

/// A drawing with no room for the layout's group gets the layout without it, and is told so.
#[test]
fn a_group_there_is_no_room_for_is_reported() {
    use cadcraft_engine::doc::Group;
    hooks();
    let dir = TempDir::new("layout-template");
    let path = save(&mut office(), &dir, "office.dxf");
    let mut s = Session::new();
    let own = run(&mut s, "line", json!({ "points": [[0, 0], [1, 0]] }))["handles"][0].clone();
    let own = cadcraft_engine::doc::Handle::parse_hex(own.as_str().unwrap()).unwrap();
    let group = |i| Group { name: format!("Full{i}"), description: String::new(), selectable: true, members: vec![own] };
    s.doc_mut().unwrap().groups.extend((0..100_000).map(group));

    let mark = s.log_mark();
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A1 Sheet"] }));
    assert!(s.doc().unwrap().layout("A1 Sheet").is_some(), "the layout comes all the same");
    // Only SCREWS: the file's other group reaches into model space, so it never comes along.
    let notes = r["notes"].as_array().unwrap();
    assert!(notes.len() == 1 && notes[0].as_str().unwrap().contains("1 group"), "{notes:?}");
    assert!(s.log_since(mark).iter().any(|l| notes[0] == l.as_str()), "said on the command line too");

    // A layout without groups has nothing to report.
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A3 Sheet"] }));
    assert_eq!(r["notes"], json!([]));
}

/// A text and an attribute whose value a program keeps up to date (a field) keep the field, and
/// the geometric constraints among the layout's objects come too. Dimensional ones, whose
/// parameters are the file's, are left out and reported.
#[test]
fn fields_and_geometric_constraints_come_along() {
    use cadcraft_engine::doc::ConstraintKind;
    use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
    hooks();
    let mut office = office();
    run(&mut office, "layout.set", json!({ "name": "A3 Sheet" }));
    let line = |s: &mut Session, y: f64| run(s, "line", json!({ "points": [[0, y], [9, y + 0.5]] }))["handles"][0].clone();
    let (a, b) = (line(&mut office, 20.0), line(&mut office, 30.0));
    run(&mut office, "geomconstraint", json!({ "type": "parallel", "h1": a, "h2": b }));
    let insert = run(&mut office, "insert", json!({ "name": "TB", "at": [50, 20], "attribs": { "PROJECT": "Bridge" } }))["handle"].clone();
    let text = run(&mut office, "text", json!({ "at": [5, 5], "height": 2, "text": "today" }))["handle"].clone();
    let handle = |v: &Value| Handle::parse_hex(v.as_str().unwrap()).unwrap();
    let mut src = office.doc().unwrap().clone();
    let mut length = src.constraints[0].clone();
    length.id += 1;
    length.kind = ConstraintKind::Radius;
    src.constraints.push(length);
    let f = std::sync::Arc::make_mut(&mut src.foreign);
    let mut field = |root: u64, owner: Handle, code: &str, names: Option<Handle>| {
        let tag = |code, value: &str| RawTag { code, value: value.into() };
        let hex = |n: u64| Handle(root + n).hex();
        let mut object = |n: u64, kind: &str, tags| f.objects.push(ForeignObject { handle: Handle(root + n), kind: kind.into(), tags });
        object(0, "DICTIONARY", vec![tag(5, &hex(0)), tag(330, &owner.hex()), tag(100, "AcDbDictionary"), tag(3, "ACAD_FIELD"), tag(360, &hex(1))]);
        object(1, "DICTIONARY", vec![tag(5, &hex(1)), tag(330, &hex(0)), tag(100, "AcDbDictionary"), tag(3, "TEXT"), tag(360, &hex(2))]);
        let mut tags = vec![tag(5, &hex(2)), tag(330, &hex(1)), tag(100, "AcDbField"), tag(1, "_text"), tag(2, code)];
        tags.extend(names.map(|h| tag(331, &h.hex())));
        object(2, "FIELD", tags);
        ForeignExtra { xdict: Some(Handle(root)), ..Default::default() }
    };
    let on_text = field(0x9000, handle(&text), "AcVar Date", None);
    let on_attribute = field(0x9100, Handle(0x9200), "AcVar Project", None);
    // The attribute's definition, in the block, has a field that names the text on the sheet.
    let definition = src.blocks["TB"].entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    let on_definition = field(0x9300, definition, "AcObjProp", Some(handle(&text)));
    f.entities.insert(definition, on_definition);
    f.entities.insert(handle(&text), on_text);
    // An attribute is no entity of the drawing: its handle in the file (0x9200) names this record.
    let attribute = ("ATTRIB".to_string(), format!("{}/PROJECT/0", handle(&insert).hex()));
    f.targets.insert(Handle(0x9200), attribute.clone());
    f.records.insert(attribute, on_attribute);

    // Into a drawing of its own, then through a file: what is kept must be fit to save.
    let dir = TempDir::new("layout-template");
    let bytes = cadcraft_io::write(&src, "fields.dxf").unwrap();
    let path = dir.file("fields.dxf", &bytes);
    let mut s = Session::new();
    let r = run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A3 Sheet"] }));
    let d = s.doc().unwrap();
    assert_eq!(d.constraints.len(), 1);
    let l = d.layout("A3 Sheet").unwrap();
    assert!(d.constraints[0].refs.iter().all(|r| l.entities.contains(r.handle)));
    let fields = |d: &Drawing| {
        let l = d.layout("A3 Sheet").unwrap();
        let of = |root: Option<Handle>| {
            let tree = d.foreign.tree(root.expect("a dictionary"));
            let field = d.foreign.objects.iter().find(|o| o.kind == "FIELD" && tree.contains(&o.handle)).expect("its field");
            field.tags.iter().find(|t| t.code == 2).unwrap().value.clone()
        };
        let text = of_kind(l, |k| matches!(k, EntityKind::Text(_)))[0].handle;
        let insert = of_kind(l, |k| matches!(k, EntityKind::Insert(_)))[0].handle;
        let key = ("ATTRIB".to_string(), format!("{}/PROJECT/0", insert.hex()));
        [of(d.foreign.entities[&text].xdict), of(d.foreign.records[&key].xdict)]
    };
    assert_eq!(fields(d), ["AcVar Date", "AcVar Project"]);
    let again = cadcraft_io::read(&cadcraft_io::write(d, "job.dxf").unwrap(), "job.dxf").unwrap();
    assert_eq!(fields(&again), ["AcVar Date", "AcVar Project"]);
    for d in [d, &again] {
        let text = of_kind(d.layout("A3 Sheet").unwrap(), |k| matches!(k, EntityKind::Text(_)))[0].handle;
        let definition = d.block("TB").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
        let tree = d.foreign.tree(d.foreign.entities[&definition].xdict.expect("a dictionary"));
        let field = d.foreign.objects.iter().find(|o| o.kind == "FIELD" && tree.contains(&o.handle)).unwrap();
        assert_eq!(field.tags.iter().find(|t| t.code == 331).unwrap().value, text.hex(), "the text's copy");
    }
    let left_out = r["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().starts_with("Dimensional constraints left out: 1"));
    assert!(left_out, "{r}");
}

/// A table that shows a field brings its content object (a second copy of its cells) along for it,
/// and an edit of the copied table reaches that object.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn the_content_of_a_table_with_a_field_follows_its_copy() {
    let (mut d, copy) = copied_table_with_a_field(["today", "beta"], cadcraft_io::Version::R2018);
    let has = |d: &Drawing, text: &str| table_content(d).iter().any(|t| t.code == 1 && t.value == text);
    assert!(has(&d, "beta"));
    let again = saved_with(&mut d, copy, ["today", "NEW"]);
    assert!(has(&again, "NEW") && has(&again, "today") && !has(&again, "beta"));
}

/// A text written into the object of a table from an older template has the form of that file, not
/// that of the drawing the table is in now.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn the_content_of_a_table_from_an_older_template_keeps_its_form() {
    use cadcraft_io::Version;
    // The groups of the value, up to its end mark.
    let forms: [(Version, &[(i32, &str)]); 2] =
        [(Version::R2004, &[(90, "4"), (1, "NEW")]), (Version::R2018, &[(93, "0"), (90, "4"), (1, "NEW"), (94, "0"), (300, ""), (302, "")])];
    for (version, form) in forms {
        let (mut d, copy) = copied_table_with_a_field(["", ""], version);
        assert!(!table_content(&d).iter().any(|t| t.code == 300 && t.value == "VALUE"));
        let again = saved_with(&mut d, copy, ["", "NEW"]);
        let content = table_content(&again);
        let value = content.iter().position(|t| t.code == 300 && t.value == "VALUE").expect("the new text");
        let groups: Vec<(i32, &str)> = content[value + 1..].iter().take_while(|t| t.code != 304).map(|t| (t.code, t.value.as_str())).collect();
        assert_eq!(groups, form, "{version:?}");
    }
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn table_content(d: &Drawing) -> &[RawTag] {
    &d.foreign.objects.iter().find(|o| o.kind == "TABLECONTENT").expect("a content object").tags
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn set_texts(d: &mut Drawing, table: Handle, texts: [&str; 2]) {
    d.modify_entity(table, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.cells[0].iter_mut().zip(texts).for_each(|(c, text)| c.text = text.into());
        }
    })
    .unwrap();
}

/// The drawing saved and opened again with `texts` in the row of `table`.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn saved_with(d: &mut Drawing, table: Handle, texts: [&str; 2]) -> Drawing {
    set_texts(d, table, texts);
    cadcraft_io::read(&cadcraft_io::write(d, "job.dxf").unwrap(), "job.dxf").unwrap()
}

/// A new drawing with the sheet of a template saved as `version`, and the table on it: one row of
/// `texts` and a field.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn copied_table_with_a_field(texts: [&str; 2], version: cadcraft_io::Version) -> (Drawing, Handle) {
    use cadcraft_engine::doc::foreign::ForeignObject;
    use cadcraft_engine::doc::{Common, Table, TableCell};
    hooks();
    let cell = |text: &str| TableCell { text: text.into(), ..TableCell::default() };
    let mut src = office().doc().unwrap().clone();
    let table = Table { row_heights: vec![5.0], col_widths: vec![20.0; 2], cells: vec![vec![cell("today"), cell("beta")]], ..Table::default() };
    src.add(&Space::Paper("A3 Sheet".into()), Common::default(), EntityKind::Table(table)).unwrap();
    // A table has the object once it was in a DWG.
    let mut src = cadcraft_io::read(&cadcraft_io::write(&src, "t.dwg").unwrap(), "t.dwg").unwrap();
    let f = std::sync::Arc::make_mut(&mut src.foreign);
    let content = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").expect("a content object");
    let list = content.tags.iter().position(|t| t.value == "AcDbFormattedTableData").unwrap();
    let tag = |code, value: &str| RawTag { code, value: value.into() };
    content.tags.splice(list - 1..list, [tag(92, "1"), tag(360, "F0001")]);
    let tags = vec![tag(5, "F0001"), tag(330, &content.handle.hex()), tag(100, "AcDbField"), tag(1, "_text"), tag(2, "AcVar Date")];
    f.objects.push(ForeignObject { handle: Handle(0xF0001), kind: "FIELD".into(), tags });

    let table = src.layout("A3 Sheet").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    set_texts(&mut src, table, texts);

    let dir = TempDir::new("layout-template-table");
    let opts = cadcraft_io::SaveOptions { version: Some(version), ..cadcraft_io::SaveOptions::default() };
    let path = dir.file("table.dxf", cadcraft_io::write_with(&src, "table.dxf", &opts).unwrap());
    let mut s = Session::new();
    run(&mut s, "layout.template", json!({ "path": path, "layouts": ["A3 Sheet"] }));
    let d = s.doc().unwrap().clone();
    let copy = of_kind(d.layout("A3 Sheet").unwrap(), |k| matches!(k, EntityKind::Table(_)))[0].handle;
    (d, copy)
}
