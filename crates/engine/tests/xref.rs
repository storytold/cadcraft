//! External references (#525): XATTACH and -XREF on real DXF files in a temporary folder —
//! loading with `xref|name` symbols, saving only the reference, reopening, Reload/Unload/Detach/
//! Path, Bind and XBIND, overlays, missing files, circular and deeply nested references.

use std::path::Path;
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::geom::{Bounds2, Vec3};
use cadcraft_engine::doc::{
    ArrayKind, Block, Circle, Common, DimStyle, Drawing, Entity, EntityKind, Handle, Insert, Layer, Leader, Line, Linetype, MAX_BLOCK_DEPTH, MLeader,
    MLeaderStyle, RawTag, Space, Table, TableCell, TableStyle, TextStyle, Viewport, XrefStatus,
};
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

thread_local! {
    static CHILD_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn hooks() {
    set_io(IoHooks {
        read: |b, name| {
            if Path::new(name).ends_with("shared.dxf") {
                CHILD_READS.set(CHILD_READS.get() + 1);
            }
            cadcraft_io::read(b, name).map_err(|e| e.to_string())
        },
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
}

/// A fresh folder for one test, removed when the test ends.
fn folder(tag: &str) -> TempDir {
    TempDir::new(&format!("xref-{tag}"))
}

fn save(d: &Drawing, path: &Path) {
    cadcraft_io::dwg_worker::allow_in_process();
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
}

fn line(d: &mut Drawing, layer: &str, a: (f64, f64), b: (f64, f64)) {
    let h = d.new_handle();
    let mut e = Entity::new(h, EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }));
    e.common.layer = layer.into();
    d.model.push(e);
}

fn insert(block: &str, x: f64) -> EntityKind {
    EntityKind::Insert(Insert {
        block: block.into(),
        insert: Vec3::new(x, 0.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    })
}

/// A site plan: a red line on layer Walls and a reference to its block Tree (a circle).
fn site() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Walls".into(), color: Color::Index(1), ..Layer::default() });
    line(&mut d, "Walls", (0.0, 0.0), (10.0, 0.0));
    let mut tree = Block::new("Tree");
    tree.entities.push(Entity::new(Handle(0x50), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    d.blocks.insert("Tree".into(), Arc::new(tree));
    let h = d.new_handle();
    d.model.push(Entity::new(h, insert("Tree", 5.0)));
    d
}

/// A drawing with an xref named after `path`'s stem (as attach or overlay) placed at 0,0.
fn host_with(xrefs: &[(&str, bool)]) -> Drawing {
    let mut d = Drawing::new_metric();
    for (path, overlay) in xrefs {
        let name = Path::new(path).file_stem().unwrap().to_string_lossy().into_owned();
        let mut b = Block::new(&name);
        b.xref_path = Some(path.to_string());
        b.xref_overlay = *overlay;
        d.blocks.insert(name.clone(), Arc::new(b));
        let h = d.new_handle();
        d.model.push(Entity::new(h, insert(&name, 0.0)));
    }
    d
}

fn open(s: &mut Session, path: &Path) {
    s.execute("open", &json!({ "path": path.to_string_lossy() })).unwrap();
}

fn status(s: &Session, name: &str) -> Option<XrefStatus> {
    s.doc().unwrap().block(name).map(|b| b.xref_status)
}

fn objects(s: &Session, name: &str) -> usize {
    s.doc().unwrap().block(name).map_or(0, |b| b.entities.len())
}

fn has_layer(s: &Session, name: &str) -> bool {
    s.doc().unwrap().layer(name).is_some()
}

#[test]
fn attach_loads_the_file_and_saving_keeps_only_the_reference() {
    hooks();
    let dir = folder("attach");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    open(&mut s, &host);

    // A path relative to the host drawing's folder, placed at 100,0.
    let r = s.execute("xattach", &json!({ "path": "site.dxf", "at": [100, 0] })).unwrap();
    assert_eq!(r["name"], "site");
    assert_eq!(status(&s, "site"), Some(XrefStatus::Loaded));
    assert_eq!(objects(&s, "site"), 2, "the site's model space");
    let d = s.doc().unwrap();
    assert_eq!(d.layer("site|Walls").map(|l| l.color), Some(Color::Index(1)), "layers come prefixed");
    assert!(d.block("site|Tree").is_some(), "its blocks too");
    let ext = d.extents(&cadcraft_engine::doc::Space::Model);
    assert!(ext.max.x >= 110.0 - 1e-9, "the xref is drawn where it was placed: {ext:?}");

    // Saved: the xref block with its path and no objects, and none of its symbols but its layers
    // (their settings in the host are the host's, #886).
    s.execute("qsave", &json!({})).unwrap();
    let saved = cadcraft_io::read(&std::fs::read(&host).unwrap(), "host.dxf").unwrap();
    let b = saved.block("site").unwrap();
    assert_eq!((b.xref_path.as_deref(), b.entities.len()), (Some("site.dxf"), 0));
    assert_eq!(saved.layer("site|Walls").map(|l| l.color), Some(Color::Index(1)));
    assert!(saved.linetypes.iter().all(|t| !t.name.contains('|')), "only the ones its layers use");
    assert!(saved.blocks.keys().all(|n| !n.contains('|')));

    // Reopened: loaded again from the file.
    let mut t = Session::new();
    open(&mut t, &host);
    assert_eq!(status(&t, "site"), Some(XrefStatus::Loaded));
    assert_eq!(objects(&t, "site"), 2);
    assert!(has_layer(&t, "site|Walls"));
}

#[test]
fn attach_keeps_the_height_of_its_insertion_point() {
    hooks();
    let dir = folder("attach-z");
    save(&site(), &dir.join("site.dxf"));
    let mut s = Session::new();
    let path = dir.join("site.dxf").to_string_lossy().into_owned();
    s.execute("xattach", &json!({ "path": path, "at": [100, 0, 25] })).unwrap();
    let at = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.insert) } else { None });
    assert_eq!(at, Some(Vec3::new(100.0, 0.0, 25.0)));
}

#[test]
fn xref_layer_overrides_survive_save_and_reopen_in_dxf_and_dwg() {
    // #886: a colour and a freeze set in the host on the xref's layers are the host's (AutoCAD,
    // VISRETAIN = 1), so they come back after saving and reopening instead of the xref's own.
    hooks();
    let dir = folder("overrides");
    let mut x = site();
    x.linetypes.push(Linetype::simple("Dashed", "Dashed", &[0.5, -0.25]));
    x.layers.push(Layer { name: "Doors".into(), color: Color::Index(3), linetype: "Dashed".into(), ..Layer::default() });
    save(&x, &dir.join("site.dxf"));
    for ext in ["dxf", "dwg"] {
        let host = dir.join(format!("host.{ext}"));
        save(&host_with(&[("site.dxf", false)]), &host);
        let mut s = Session::new();
        open(&mut s, &host);
        let d = s.doc_mut().unwrap();
        d.layer_mut("site|Walls").unwrap().color = Color::Index(252);
        d.layer_mut("site|Doors").unwrap().frozen = true;
        s.execute("qsave", &json!({})).unwrap();

        let mut t = Session::new();
        open(&mut t, &host);
        assert_eq!(status(&t, "site"), Some(XrefStatus::Loaded), "{ext}");
        let d = t.doc().unwrap();
        assert_eq!(d.layer("site|Walls").map(|l| l.color), Some(Color::Index(252)), "{ext}: the host's colour, not the xref's red");
        assert_eq!(d.layer("site|Doors").map(|l| (l.frozen, l.color)), Some((true, Color::Index(3))), "{ext}: frozen in the host");
        assert_eq!(d.layer("site|Doors").map(|l| l.linetype.as_str()), Some("site|Dashed"), "{ext}: its linetype is still the xref's");
        assert!(d.linetype("site|Dashed").is_some(), "{ext}");
    }
}

#[test]
fn reload_unload_path_and_detach() {
    hooks();
    let dir = folder("manage");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!(objects(&s, "site"), 2);

    // A frozen xref layer stays frozen when the xref reloads.
    s.doc_mut().unwrap().layer_mut("site|Walls").unwrap().frozen = true;
    let mut changed = site();
    line(&mut changed, "Walls", (0.0, 5.0), (10.0, 5.0));
    save(&changed, &dir.join("site.dxf"));
    s.execute("-xref", &json!({ "option": "reload", "names": "SITE" })).unwrap();
    assert_eq!(objects(&s, "site"), 3, "reload reads the file again");
    assert!(s.doc().unwrap().layer("site|Walls").unwrap().frozen);

    // `exact`: a name is literal, so `#` or `*` in it doesn't reach other xrefs.
    assert!(s.execute("-xref", &json!({ "option": "reload", "names": "s#te", "exact": true })).is_err());
    assert!(s.execute("-xref", &json!({ "option": "reload", "names": "*", "exact": true })).is_err());
    s.execute("-xref", &json!({ "option": "reload", "names": "SITE", "exact": true })).unwrap();

    // Two xrefs that differ only by case: an exact selection of both is refused before anything loads,
    // and reload-all loads one of them once.
    let mut twin = Block::new("SITE");
    twin.xref_path = Some("site.dxf".into());
    s.doc_mut().unwrap().blocks.insert("SITE".into(), Arc::new(twin));
    assert!(s.execute("-xref", &json!({ "option": "reload", "names": ["site", "SITE"], "exact": true })).is_err());
    let r = s.execute("-xref", &json!({ "option": "reload" })).unwrap();
    assert_eq!(r["xrefs"].as_array().map(Vec::len), Some(1));
    // Detaching one of them, or giving both a new path, is refused before anything changes.
    assert!(s.execute("-xref", &json!({ "option": "detach", "names": "site", "exact": true })).is_err());
    assert!(s.doc().unwrap().block("site").is_some());
    assert!(s.execute("-xref", &json!({ "option": "path", "names": "*", "path": "other.dxf" })).is_err());
    for k in ["site", "SITE"] {
        assert_eq!(s.doc().unwrap().blocks.get(k).and_then(|b| b.xref_path.clone()).as_deref(), Some("site.dxf"), "{k}");
    }
    s.doc_mut().unwrap().blocks.remove("SITE");

    s.execute("-xref", &json!({ "option": "unload", "names": "site" })).unwrap();
    assert_eq!((status(&s, "site"), objects(&s, "site")), (Some(XrefStatus::Unloaded), 0));
    assert!(s.doc().unwrap().block("site|Tree").is_none());
    s.execute("-xref", &json!({ "option": "reload" })).unwrap();
    assert_eq!(status(&s, "site"), Some(XrefStatus::Loaded));

    // Path: point it at another file.
    std::fs::create_dir_all(dir.join("old")).unwrap();
    save(&site(), &dir.join("old/site2.dxf"));
    s.execute("-xref", &json!({ "option": "path", "names": "site", "path": "old/site2.dxf" })).unwrap();
    assert_eq!(s.doc().unwrap().block("site").unwrap().xref_path.as_deref(), Some("old/site2.dxf"));
    assert_eq!(objects(&s, "site"), 2);

    // ?: the list the palette shows.
    let r = s.execute("-xref", &json!({ "option": "?" })).unwrap();
    assert_eq!(r["xrefs"][0]["status"], "Loaded");
    assert_eq!(r["xrefs"][0]["references"], 1);

    // Detach: the definition, its references and its symbols go.
    s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("site").is_none());
    assert!(d.model.iter().all(|e| !matches!(&e.kind, EntityKind::Insert(_))));
    assert!(d.layers.iter().all(|l| !l.name.contains('|')));
    assert!(s.execute("-xref", &json!({ "option": "reload", "names": "site" })).is_err(), "nothing left to reload");
}

/// A block of the drawing named like an xref in another case is not the xref: detaching the xref
/// leaves the block's references, in the drawing and in its other blocks.
#[test]
fn detaching_an_xref_keeps_the_references_of_a_block_named_alike() {
    hooks();
    let dir = folder("detach-alike");
    save(&site(), &dir.join("site.dxf"));
    let mut s = Session::new();
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    open(&mut s, &host);
    let d = s.doc_mut().unwrap();
    d.blocks.insert("SITE".into(), Arc::new(Block::new("SITE")));
    let insert = |name: &str| EntityKind::Insert(Insert { block: name.into(), ..Insert::default() });
    d.add(&Space::Model, Common::default(), insert("SITE")).unwrap();
    let mut plan = Block::new("Plan");
    for name in ["SITE", "site"] {
        plan.entities.push(Entity::new(d.new_handle(), insert(name)));
    }
    d.blocks.insert("Plan".into(), Arc::new(plan));

    let list = s.execute("-xref", &json!({ "option": "?" })).unwrap();
    assert_eq!(list["xrefs"][0]["references"], 2, "{list}");
    s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
    let d = s.doc().unwrap();
    let names = |st: &cadcraft_engine::doc::EntityStore| -> Vec<String> {
        st.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).collect()
    };
    assert_eq!((names(&d.model), names(&d.blocks["Plan"].entities)), (vec!["SITE".to_string()], vec!["SITE".to_string()]));
    assert!(!d.blocks.contains_key("site") && d.blocks.contains_key("SITE"));
}

/// Of two xrefs whose names differ only by case one shows at a time: reloading or unloading the other
/// by its own name leaves the blocks of the one that shows, until that one is unloaded.
#[test]
fn an_xref_named_alike_does_not_take_the_blocks_of_the_loaded_one() {
    hooks();
    let dir = folder("alike-reload");
    save(&site(), &dir.join("site.dxf"));
    let mut other = site();
    Arc::make_mut(other.blocks.get_mut("Tree").unwrap()).base = Vec3::new(7.0, 0.0, 0.0);
    save(&other, &dir.join("other.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with_paths(&[("SITE", "site.dxf"), ("site", "other.dxf")]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    let tree = |s: &Session| s.doc().unwrap().block("SITE|Tree").map(|b| b.base.x);
    assert_eq!((objects(&s, "SITE"), objects(&s, "site"), tree(&s)), (2, 0, Some(0.0)), "{:?}", s.log);
    for option in ["reload", "unload"] {
        s.execute("-xref", &json!({ "option": option, "names": "site", "exact": true })).unwrap();
        assert_eq!((objects(&s, "SITE"), objects(&s, "site"), tree(&s)), (2, 0, Some(0.0)), "{option}");
    }
    assert!(s.log.iter().any(|m| m.contains("\"site\" not loaded: it differs only by case from \"SITE\"")), "{:?}", s.log);
    s.execute("-xref", &json!({ "option": "unload", "names": "SITE", "exact": true })).unwrap();
    s.execute("-xref", &json!({ "option": "reload", "names": "site", "exact": true })).unwrap();
    assert_eq!((objects(&s, "SITE"), objects(&s, "site"), tree(&s)), (0, 2, Some(7.0)), "{:?}", s.log);
}

/// An xref can have two xrefs whose names differ only by case. Only the first loads, as in the host,
/// and it keeps the blocks it brought.
#[test]
fn an_xref_with_two_xrefs_named_alike_loads_the_first() {
    hooks();
    let dir = folder("nested-case");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with_paths(&[("part", "part.dxf")]), &host);
    for second in ["gone.dxf", "site.dxf"] {
        save(&host_with_paths(&[("SITE", "site.dxf"), ("site", second)]), &dir.join("part.dxf"));
        let mut s = Session::new();
        open(&mut s, &host);
        assert!(s.doc().unwrap().blocks.contains_key("part|SITE|Tree"), "{second}: {:?}", s.log);
        assert_eq!((status(&s, "part|SITE"), objects(&s, "part|SITE")), (Some(XrefStatus::Loaded), 2), "{second}");
        assert_eq!((status(&s, "part|site"), objects(&s, "part|site")), (Some(XrefStatus::Unresolved), 0), "{second}");
        let told = |m: &String| m.contains("nested xref \"site\" not loaded: it differs only by case from \"SITE\"");
        assert!(s.log.iter().any(told), "{second}: {:?}", s.log);
    }
}

#[test]
fn missing_files_leave_the_host_intact() {
    hooks();
    let dir = folder("missing");
    let host = dir.join("host.dxf");
    save(&host_with(&[("gone.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!((status(&s, "gone"), objects(&s, "gone")), (Some(XrefStatus::NotFound), 0));
    assert!(s.log.iter().any(|m| m.contains("gone") && m.contains("not loaded")), "{:?}", s.log);
    // The reference survives a save.
    s.execute("qsave", &json!({})).unwrap();
    let saved = cadcraft_io::read(&std::fs::read(&host).unwrap(), "host.dxf").unwrap();
    assert_eq!(saved.block("gone").and_then(|b| b.xref_path.clone()).as_deref(), Some("gone.dxf"));

    // Attaching a file that isn't there changes nothing.
    let before = s.doc().unwrap().blocks.len();
    assert!(s.execute("xattach", &json!({ "path": "nowhere/x.dxf" })).is_err());
    assert_eq!(s.doc().unwrap().blocks.len(), before);

    // Found later by its file name next to the host, wherever it was saved from.
    save(&site(), &dir.join("gone.dxf"));
    s.execute("-xref", &json!({ "option": "path", "names": "gone", "path": "C:\\old\\job\\gone.dxf" })).unwrap();
    assert_eq!(status(&s, "gone"), Some(XrefStatus::Loaded));
}

#[test]
fn overlays_do_not_load_in_the_drawings_that_reference_their_host() {
    hooks();
    let dir = folder("overlay");
    save(&site(), &dir.join("site.dxf"));
    let plan = dir.join("plan.dxf");
    save(&host_with(&[("site.dxf", true)]), &plan);
    let mut s = Session::new();
    open(&mut s, &plan);
    assert_eq!(status(&s, "site"), Some(XrefStatus::Loaded), "an overlay loads in its own host");
    s.execute("qsave", &json!({})).unwrap();
    let saved = cadcraft_io::read(&std::fs::read(&plan).unwrap(), "plan.dxf").unwrap();
    assert!(saved.block("site").unwrap().xref_overlay, "the overlay flag is saved");

    // Attached plan: its overlaid site isn't loaded; an attached one would be.
    let top = dir.join("top.dxf");
    save(&host_with(&[("plan.dxf", false)]), &top);
    let mut t = Session::new();
    open(&mut t, &top);
    assert_eq!(status(&t, "plan"), Some(XrefStatus::Loaded));
    assert_eq!(objects(&t, "plan|site"), 0);
    s.execute("-xref", &json!({ "option": "type", "names": "site", "overlay": false })).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    t.execute("-xref", &json!({ "option": "reload", "names": "plan" })).unwrap();
    assert_eq!(objects(&t, "plan|site"), 2, "nested attached xrefs load");
    assert!(t.doc().unwrap().layer("plan|site|Walls").is_some());
}

#[test]
fn shared_source_decodes_once_but_expands_for_each_branch() {
    hooks();
    CHILD_READS.set(0);
    let dir = folder("shared");
    let host = dir.join("host.dxf");
    save(&host_with(&[("left.dxf", false), ("right.dxf", false)]), &host);
    for parent in ["left.dxf", "right.dxf"] {
        save(&host_with(&[("shared.dxf", false)]), &dir.join(parent));
    }
    // The edge back to left is circular under left, but legal under right.
    let mut child = host_with(&[("left.dxf", false), ("overlay.dxf", true)]);
    child.layers.push(Layer { name: "Walls".into(), ..Layer::default() });
    line(&mut child, "Walls", (0., 0.), (1., 1.));
    save(&child, &dir.join("shared.dxf"));
    save(&site(), &dir.join("overlay.dxf"));
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!(CHILD_READS.get(), 1);
    for parent in ["left", "right"] {
        let key = format!("{parent}|shared");
        assert_eq!(objects(&s, &key), child.model.len());
        assert!(has_layer(&s, &format!("{key}|Walls")));
        assert_eq!(objects(&s, &format!("{key}|overlay")), 0);
    }
    assert_eq!(objects(&s, "left|shared|left"), 0);
    assert!(objects(&s, "right|shared|left") > 0);
    assert_eq!(objects(&s, "right|shared|left|shared"), 0);

    line(&mut child, "Walls", (2., 2.), (3., 3.));
    save(&child, &dir.join("shared.dxf"));
    let mut reopened = Session::new();
    open(&mut reopened, &host);
    assert_eq!(CHILD_READS.get(), 2);
    assert_eq!(objects(&reopened, "right|shared"), child.model.len());
}

#[test]
fn circular_and_deeply_nested_references_are_bounded() {
    hooks();
    let dir = folder("cycle");
    // a → b → a.
    let mut a = host_with(&[("b.dxf", false)]);
    line(&mut a, "0", (0.0, 0.0), (1.0, 1.0));
    save(&a, &dir.join("a.dxf"));
    let mut b = host_with(&[("a.dxf", false)]);
    line(&mut b, "0", (0.0, 0.0), (2.0, 2.0));
    save(&b, &dir.join("b.dxf"));
    let mut s = Session::new();
    open(&mut s, &dir.join("a.dxf"));
    assert_eq!(status(&s, "b"), Some(XrefStatus::Loaded));
    assert_eq!(objects(&s, "b|a"), 0, "the circular reference back to a isn't loaded");
    // The cycle leaves no file missing, so a strict PUBLISH goes through (#4486).
    let r = s.execute("publish", &json!({ "layouts": ["Model"], "strict": true })).unwrap();
    assert_eq!(r["missingXrefs"], json!([]));
    // A drawing can't reference itself.
    assert!(s.execute("xattach", &json!({ "path": "a.dxf", "name": "self" })).is_err());

    // A chain deeper than the nesting limit stops at the limit.
    let n = MAX_BLOCK_DEPTH + 4;
    for i in 0..n {
        let mut d = host_with(&[(&format!("f{}.dxf", i + 1), false)]);
        line(&mut d, "0", (0.0, 0.0), (i as f64, 1.0));
        save(&d, &dir.join(format!("f{i}.dxf")));
    }
    let mut t = Session::new();
    open(&mut t, &dir.join("f0.dxf"));
    assert_eq!(status(&t, "f1"), Some(XrefStatus::Loaded));
    let depth = t.doc().unwrap().blocks.keys().map(|k| k.matches('|').count()).max().unwrap_or(0);
    assert!(depth <= MAX_BLOCK_DEPTH, "nesting is bounded: {depth}");
}

/// Bind renames the xref's linetypes, and the layers LAYERP brings back follow: a layer put back
/// is on the linetype under its bound name, not on a name the drawing no longer has.
#[test]
fn layerp_follows_the_linetypes_bind_renames() {
    hooks();
    let dir = folder("bind-layerp");
    let mut site = site();
    site.linetypes.push(Linetype::simple("Fence", "Fence", &[0.5, -0.25]));
    site.layer_mut("Walls").unwrap().linetype = "Fence".into();
    save(&site, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    for (insert, bound) in [(false, "site$0$Walls"), (true, "Walls")] {
        let mut s = Session::new();
        open(&mut s, &host);
        // LAYON keeps a copy of the layers as they were, with Walls off, for LAYERP.
        s.execute("layer.set", &json!({ "name": "site|Walls", "on": false })).unwrap();
        s.execute("layon", &json!({})).unwrap();
        s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();
        s.execute("layerp", &json!({})).unwrap();
        let d = s.doc().unwrap();
        let l = d.layer(bound).unwrap();
        assert!(!l.on, "insert {insert}: LAYERP put {bound} back");
        assert!(d.linetype(&l.linetype).is_some(), "insert {insert}: {bound} is on {}, which the drawing has", l.linetype);
        assert!(!l.linetype.eq_ignore_ascii_case("Continuous"), "insert {insert}: {bound} keeps its dashes");
    }
}

/// Bind renames the xref's layers and their linetypes, and a saved layer state follows both.
#[test]
fn a_layer_state_follows_the_layers_bind_renames() {
    hooks();
    let dir = folder("bind-layer-state");
    let mut site = site();
    site.linetypes.push(Linetype::simple("Fence", "Fence", &[0.5, -0.25]));
    site.layer_mut("Walls").unwrap().linetype = "Fence".into();
    save(&site, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    for (insert, bound, linetype) in [(false, "site$0$Walls", "site$0$Fence"), (true, "Walls", "Fence")] {
        let mut s = Session::new();
        open(&mut s, &host);
        s.execute("layerstate.save", &json!({ "name": "PRESET" })).unwrap();
        let saved = s.doc().unwrap().layer("site|Walls").unwrap().color;
        s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();
        s.execute("layer.set", &json!({ "name": bound, "color": 5, "linetype": "Continuous" })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "PRESET" })).unwrap();
        let l = s.doc().unwrap().layer(bound).unwrap();
        assert_eq!((l.color, l.linetype.as_str()), (saved, linetype));
    }
}

fn raw(tags: &[(i32, &str)]) -> Vec<RawTag> {
    tags.iter().map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect()
}

/// The text of the xdata kept for a table record, empty without any.
fn kept_note(d: &Drawing, kind: &str, name: &str) -> String {
    let extra = d.foreign.records.get(&(kind.to_string(), name.to_string()));
    extra.and_then(|x| x.xdata.iter().find(|t| t.code == 1000)).map(|t| t.value.clone()).unwrap_or_default()
}

/// The linetype named by the record in a layer's kept extension dictionary.
fn linetype_in_dictionary(d: &Drawing, layer: &str) -> Option<String> {
    let object = |h: Handle| d.foreign.objects.iter().find(|o| o.handle == h);
    let handle = |o: &ForeignObject, code: i32| o.tags.iter().find(|t| t.code == code).and_then(|t| Handle::parse_hex(t.value.trim()));
    let dictionary = object(d.foreign.records.get(&("LAYER".to_string(), layer.to_string()))?.xdict?)?;
    let linetype = handle(object(handle(dictionary, 360)?)?, 340)?;
    d.foreign.targets.get(&linetype).filter(|k| k.0 == "LTYPE").map(|k| k.1.clone())
}

/// Bind keeps what the host's file has for the xref's layers beyond CADCraft's model, as RENAME
/// does: xdata, and an extension dictionary whose record names a linetype of the xref.
#[test]
fn bind_keeps_the_xdata_and_extension_dictionary_of_the_xrefs_layers() {
    hooks();
    let dir = folder("bind-kept");
    let mut site = site();
    site.linetypes.push(Linetype::simple("Fence", "Fence", &[0.5, -0.25]));
    site.layer_mut("Walls").unwrap().linetype = "Fence".into();
    site.layers.push(Layer { name: "Doors".into(), ..Layer::default() });
    save(&site, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    let mut own = host_with(&[("site.dxf", false)]);
    own.linetypes.push(Linetype::simple("Fence", "Fence", &[1.0, -1.0]));
    own.layers.push(Layer { name: "Doors".into(), ..Layer::default() });
    save(&own, &host);

    // The host's file gets the kept data on the layers it lists for the xref.
    let mut s = Session::new();
    open(&mut s, &host);
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let layer = |name: &str| ("LAYER".to_string(), name.to_string());
    let note = |text: &str| raw(&[(1001, "ACME_TAGS"), (1000, text)]);
    f.records.insert(layer("SITE|WALLS"), ForeignExtra { xdict: Some(Handle(0x7F00)), xdata: note("walls"), ..Default::default() });
    f.records.insert(layer("SITE|DOORS"), ForeignExtra { xdata: note("xref doors"), ..Default::default() });
    f.records.insert(layer("DOORS"), ForeignExtra { xdata: note("host doors"), ..Default::default() });
    f.targets.insert(Handle(0x7E00), layer("SITE|WALLS"));
    f.targets.insert(Handle(0x7E01), ("LTYPE".into(), "SITE|FENCE".into()));
    let dictionary = raw(&[(5, "7F00"), (330, "7E00"), (100, "AcDbDictionary"), (3, "ACME_LINETYPE"), (360, "7F01")]);
    f.objects.push(ForeignObject { handle: Handle(0x7F00), kind: "DICTIONARY".into(), tags: dictionary });
    let record = raw(&[(5, "7F01"), (330, "7F00"), (100, "AcDbXrecord"), (280, "1"), (340, "7E01")]);
    f.objects.push(ForeignObject { handle: Handle(0x7F01), kind: "XRECORD".into(), tags: record });
    s.execute("qsave", &json!({})).unwrap();

    for (insert, walls, doors, linetype, doors_note) in
        [(false, "SITE$0$WALLS", "SITE$0$DOORS", "SITE$0$FENCE", "xref doors"), (true, "WALLS", "DOORS", "FENCE", "host doors")]
    {
        let mut s = Session::new();
        open(&mut s, &host);
        let d = s.doc().unwrap();
        assert_eq!(kept_note(d, "LAYER", "SITE|WALLS"), "walls", "the host's file has it");
        assert_eq!(linetype_in_dictionary(d, "SITE|WALLS").as_deref(), Some("SITE|FENCE"), "the host's file has it");
        s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();
        let out = dir.join(format!("bound-{insert}.dxf"));
        save(s.doc().unwrap(), &out);
        let d = cadcraft_io::read(&std::fs::read(&out).unwrap(), "bound.dxf").unwrap();
        assert_eq!(kept_note(&d, "LAYER", walls), "walls", "insert: {insert}");
        assert_eq!(linetype_in_dictionary(&d, walls).as_deref(), Some(linetype), "insert: {insert}");
        assert_eq!(kept_note(&d, "LAYER", doors), doors_note, "insert: {insert}: a layer of the host keeps its own");
        assert_eq!(kept_note(&d, "LAYER", "DOORS"), "host doors", "insert: {insert}");
    }
}

/// The linetypes, text styles and dimension styles a host's file lists for an xref keep their
/// xdata through Bind too.
#[test]
fn bind_keeps_the_xdata_of_the_xrefs_linetypes_and_styles() {
    let mut d = Drawing::new_metric();
    let mut site = Block::new("site");
    site.xref_path = Some("site.dxf".into());
    site.xref_status = XrefStatus::Loaded;
    d.blocks.insert("site".into(), Arc::new(site));
    d.linetypes.push(Linetype { name: "site|Own".into(), ..Linetype::simple("Own", "Own", &[0.5, -0.25]) });
    d.text_styles.push(TextStyle { name: "site|Own".into(), ..TextStyle::default() });
    d.dim_styles.push(DimStyle { name: "site|Own".into(), ..DimStyle::default() });
    let kinds = ["LTYPE", "STYLE", "DIMSTYLE"];
    for kind in kinds {
        let extra = ForeignExtra { xdata: raw(&[(1001, "ACME_TAGS"), (1000, kind)]), ..Default::default() };
        Arc::make_mut(&mut d.foreign).records.insert((kind.into(), "SITE|OWN".into()), extra);
    }
    let mut s = Session::empty();
    s.open_drawing(d, "host", None);
    s.execute("-xref", &json!({ "option": "bind", "names": "site" })).unwrap();
    let saved = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    for kind in kinds {
        assert_eq!(kept_note(&saved, kind, "SITE$0$OWN"), kind);
    }
}

/// LAYERP leaves the layers of a newly attached xref alone when one detached, or merged into the
/// host's layers by Bind, had the same name.
#[test]
fn layerp_leaves_the_layers_of_an_xref_attached_again_alone() {
    hooks();
    let dir = folder("layerp-again");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    let mut with_walls = host_with(&[("site.dxf", false)]);
    with_walls.layers.push(Layer { name: "Walls".into(), ..Layer::default() });
    save(&with_walls, &host);
    for option in [json!({ "option": "detach", "names": "site" }), json!({ "option": "bind", "names": "site", "insert": true })] {
        let mut s = Session::new();
        open(&mut s, &host);
        s.execute("layer.set", &json!({ "name": "site|Walls", "on": false })).unwrap();
        s.execute("layer.set", &json!({ "name": "site|Walls", "on": true })).unwrap();
        s.execute("-xref", &option).unwrap();
        assert!(s.doc().unwrap().layer("site|Walls").is_none(), "{option}");
        if s.doc().unwrap().block("site").is_some() {
            s.execute("rename", &json!({ "table": "block", "from": "site", "to": "bound" })).unwrap();
        }
        s.execute("xattach", &json!({ "path": dir.join("site.dxf").to_string_lossy(), "at": [0, 0] })).unwrap();
        assert!(s.doc().unwrap().layer("site|Walls").unwrap().on);
        let _ = s.execute("layerp", &json!({}));
        assert!(s.doc().unwrap().layer("site|Walls").unwrap().on, "{option}");
    }
}

/// Detach forgets what the host's file has for the xref's symbols: another file attached under the
/// same name doesn't get it, in Bind either. Another xref keeps its own, and undo brings it back.
#[test]
fn detach_forgets_the_kept_data_of_the_xrefs_symbols() {
    hooks();
    let dir = folder("detach-kept");
    let mut site = site();
    site.linetypes.push(Linetype::simple("Fence", "Fence", &[0.5, -0.25]));
    site.layer_mut("Walls").unwrap().linetype = "Fence".into();
    site.text_styles.push(TextStyle { name: "Fence".into(), ..TextStyle::default() });
    site.dim_styles.push(DimStyle { name: "Fence".into(), ..DimStyle::default() });
    save(&site, &dir.join("site.dxf"));
    save(&site, &dir.join("yard.dxf"));
    // Another file of the same name, with symbols of the same names.
    std::fs::create_dir(dir.join("other")).unwrap();
    save(&site, &dir.join("other").join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false), ("yard.dxf", false)]), &host);

    // The host's file has xdata on both xrefs' layers, and yard's names a linetype of site.
    let mut s = Session::new();
    open(&mut s, &host);
    let key = |kind: &str, name: &str| (kind.to_string(), name.to_string());
    let note = |text: &str| raw(&[(1001, "ACME_TAGS"), (1000, text)]);
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    f.records.insert(key("LAYER", "SITE|WALLS"), ForeignExtra { xdata: note("site"), ..Default::default() });
    f.records.insert(key("LAYER", "YARD|WALLS"), ForeignExtra { xdict: Some(Handle(0x7F00)), xdata: note("yard"), ..Default::default() });
    f.targets.insert(Handle(0x7E00), key("LAYER", "YARD|WALLS"));
    f.targets.insert(Handle(0x7E01), key("LTYPE", "SITE|FENCE"));
    let dictionary = raw(&[(5, "7F00"), (330, "7E00"), (100, "AcDbDictionary"), (3, "ACME_LINETYPE"), (360, "7F01")]);
    f.objects.push(ForeignObject { handle: Handle(0x7F00), kind: "DICTIONARY".into(), tags: dictionary });
    let record = raw(&[(5, "7F01"), (330, "7F00"), (100, "AcDbXrecord"), (280, "1"), (340, "7E01")]);
    f.objects.push(ForeignObject { handle: Handle(0x7F01), kind: "XRECORD".into(), tags: record });
    s.execute("qsave", &json!({})).unwrap();

    let mut s = Session::new();
    open(&mut s, &host);
    let d = s.doc_mut().unwrap();
    assert_eq!(kept_note(d, "LAYER", "SITE|WALLS"), "site", "the host's file has it");
    assert_eq!(linetype_in_dictionary(d, "YARD|WALLS").as_deref(), Some("SITE|FENCE"), "the host's file has it");
    // CADCraft doesn't save an xref's styles in the host; another application's file can have them.
    for kind in ["LTYPE", "STYLE", "DIMSTYLE"] {
        Arc::make_mut(&mut d.foreign).records.insert(key(kind, "SITE|FENCE"), ForeignExtra { xdata: note(kind), ..Default::default() });
    }
    let before = d.foreign.clone();

    let detach = json!({ "option": "detach", "names": "site" });
    s.execute("-xref", &detach).unwrap();
    assert!(s.undo().unwrap().is_some());
    assert!(s.doc().unwrap().foreign == before, "undo brings the kept data back");

    s.execute("-xref", &detach).unwrap();
    s.execute("xattach", &json!({ "path": "other/site.dxf" })).unwrap();
    s.execute("-xref", &json!({ "option": "bind", "names": "site" })).unwrap();
    let out = dir.join("bound.dxf");
    save(s.doc().unwrap(), &out);
    let d = cadcraft_io::read(&std::fs::read(&out).unwrap(), "bound.dxf").unwrap();
    assert!(d.layer("site$0$Walls").is_some() && d.linetype("site$0$Fence").is_some());
    assert!(d.text_style("site$0$Fence").is_some() && d.dim_style("site$0$Fence").is_some());
    for (kind, name) in [("LAYER", "SITE$0$WALLS"), ("LTYPE", "SITE$0$FENCE"), ("STYLE", "SITE$0$FENCE"), ("DIMSTYLE", "SITE$0$FENCE")] {
        assert_eq!(kept_note(&d, kind, name), "", "{kind}: the detached file's data");
    }
    assert_eq!(kept_note(&d, "LAYER", "YARD|WALLS"), "yard", "another xref keeps its own");
    assert_eq!(linetype_in_dictionary(&d, "YARD|WALLS"), None, "the linetype it named is gone");
}

fn xbind_layer_fixture(tag: &str, layer_collision: bool, linetype_collision: bool) -> (TempDir, Session) {
    hooks();
    let dir = folder(tag);
    let mut source = site();
    source.layers.iter_mut().find(|l| l.name == "Walls").unwrap().linetype = "GuideDash".into();
    source.layers.push(Layer { name: "Roof".into(), linetype: "GuideDash".into(), ..Layer::default() });
    source.linetypes.push(Linetype::simple("GuideDash", "Source dash", &[2.0, -1.0]));
    // Degrees in the file and radians in the drawing: a save and reopen changes its last digit.
    source.text_styles.push(TextStyle { name: "Slant".into(), oblique: 12f64.to_radians(), ..TextStyle::default() });
    source.dim_styles.push(DimStyle { name: "Slant".into(), text_style: "Slant".into(), ..DimStyle::default() });
    save(&source, &dir.join("site.dxf"));
    let host_path = dir.join("host.dxf");
    let mut host = host_with(&[("site.dxf", false)]);
    if layer_collision {
        host.layers.push(Layer { name: "SITE$0$WALLS".into(), color: Color::Index(5), ..Layer::default() });
    }
    if linetype_collision {
        host.linetypes.push(Linetype::simple("SITE$0$GUIDEDASH", "Host dash", &[7.0, -3.0]));
    }
    save(&host, &host_path);
    let mut s = Session::new();
    open(&mut s, &host_path);
    assert_eq!(status(&s, "site"), Some(XrefStatus::Loaded));
    assert_eq!(s.doc().unwrap().layer("site|Walls").unwrap().linetype, "site|GuideDash");
    (dir, s)
}

#[test]
fn xbind_layer_uses_the_zero_suffix_when_free() {
    let (_dir, mut s) = xbind_layer_fixture("xbind-free", false, false);
    let result = s.execute("xbind", &json!({ "type": "layer", "names": "site|Walls" })).unwrap();
    assert_eq!(result["bound"], json!(["site$0$Walls"]));
    let d = s.doc().unwrap();
    let copied = d.layer("site$0$Walls").unwrap();
    assert_eq!(copied.color, Color::Index(1));
    assert_eq!(copied.linetype, "site$0$GuideDash");
    assert_eq!(d.linetype(&copied.linetype).unwrap().pattern_length(), 3.0);
}

#[test]
fn xbind_layer_does_not_reuse_an_unrelated_local_layer() {
    let (dir, mut s) = xbind_layer_fixture("xbind-layer-collision", true, false);
    let result = s.execute("xbind", &json!({ "type": "layer", "names": "site|Walls" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.layer("site$0$Walls").unwrap().color, Color::Index(5));
    assert_eq!(result["bound"], json!(["site$1$Walls"]));
    assert_eq!(d.layer("site$1$Walls").unwrap().color, Color::Index(1));
    assert_eq!(d.layer("site|Walls").unwrap().color, Color::Index(1));

    s.execute("qsave", &json!({})).unwrap();
    std::fs::remove_file(dir.join("site.dxf")).unwrap();
    let mut reopened = Session::new();
    open(&mut reopened, &dir.join("host.dxf"));
    let d = reopened.doc().unwrap();
    assert_eq!(d.layer("site$0$Walls").unwrap().color, Color::Index(5));
    assert_eq!(d.layer("site$1$Walls").unwrap().color, Color::Index(1));
}

#[test]
fn xbind_layer_does_not_reuse_an_unrelated_local_linetype() {
    let (_dir, mut s) = xbind_layer_fixture("xbind-linetype-collision", false, true);
    let result = s.execute("xbind", &json!({ "type": "layer", "names": "site|Walls" })).unwrap();
    assert_eq!(result["bound"], json!(["site$0$Walls"]));
    let d = s.doc().unwrap();
    assert_eq!(d.linetype("site$0$GuideDash").unwrap().pattern_length(), 10.0);
    let copied = d.layer("site$0$Walls").unwrap();
    assert_eq!(copied.linetype, "site$1$GuideDash");
    assert_eq!(d.linetype(&copied.linetype).unwrap().pattern_length(), 3.0);
}

#[test]
fn xbind_layer_shares_a_copied_linetype_within_one_command() {
    let (_dir, mut s) = xbind_layer_fixture("xbind-shared-linetype", false, true);
    let result = s.execute("xbind", &json!({ "type": "layer", "names": ["site|Walls", "site|Roof"] })).unwrap();
    assert_eq!(result["bound"].as_array().unwrap().len(), 2);
    let d = s.doc().unwrap();
    for name in ["site$0$Walls", "site$0$Roof"] {
        assert_eq!(d.layer(name).unwrap().linetype, "site$1$GuideDash");
    }
    assert!(d.linetype("site$2$GuideDash").is_none());
}

#[test]
fn xbind_layer_reuses_equal_local_definitions_across_commands() {
    let (_dir, mut s) = xbind_layer_fixture("xbind-repeat", false, true);
    let mut bound = Vec::new();
    for name in ["site|Walls", "site|Roof", "site|Walls"] {
        let result = s.execute("xbind", &json!({ "type": "layer", "names": name })).unwrap();
        bound.push(result["bound"][0].as_str().unwrap().to_string());
    }
    assert_eq!(bound, ["site$0$Walls", "site$0$Roof", "site$0$Walls"]);
    let d = s.doc().unwrap();
    for name in ["site$0$Walls", "site$0$Roof"] {
        assert_eq!(d.layer(name).unwrap().linetype, "site$1$GuideDash");
    }
    assert_eq!(d.linetype("site$0$GuideDash").unwrap().pattern_length(), 10.0);
    assert_eq!(d.linetype("site$1$GuideDash").unwrap().pattern_length(), 3.0);
    assert!(d.linetype("site$2$GuideDash").is_none());
    assert!(d.layer("site$1$Walls").is_none());
}

#[test]
fn xbind_styles_are_reused_after_reopening_and_a_changed_last_height() {
    let (dir, _) = xbind_layer_fixture("xbind-style-repeat", false, false);
    let bind = |s: &mut Session, ext: &str| {
        let r = s.execute("xbind", &json!({ "type": "dimstyle", "names": "site|Slant" })).unwrap();
        assert_eq!(r["bound"], json!(["site$0$Slant"]), "{ext}");
        let d = s.doc().unwrap();
        assert_eq!(d.dim_style("site$0$Slant").unwrap().text_style, "site$0$Slant", "{ext}");
        assert!(d.text_style("site$1$Slant").is_none() && d.dim_style("site$1$Slant").is_none(), "{ext}");
    };
    let path = dir.join("site.dxf");
    let original = std::fs::read(&path).unwrap();
    for ext in ["dxf", "dwg"] {
        std::fs::write(&path, &original).unwrap();
        let host = dir.join(format!("host.{ext}"));
        save(&host_with(&[("site.dxf", false)]), &host);
        let mut s = Session::new();
        open(&mut s, &host);
        bind(&mut s, ext);
        // Twice: the saved copy is the one whose angle has been through the file again.
        for _ in 0..2 {
            s.execute("qsave", &json!({})).unwrap();
            s = Session::new();
            open(&mut s, &host);
            bind(&mut s, ext);
        }

        // The referenced file has stored another last-used height since.
        let mut source = cadcraft_io::read(&original, "site.dxf").unwrap();
        source.text_styles.iter_mut().for_each(|t| t.last_height = 3.7);
        save(&source, &path);
        let mut s = Session::new();
        open(&mut s, &host);
        assert_eq!(s.doc().unwrap().text_style("site|Slant").unwrap().last_height, 3.7, "{ext}");
        bind(&mut s, ext);
    }
}

#[test]
fn xbind_block_reuses_an_equal_copy_across_commands_and_reopening() {
    hooks();
    let dir = folder("xbind-block-repeat");
    // Grove places Tree. A DWG save changes its hatch (the boundary object isn't in the block) and
    // the last digit of its xline's direction.
    let mut source = site();
    let mut grove = Block::new("Grove");
    let hatch = json!({ "type": "hatch", "pattern": "SOLID", "solid": true, "associative": true, "loops": [{
        "vertices": [{ "p": { "x": 0, "y": 0 }, "bulge": 0 }, { "p": { "x": 1, "y": 0 }, "bulge": 0 }, { "p": { "x": 1, "y": 1 }, "bulge": 0 }],
        "sources": [999],
    }] });
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let xline = json!({ "type": "xLine", "base": { "x": 0, "y": 0, "z": 0 }, "dir": { "x": d, "y": d, "z": 0 } });
    for kind in [insert("Tree", 1.0), serde_json::from_value(hatch).unwrap(), serde_json::from_value(xline).unwrap()] {
        grove.entities.push(Entity::new(source.new_handle(), kind));
    }
    source.blocks.insert("Grove".into(), Arc::new(grove));
    save(&source, &dir.join("site.dxf"));

    for ext in ["dxf", "dwg"] {
        let path = dir.join(format!("host.{ext}"));
        let mut host = host_with(&[("site.dxf", false)]);
        // A different local block has the name Tree would take first.
        host.blocks.insert("SITE$0$TREE".into(), Arc::new(Block::new("SITE$0$TREE")));
        save(&host, &path);
        let bind = |s: &mut Session| {
            let r = s.execute("xbind", &json!({ "type": "block", "names": "site|Grove" })).unwrap();
            (r["bound"][0].as_str().unwrap().to_string(), s.doc().unwrap().blocks.len())
        };
        let mut s = Session::new();
        open(&mut s, &path);
        let first = bind(&mut s);
        assert_eq!(first.0, "site$0$Grove", "{ext}");
        assert!(s.doc().unwrap().block("site$1$Tree").is_some(), "{ext}");
        assert_eq!(bind(&mut s), first, "{ext}: nothing added");
        s.execute("qsave", &json!({})).unwrap();
        let mut reopened = Session::new();
        open(&mut reopened, &path);
        assert_eq!(bind(&mut reopened), first, "{ext}: nothing added after reopening");
    }

    // A changed nested block gets a new number, and so does the block placing it.
    let mut tree = Block::new("Tree");
    tree.entities.push(Entity::new(Handle(0x50), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 2.0 })));
    source.blocks.insert("Tree".into(), Arc::new(tree));
    save(&source, &dir.join("site.dxf"));
    let mut s = Session::new();
    open(&mut s, &dir.join("host.dxf"));
    let r = s.execute("xbind", &json!({ "type": "block", "names": "site|Grove" })).unwrap();
    assert_eq!(r["bound"], json!(["site$1$Grove"]));
    assert!(s.doc().unwrap().block("site$2$Tree").is_some());
}

/// Block Grid, holding an array of lines whose items were all replaced and which was then made
/// smaller: no object refers to its source block or to the block of the item outside it.
fn replaced_array() -> Drawing {
    let mut s = Session::new();
    let line = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    let array = s.execute("arrayrect", &json!({ "handles": line["handles"], "cols": 2, "rows": 1, "colSpacing": 5, "rowSpacing": 5 })).unwrap();
    let array = &array["handle"];
    for (i, radius) in [(0, 1), (1, 2)] {
        let circle = s.execute("circle", &json!({ "center": [0, 20], "radius": radius })).unwrap();
        s.execute("arrayedit", &json!({ "handle": array, "replace": { "handles": [circle["handle"]], "items": [[i, 0, 0]] } })).unwrap();
    }
    s.execute("arrayedit", &json!({ "handle": array, "cols": 1 })).unwrap();
    s.execute("block", &json!({ "name": "Grid", "handles": [array], "base": [0, 0] })).unwrap();
    let mut d = s.doc().unwrap().clone();
    let grid = Arc::make_mut(d.blocks.get_mut("Grid").unwrap());
    (grid.annotative, grid.scale_uniformly) = (true, true);
    d
}

/// The array in block `grid`: its own block.
fn array_in(d: &Drawing, grid: &str) -> Arc<Block> {
    let e = d.block(grid).unwrap().entities.iter().next().unwrap();
    let EntityKind::Insert(i) = &e.kind else { panic!("not a block reference") };
    d.block(&i.block).unwrap().clone()
}

#[test]
fn xbind_keeps_an_array_editable_across_undo_and_reopening() {
    hooks();
    let dir = folder("xbind-array");
    let source = replaced_array();
    save(&source, &dir.join("site.dxf"));
    let params = array_in(&source, "Grid").array.clone().unwrap();
    // The radii an array block's items have, 0 for a line.
    let items = |s: &Session, h: &serde_json::Value| -> Vec<f64> {
        let d = s.doc().unwrap();
        let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
        let EntityKind::Insert(i) = &d.entity(h).unwrap().kind else { panic!("not a block reference") };
        let item = |e: &Entity| {
            let EntityKind::Insert(i) = &e.kind else { panic!("not an item") };
            match &d.block(&i.block).unwrap().entities.iter().next().unwrap().kind {
                EntityKind::Circle(c) => c.radius,
                _ => 0.0,
            }
        };
        d.block(&i.block).unwrap().entities.iter().map(|e| item(e)).collect()
    };
    let edit = |s: &mut Session, name: &str| {
        let r = s.execute("insert", &json!({ "name": name, "at": [50, 50] })).unwrap();
        let r = s.execute("explode", &json!({ "handles": [r["handle"]] })).unwrap();
        let array = &r["handles"][0];
        assert_eq!(items(s, array), [1.0]);
        s.execute("arrayedit", &json!({ "handle": array, "cols": 3 })).unwrap();
        assert_eq!(items(s, array), [1.0, 2.0, 0.0], "the item outside came back, and the source");
        s.execute("arrayedit", &json!({ "handle": array, "reset": true })).unwrap();
        assert_eq!(items(s, array), [0.0; 3]);
        s.execute("undo", &json!({})).unwrap();
        s.execute("undo", &json!({})).unwrap();
        assert_eq!(items(s, array), [1.0]);
    };

    for ext in ["dxf", "dwg"] {
        let path = dir.join(format!("host.{ext}"));
        let mut host = host_with(&[("site.dxf", false)]);
        // Different local blocks have the names the array's own blocks would take first.
        for n in [&params.source, &params.replaced[1].block] {
            let n = format!("site$0${n}");
            host.blocks.insert(n.clone(), Arc::new(Block::new(&n)));
        }
        save(&host, &path);
        let bind = |s: &mut Session| {
            let r = s.execute("xbind", &json!({ "type": "block", "names": "site|Grid" })).unwrap();
            (r["bound"][0].as_str().unwrap().to_string(), s.doc().unwrap().blocks.len())
        };
        let mut s = Session::new();
        open(&mut s, &path);
        let before = s.doc().unwrap().blocks.len();
        bind(&mut s);
        s.execute("undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().blocks.len(), before, "{ext}: one undo takes every copy out");
        let first = bind(&mut s);
        let grid = s.doc().unwrap().block(&first.0).unwrap().clone();
        assert!(grid.annotative && grid.scale_uniformly, "{ext}");
        assert_eq!(bind(&mut s), first, "{ext}: nothing added");
        s.execute("qsave", &json!({})).unwrap();
        edit(&mut s, &first.0);

        let mut reopened = Session::new();
        open(&mut reopened, &path);
        assert_eq!(bind(&mut reopened), first, "{ext}: nothing added after reopening");
        // The copy needs nothing of the xref.
        reopened.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        edit(&mut reopened, &first.0);
    }
}

#[test]
fn xbind_reuses_an_array_only_with_equal_parameters() {
    hooks();
    let dir = folder("xbind-array-equal");
    save(&replaced_array(), &dir.join("site.dxf"));
    save(&host_with(&[("site.dxf", false)]), &dir.join("host.dxf"));
    let mut s = Session::new();
    open(&mut s, &dir.join("host.dxf"));
    let mut bind = |change: f64| {
        let r = s.execute("xbind", &json!({ "type": "block", "names": "site|Grid" })).unwrap();
        let name = r["bound"][0].as_str().unwrap().to_string();
        let d = s.doc_mut().unwrap();
        let array = array_in(d, &name).name.clone();
        let array = Arc::make_mut(d.blocks.get_mut(&array).unwrap()).array.as_mut().unwrap();
        // The array has one item, so its objects are the same whatever the spacing.
        let ArrayKind::Rect(r) = &mut array.kind else { panic!("not rectangular") };
        r.col_spacing += change;
        name
    };
    let first = bind(1e-12);
    assert_eq!(bind(1.0), first, "rounding");
    assert_ne!(bind(0.0), first, "another spacing");
}

/// A block holding a table and a multileader binds with their styles, which nothing else brings: a
/// copy naming the xref's own would lose them with the xref.
#[test]
fn xbind_block_brings_its_table_and_multileader_styles() {
    hooks();
    let dir = folder("xbind-block-styles");
    let mut source = site();
    source.text_styles.push(TextStyle { name: "Slant".into(), oblique: 12f64.to_radians(), ..TextStyle::default() });
    source.mleader_styles.push(MLeaderStyle { name: "Arrow".into(), text_style: "Slant".into(), dogleg: 7.0, ..MLeaderStyle::metric() });
    source.table_styles.push(TableStyle { name: "Grid".into(), margin: 3.0, ..TableStyle::metric() });
    let mut notes = Block::new("Notes");
    let table = |style: &str| {
        EntityKind::Table(Table {
            style: style.into(),
            col_widths: vec![10.0],
            row_heights: vec![5.0],
            cells: vec![vec![TableCell::default()]],
            ..Table::default()
        })
    };
    let leader = EntityKind::MLeader(MLeader {
        leaders: vec![vec![Vec3::ZERO]],
        landing: Vec3::new(5.0, 5.0, 0.0),
        dogleg: 7.0,
        text: None,
        style: "Arrow".into(),
        arrow_size: 2.5,
        spline: false,
        block: Some(Insert { block: "Tree".into(), ..Insert::default() }),
    });
    // The file has no table style "Gone".
    for kind in [table("Grid"), table("Gone"), leader] {
        notes.entities.push(Entity::new(source.new_handle(), kind));
    }
    source.blocks.insert("Notes".into(), Arc::new(notes));
    save(&source, &dir.join("site.dxf"));

    for ext in ["dxf", "dwg"] {
        let path = dir.join(format!("host.{ext}"));
        let mut host = host_with(&[("site.dxf", false)]);
        // The host's own styles, one pair with the names the copies would take first.
        for name in ["Grid", "SITE$0$GRID"] {
            host.table_styles.push(TableStyle { name: name.into(), margin: 9.0, ..TableStyle::metric() });
        }
        for name in ["Arrow", "SITE$0$ARROW"] {
            host.mleader_styles.push(MLeaderStyle { name: name.into(), dogleg: 9.0, ..MLeaderStyle::metric() });
        }
        save(&host, &path);
        let mut s = Session::new();
        open(&mut s, &path);
        let bind = |s: &mut Session| {
            let r = s.execute("xbind", &json!({ "type": "block", "names": "site|Notes" })).unwrap();
            let d = s.doc().unwrap();
            (r["bound"].clone(), d.mleader_styles.len(), d.table_styles.len(), d.text_styles.len())
        };
        let first = bind(&mut s);
        assert_eq!(first.0, json!(["site$0$Notes"]), "{ext}");
        assert_eq!(bind(&mut s), first, "{ext}: nothing added");
        s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        s.execute("insert", &json!({ "name": "site$0$Notes", "at": [50, 0] })).unwrap();
        s.execute("qsave", &json!({})).unwrap();

        let mut s = Session::new();
        open(&mut s, &path);
        let d = s.doc().unwrap();
        let names: Vec<String> = d
            .block("site$0$Notes")
            .unwrap()
            .entities
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Table(t) => Some(t.style.clone()),
                EntityKind::MLeader(m) => Some(m.style.clone()),
                _ => None,
            })
            .collect();
        assert!(names.contains(&"site$1$Grid".into()) && names.contains(&"site$1$Arrow".into()), "{ext}: {names:?}");
        let margin = |name: &str| d.table_styles.by_name(name).unwrap().margin;
        assert_eq!([margin("site$1$Grid"), margin("Grid"), margin("site$0$Grid")], [3.0, 9.0, 9.0], "{ext}");
        let arrow = |name: &str| d.mleader_styles.iter().find(|t| t.name.eq_ignore_ascii_case(name)).unwrap();
        assert_eq!([arrow("Arrow").dogleg, arrow("site$0$Arrow").dogleg], [9.0; 2], "{ext}");
        let arrow = arrow("site$1$Arrow");
        assert_eq!((arrow.dogleg, arrow.text_style.as_str()), (7.0, "site$0$Slant"), "{ext}");
        assert!(d.text_style("site$0$Slant").is_some(), "{ext}");
    }
}

#[test]
fn bind_makes_the_xref_part_of_the_drawing() {
    hooks();
    let dir = folder("bind");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);

    // XBIND copies one layer; the xref stays attached.
    let r = s.execute("xbind", &json!({ "type": "layer", "names": "site|walls" })).unwrap();
    assert_eq!(r["bound"][0], "site$0$Walls");
    assert!(s.doc().unwrap().block("site").unwrap().xref_path.is_some());

    // Bind: a normal block, its symbols renamed site$n$name.
    s.execute("-xref", &json!({ "option": "bind", "names": "site" })).unwrap();
    let d = s.doc().unwrap();
    let b = d.block("site").unwrap();
    assert!(b.xref_path.is_none());
    assert_eq!(b.entities.len(), 2);
    assert!(d.layer("site$1$Walls").is_some(), "the next free number after the XBIND copy");
    assert!(d.block("site$0$Tree").is_some());
    assert!(d.layers.iter().all(|l| !l.name.contains('|')));
    assert!(b.entities.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "site$0$Tree")));

    // It is saved as a normal block now.
    s.execute("qsave", &json!({})).unwrap();
    let saved = cadcraft_io::read(&std::fs::read(&host).unwrap(), "host.dxf").unwrap();
    assert_eq!(saved.block("site").map(|b| b.entities.len()), Some(2));
    assert!(saved.layer("site$1$Walls").is_some());

    // Insert type: the symbols keep their own names (an existing one is used instead).
    let mut t = Session::new();
    let host2 = dir.join("host2.dxf");
    let mut h2 = host_with(&[("site.dxf", false)]);
    h2.layers.push(Layer { name: "Walls".into(), color: Color::Index(5), ..Layer::default() });
    save(&h2, &host2);
    open(&mut t, &host2);
    t.execute("-xref", &json!({ "option": "bind", "insert": true })).unwrap();
    let d = t.doc().unwrap();
    assert_eq!(d.layer("Walls").map(|l| l.color), Some(Color::Index(5)));
    assert!(d.block("Tree").is_some());
    assert!(d.layers.iter().all(|l| !l.name.contains('|')));

    // Unloaded xrefs can't be bound.
    let mut u = Session::new();
    open(&mut u, &host2);
    u.execute("-xref", &json!({ "option": "unload" })).unwrap();
    assert!(u.execute("-xref", &json!({ "option": "bind" })).is_err());
}

/// A host with a layer Hidden and an xref "part": a 20 x 20 square, and a 10 x 10 one inside it on
/// "part|Hidden", which the active viewport freezes. Returns the reference's handle too.
fn frozen_part(dir: &TempDir) -> (Session, String) {
    let mut part = Drawing::new_metric();
    for (layer, a, b) in [("0", 0.0, 20.0), ("Hidden", 5.0, 15.0)] {
        for (p, q) in [((a, a), (b, a)), ((b, a), (b, b)), ((b, b), (a, b)), ((a, b), (a, a))] {
            line(&mut part, layer, p, q);
        }
    }
    let hidden = || Layer { name: "Hidden".into(), ..Layer::default() };
    part.layers.push(hidden());
    save(&part, &dir.join("part.dxf"));
    let host = dir.join("host.dxf");
    let mut d = Drawing::new_metric();
    d.layers.push(hidden());
    save(&d, &host);
    let mut s = Session::new();
    open(&mut s, &host);
    s.execute("xattach", &json!({ "path": "part.dxf", "at": [0, 0] })).unwrap();
    let xref = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let v = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap()["viewports"][0].clone();
    s.execute("vplayer", &json!({ "handles": [v], "freeze": ["part|Hidden"] })).unwrap();
    s.execute("mspace", &json!({ "handle": v })).unwrap();
    (s, xref)
}

/// Whether the drawing's hatch is associative, and its left edge, width and height.
fn hatch_fill(s: &Session) -> (bool, [f64; 3]) {
    let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    (h.associative, [b.min.x, b.width(), b.height()].map(f64::round))
}

/// A hatch made in a viewport that hides a layer of the xref is still traced without that layer
/// when Bind merges it into the host's layer of the same name.
#[test]
fn bind_into_a_layer_of_the_host_keeps_a_hatch_made_without_it() {
    hooks();
    let (mut s, xref) = frozen_part(&folder("bind-hatch"));
    s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap();
    s.execute("-xref", &json!({ "option": "bind", "insert": true })).unwrap();
    s.execute("move", &json!({ "handles": [xref], "from": [0, 0], "to": [100, 0] })).unwrap();
    assert_eq!(hatch_fill(&s), (true, [100.0, 20.0, 20.0]));
}

/// The hatch's boundary also has a block of the host on that layer, which the viewport shows: no
/// layers left out give the hatch any more, so it keeps its shape and lets go of its objects.
#[test]
fn bind_into_a_layer_the_hatch_also_uses_unlinks_it_as_it_is() {
    hooks();
    let (mut s, xref) = frozen_part(&folder("bind-hatch-shared"));
    let wall = s.execute("line", &json!({ "points": [[-5, 12], [25, 12]] })).unwrap()["handles"][0].clone();
    s.execute("properties.set", &json!({ "handles": [wall], "layer": "Hidden" })).unwrap();
    s.execute("block", &json!({ "name": "WALL", "base": [0, 0], "handles": [wall] })).unwrap();
    let wall = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "WALL")).unwrap().handle.hex();
    s.execute("hatch", &json!({ "points": [[10, 6]], "pattern": "ANSI31" })).unwrap();
    assert_eq!(hatch_fill(&s), (true, [0.0, 20.0, 12.0]));
    s.execute("-xref", &json!({ "option": "bind", "insert": true })).unwrap();
    assert!(s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", s.log);
    s.execute("move", &json!({ "handles": [xref, wall], "from": [0, 0], "to": [100, 0] })).unwrap();
    assert_eq!(hatch_fill(&s), (false, [0.0, 20.0, 12.0]));
}

#[test]
fn command_line_xref_and_xattach() {
    hooks();
    let dir = folder("cmdline");
    save(&site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    open(&mut s, &host);

    s.script("-XREF\nA\nsite.dxf\n50,0\n2\n\n0\n").unwrap();
    assert!(s.running.is_none(), "finished: {}", s.prompt_text());
    let ins: Vec<(String, f64, f64)> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some((i.block.clone(), i.insert.x, i.scale.y)),
            _ => None,
        })
        .collect();
    assert_eq!(ins, vec![("site".to_string(), 50.0, 2.0)]);

    s.script("-XREF\n?\n\n").unwrap();
    assert!(s.log.iter().any(|m| m.starts_with("site") && m.contains("Loaded")), "{:?}", s.log);
    s.script("-XREF\nU\nsite\n").unwrap();
    assert_eq!(status(&s, "site"), Some(XrefStatus::Unloaded));
    s.script("-XREF\nR\n*\n").unwrap();
    assert_eq!(status(&s, "site"), Some(XrefStatus::Loaded));
    s.script("XBIND\nLA\nsite|Walls\n").unwrap();
    assert!(has_layer(&s, "site$0$Walls"));
    s.script("XATTACH\nsite.dxf\n0,0\n1\n\n0\n").unwrap();
    assert!(s.running.is_none(), "finished: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().blocks.values().filter(|b| b.xref_path.is_some()).count(), 1, "the same xref is used again");
    s.script("-XREF\nD\nsite\n").unwrap();
    assert!(s.doc().unwrap().block("site").is_none());
    assert!(s.undo().unwrap().is_some());
    assert!(s.doc().unwrap().block("site").is_some(), "detach undoes");
}

#[test]
fn hostile_xref_input_never_panics() {
    hooks();
    let dir = folder("hostile");
    std::fs::write(dir.join("junk.dxf"), b"0\nSECTION\n2\nENTITIES\n0\nLINE\n10\nnan\n").unwrap();
    std::fs::write(dir.join("empty.dxf"), b"").unwrap();
    let host = dir.join("host.dxf");
    let mut d = host_with(&[("junk.dxf", false), ("empty.dxf", false), ("../../../../../../dev/null", false)]);
    let mut blank = Block::new("blank");
    blank.xref_path = Some(String::new());
    d.blocks.insert("blank".into(), Arc::new(blank));
    save(&d, &host);
    let mut s = Session::new();
    open(&mut s, &host);
    let dirpath = dir.to_string_lossy().into_owned();
    for p in [
        json!({}),
        json!({ "path": "" }),
        json!({ "path": dirpath }),
        json!({ "path": "junk.dxf", "scale": 0 }),
        json!({ "path": "junk.dxf", "scale": [1, "x"] }),
        json!({ "path": "junk.dxf", "rotation": 1e308, "name": "a|b" }),
        json!({ "path": "\u{0}" }),
        json!({ "path": 5 }),
    ] {
        let _ = s.execute("xattach", &p);
    }
    for p in [
        json!({ "option": "nonsense" }),
        json!({ "option": "path" }),
        json!({ "option": "bind", "names": [1, 2] }),
        json!({ "option": "detach", "names": "*" }),
        json!({ "option": "reload", "names": "*" }),
    ] {
        let _ = s.execute("-xref", &p);
    }
    for p in [json!({}), json!({ "type": "layer" }), json!({ "type": "block", "names": "|" }), json!({ "type": "x", "names": "*" })] {
        let _ = s.execute("xbind", &p);
    }
    let _ = s.execute("xopen", &json!({ "name": "nothing" }));
    let _ = s.execute("xopen", &json!({}));
}

/// A drawing with xrefs `(name, saved path)`, each placed at 0,0.
fn host_with_paths(xrefs: &[(&str, &str)]) -> Drawing {
    let mut d = Drawing::new_metric();
    for (name, path) in xrefs {
        let mut b = Block::new(name);
        b.xref_path = Some(path.to_string());
        d.blocks.insert(name.to_string(), Arc::new(b));
        let h = d.new_handle();
        d.model.push(Entity::new(h, insert(name, 0.0)));
    }
    d
}

#[test]
fn saved_xref_paths_are_followed_beside_the_host_or_on_this_computer_only() {
    hooks();
    let base = folder("saved-paths");
    let (dir, elsewhere) = (base.join("plans"), base.join("elsewhere"));
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    save(&site(), &elsewhere.join("far.dxf"));
    // A part beside the host that references drawings the same ways.
    let mut nested = vec![("unc", r"\\192.0.2.1\share\far.dxf".to_string())];
    // Read as a local path by Linux, and as a network path by the resolver.
    let far_slashes = format!("/{}", elsewhere.join("far.dxf").display());
    if cfg!(unix) {
        nested.push(("slashes", far_slashes.clone()));
    }
    let mut part = host_with_paths(&nested.iter().map(|(n, p)| (*n, p.as_str())).collect::<Vec<_>>());
    line(&mut part, "0", (0.0, 0.0), (1.0, 1.0));
    save(&part, &dir.join("parts").join("part.dxf"));

    let mut xrefs = vec![
        ("unc", r"\\192.0.2.1\share\far.dxf".to_string()),
        ("url", "file://192.0.2.1/s/far.dxf".to_string()),
        ("part", "parts/part.dxf".to_string()),
    ];
    if cfg!(unix) {
        xrefs.push(("slashes", far_slashes.clone()));
    }
    let host = dir.join("host.dxf");
    save(&host_with_paths(&xrefs.iter().map(|(n, p)| (*n, p.as_str())).collect::<Vec<_>>()), &host);
    let mut s = Session::new();
    open(&mut s, &host);

    assert_eq!(status(&s, "part"), Some(XrefStatus::Loaded), "a relative path beside the host: {:?}", s.log);
    assert_eq!(objects(&s, "part"), 1 + nested.len(), "the part's line and references, with nothing loaded into them");
    for name in ["unc", "url", "slashes"].into_iter().take(xrefs.len() - 1) {
        assert_eq!((status(&s, name), objects(&s, name)), (Some(XrefStatus::Unresolved), 0), "{name}: {:?}", s.log);
        assert!(s.log.iter().any(|m| m.contains(&format!("\"{name}\" not loaded")) && m.contains("another computer")), "{name}: {:?}", s.log);
    }
    assert!(s.log.iter().any(|m| m.contains("nested xref \"unc\" not loaded") && m.contains("another computer")), "{:?}", s.log);
    if cfg!(unix) {
        assert!(s.log.iter().any(|m| m.contains("nested xref \"slashes\" not loaded")), "{:?}", s.log);
    }
    let r = s.execute("-xref", &json!({ "option": "?" })).unwrap();
    let found: Vec<(&str, bool)> = r["xrefs"].as_array().unwrap().iter().map(|x| (x["name"].as_str().unwrap(), x["foundAt"].is_string())).collect();
    assert!(found.iter().all(|(n, f)| *f == (*n == "part")), "{found:?}");
    assert!(s.execute("xopen", &json!({ "name": "unc" })).unwrap_err().to_string().contains("another computer"));
    // Reloading follows the saved path the same way.
    s.execute("-xref", &json!({ "option": "reload", "names": "*" })).unwrap();
    assert_eq!(status(&s, "unc"), Some(XrefStatus::Unresolved));

    // A path the user gives is used as given.
    let far = elsewhere.join("far.dxf");
    s.execute("-xref", &json!({ "option": "path", "names": "unc", "path": far.to_str().unwrap() })).unwrap();
    assert_eq!(status(&s, "unc"), Some(XrefStatus::Loaded));
}

/// A reference saved on Windows with different letter case (`..\XR\PLAN.DWG` for
/// `../xr/plan.dxf`) is still found on case-sensitive file systems.
#[test]
fn saved_xref_paths_ignore_letter_case() {
    hooks();
    let base = folder("case");
    std::fs::create_dir_all(base.join("host")).unwrap();
    std::fs::create_dir_all(base.join("Xr")).unwrap();
    save(&site(), &base.join("Xr").join("Plan.dxf"));
    let host = base.join("host").join("host.dxf");
    save(&host_with_paths(&[("plan", r"..\XR\PLAN.DXF")]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!(status(&s, "plan"), Some(XrefStatus::Loaded), "{:?}", s.log);
    assert!(objects(&s, "plan") > 0);
}

/// Save `host` as a DXF file that stores no view: the writer always stores one (the extents, when
/// the drawing holds none), so the view centre (12/22) is taken out of the `*Active` record
/// written. A DXF file that keeps its tile (and its twist) but no view, as other programs may
/// write one.
fn save_without_view(host: &Drawing, path: &Path) {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = String::from_utf8(cadcraft_io::write(host, path).unwrap()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let (mut kept, mut in_active, mut dropped) = (Vec::new(), false, 0);
    for pair in lines.chunks(2) {
        let code = pair[0].trim();
        if code == "0" {
            in_active = false;
        }
        if code == "2" && pair.get(1).is_some_and(|v| v.trim().eq_ignore_ascii_case("*Active")) {
            in_active = true;
        }
        if in_active && (code == "12" || code == "22") {
            dropped += 1;
            continue;
        }
        kept.extend_from_slice(pair);
    }
    assert_eq!(dropped, 2, "one *Active record, one centre");
    std::fs::write(path, kept.join("\n") + "\n").unwrap();
    let back = cadcraft_io::read(&std::fs::read(path).unwrap(), "host.dxf").unwrap();
    assert!(back.header.saved_view().is_none());
}

const TOO_LARGE: &str = "The drawing is too large to fit in the view.";

/// An xref that makes the drawing too large for a view (#3812): OPEN fitted the host alone, and
/// the xref pass keeps that view and says why it didn't frame the drawing with the xref. Turned
/// an eighth of a turn, the box of both lines loses its (1.3e308, 1.3e308) corner to the
/// overflow. The pass used to fit the three corners left; their width times the canvas height
/// overflowed, so the view was refused and stayed, but nothing said why.
#[test]
fn an_xref_too_large_for_the_view_keeps_the_view_and_says_so() {
    use cadcraft_engine::doc::geom::Vec2;
    use cadcraft_engine::doc::{VportConfig, VportTile};
    hooks();
    let dir = folder("too-large");
    let mut far = Drawing::new_metric();
    line(&mut far, "0", (1.2e308, 1.3e308), (1.3e308, 1.3e308));
    save(&far, &dir.join("far.dxf"));
    // The host: a 100-long line, the xref, and its view turned pi/4, with no saved view.
    let turn = std::f64::consts::FRAC_PI_4;
    let mut host = host_with(&[("far.dxf", false)]);
    line(&mut host, "0", (0.0, 0.0), (100.0, 0.0));
    host.vports.retain(|c| !c.is_active());
    let tile = VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: Vec2::new(50.0, 0.0), height: 60.0, aspect: 1.5, twist: turn };
    host.vports.insert(0, VportConfig { name: VportConfig::ACTIVE.into(), tiles: vec![tile] });
    let path = dir.join("host.dxf");
    save_without_view(&host, &path);

    let mut s = Session::new();
    s.viewport_px = (1500.0, 1000.0);
    let r = s.execute("open", &json!({ "path": path.to_string_lossy() })).unwrap();
    // The reply says so too, and a viewer does not fit the drawing again.
    assert_eq!(r["view_refused"], true, "{r}");
    assert_eq!((status(&s, "far"), objects(&s, "far")), (Some(XrefStatus::Loaded), 1));
    // The host's line, framed in the turned view.
    let v = s.state().unwrap().view();
    assert!((v.twist - turn).abs() < 1e-9, "{v:?}");
    assert!((v.center.x - 50.0).abs() < 1e-6 && v.center.y.abs() < 1e-6, "{v:?}");
    assert!(v.height > 50.0 && v.height < 100.0, "{v:?}");
    assert_eq!(s.log.iter().filter(|m| *m == TOO_LARGE).count(), 1, "{:?}", s.log);
}

/// A drawing with no saved view and an ordinary xref far larger than the host (#3833 review):
/// OPEN fits the host, and the xref pass frames the host with the xref, saying nothing.
#[test]
fn a_large_xref_that_fits_frames_the_drawing_and_says_nothing() {
    hooks();
    let dir = folder("large-fits");
    let mut site = Drawing::new_metric();
    for i in 0..1000 {
        let x = i as f64 * 1000.0;
        line(&mut site, "0", (x, 0.0), (x + 500.0, 500_000.0));
    }
    save(&site, &dir.join("site.dxf"));
    let mut host = host_with(&[("site.dxf", false)]);
    line(&mut host, "0", (0.0, 0.0), (100.0, 0.0));
    let path = dir.join("host.dxf");
    save_without_view(&host, &path);

    let mut s = Session::new();
    s.viewport_px = (1500.0, 1000.0);
    let r = s.execute("open", &json!({ "path": path.to_string_lossy() })).unwrap();
    assert_eq!(r["view_refused"], false, "{r}");
    assert_eq!((status(&s, "site"), objects(&s, "site")), (Some(XrefStatus::Loaded), 1000));
    // The whole site in view: the view is at least as tall as the site and, at the canvas's
    // 3:2, at least as wide, centred on it.
    let v = s.state().unwrap().view();
    assert!(v.height >= 500_000.0 && v.height * 1.5 >= 999_500.0, "{v:?}");
    assert!((v.center.x - 499_750.0).abs() < 1.0 && (v.center.y - 250_000.0).abs() < 1.0, "{v:?}");
    assert!(!s.log.iter().any(|m| m == TOO_LARGE), "{:?}", s.log);
}

/// PUBLISH names the xrefs its sheets lack (#4486): in the reply and `warnings`, per sheet, a nested
/// one too; not one that loaded, was unloaded on purpose, is not on the sheets or is frozen there.
#[test]
fn publish_reports_the_xrefs_missing_from_its_sheets() {
    hooks();
    let dir = folder("publish-missing");
    save(&site(), &dir.join("site.dxf"));
    save(&site(), &dir.join("off.dxf"));
    save(&host_with(&[("part.dxf", false)]), &dir.join("plan.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("gone.dxf", false), ("plan.dxf", false), ("site.dxf", false), ("off.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    s.execute("-xref", &json!({ "option": "unload", "names": "off" })).unwrap();
    // Layout1 shows the model through a viewport; Layout2 shows nothing of it.
    let view = Viewport { width: 100.0, height: 100.0, view_height: 100.0, id: 2, ..Viewport::default() };
    let vp = s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Default::default(), EntityKind::Viewport(view)).unwrap();

    for single in [false, true] {
        let r = s.execute("publish", &json!({ "layouts": ["Model", "Layout1", "Layout2"], "singlePdf": single })).unwrap();
        let on = json!(["Model", "Layout1"]);
        let expected = json!([
            { "name": "gone", "path": "gone.dxf", "status": "Not Found", "sheets": on },
            { "name": "plan|part", "path": null, "status": "Not Found", "sheets": on },
        ]);
        assert_eq!(r["missingXrefs"], expected, "singlePdf {single}");
        let warnings = r["warnings"].to_string();
        assert!(warnings.contains("gone") && warnings.contains("plan|part"), "{warnings}");
    }
    let r = s.execute("publish", &json!({ "layouts": ["Layout2"], "strict": true })).unwrap();
    assert_eq!(r["missingXrefs"], json!([]), "a sheet without the xrefs is complete");
    assert!(r.get("warnings").is_none(), "{r}");

    // Frozen in the viewport, the references are not on its sheet.
    let sheet = s.doc_mut().unwrap().space_mut(&Space::Paper("Layout1".into())).unwrap();
    sheet.modify(vp, |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.frozen_layers.push("0".into());
        }
    });
    let r = s.execute("publish", &json!({ "layouts": ["Layout1"], "strict": true })).unwrap();
    assert_eq!(r["missingXrefs"], json!([]));
}

/// A nested xref whose reference is on a frozen layer of its parent is not on the sheet (#4486).
#[test]
fn publish_leaves_out_a_missing_nested_xref_on_a_frozen_layer() {
    hooks();
    let dir = folder("publish-frozen-nested");
    let mut plan = host_with(&[("part.dxf", false)]);
    plan.layers.push(Layer { name: "Refs".into(), ..Layer::default() });
    let part = plan.model.iter().next().unwrap().handle;
    plan.model.modify(part, |e| e.common.layer = "Refs".into());
    save(&plan, &dir.join("plan.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("plan.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    let frozen_layers = vec!["plan|Refs".into()];
    let view = Viewport { width: 100.0, height: 100.0, view_height: 100.0, id: 2, frozen_layers, ..Viewport::default() };
    s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Default::default(), EntityKind::Viewport(view)).unwrap();

    // Frozen in the viewport only: missing from the model sheet, not from the layout.
    let r = s.execute("publish", &json!({ "layouts": ["Model", "Layout1"] })).unwrap();
    assert_eq!(r["missingXrefs"], json!([{ "name": "plan|part", "path": null, "status": "Not Found", "sheets": ["Model"] }]));

    s.doc_mut().unwrap().layers.iter_mut().find(|l| l.name == "plan|Refs").unwrap().frozen = true;
    let r = s.execute("publish", &json!({ "layouts": ["Model", "Layout1"], "strict": true })).unwrap();
    assert_eq!(r["missingXrefs"], json!([]));
}

/// `strict` refuses before the first file is written, though the first sheet alone is complete.
#[test]
fn strict_publish_writes_nothing_when_an_xref_is_missing() {
    hooks();
    let dir = folder("publish-strict");
    let host = dir.join("host.dxf");
    save(&host_with(&[("gone.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    for single in [false, true] {
        let p = json!({ "path": dir.path_str("out/set.pdf"), "layouts": ["Layout1", "Model"], "singlePdf": single, "strict": true });
        let e = s.execute("publish", &p).unwrap_err().to_string();
        assert!(e.contains("gone (Not Found)"), "{e}");
        assert!(!dir.join("out").exists(), "singlePdf {single}: nothing is written");
    }
    assert!(s.execute("publish", &json!({ "strict": "yes" })).unwrap_err().to_string().contains("strict"));

    // Once the file is there and the xref reloaded, the same call publishes.
    save(&site(), &dir.join("gone.dxf"));
    s.execute("-xref", &json!({ "option": "reload", "names": "gone" })).unwrap();
    let r = s.execute("publish", &json!({ "path": dir.path_str("set.pdf"), "layouts": ["Model"], "strict": true })).unwrap();
    assert_eq!(r["missingXrefs"], json!([]));
    assert!(dir.join("set-Model.pdf").is_file());
}

/// The names PUBLISH lists as missing from `sheet` of a new drawing that `draw` fills, where the
/// xref `gone` has no file.
fn missing_from(sheet: &str, draw: impl FnOnce(&mut Drawing)) -> Vec<String> {
    hooks();
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut gone = Block::new("gone");
    gone.xref_path = Some("gone.dxf".into());
    gone.xref_status = XrefStatus::NotFound;
    d.blocks.insert("gone".into(), Arc::new(gone));
    draw(d);
    let r = s.execute("publish", &json!({ "layouts": [sheet] })).unwrap();
    r["missingXrefs"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()
}

/// Define block `name` with the single object `kind`.
fn define(d: &mut Drawing, name: &str, kind: EntityKind) {
    let mut b = Block::new(name);
    b.entities.push(Entity::new(d.new_handle(), kind));
    d.blocks.insert(name.into(), Arc::new(b));
}

/// A leader draws a built-in arrowhead whatever block its style override names, so an xref named
/// only there is not on the sheet (#4486).
#[test]
fn publish_leaves_out_a_missing_xref_only_an_arrowhead_override_names() {
    let missing = missing_from("Model", |d| {
        let leader = Leader {
            vertices: vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)],
            arrow: true,
            spline: false,
            style: "Standard".into(),
            overrides: json!({ "leaderArrowBlock": "gone" }).as_object().cloned().unwrap(),
        };
        define(d, "Note", EntityKind::Leader(leader));
        d.add(&Space::Model, Common::default(), insert("Note", 0.0)).unwrap();
    });
    assert!(missing.is_empty(), "{missing:?}");
}

/// A viewport too degenerate to draw model space shows no xref of it (#4486).
#[test]
fn publish_leaves_out_what_only_an_unusable_viewport_would_show() {
    for (width, view_height, expected) in [(100.0, 100.0, 1), (0.0, 100.0, 0), (100.0, 0.0, 0)] {
        let missing = missing_from("Layout1", |d| {
            d.add(&Space::Model, Common::default(), insert("gone", 0.0)).unwrap();
            let view = Viewport { width, height: 100.0, view_height, id: 2, ..Viewport::default() };
            d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(view)).unwrap();
        });
        assert_eq!(missing.len(), expected, "width {width}, view height {view_height}");
    }
}

/// An xref nested deeper than blocks are drawn is not on the sheet, unless a shorter path leads to
/// it as well (#4486).
#[test]
fn publish_leaves_out_a_missing_xref_past_the_nesting_limit() {
    // `gone` inside `levels` nested blocks; `shortcut` inserts the innermost one directly too.
    let nested = |levels: usize, shortcut: bool| {
        missing_from("Model", |d| {
            define(d, "N0", insert("gone", 0.0));
            for i in 1..levels {
                define(d, &format!("N{i}"), insert(&format!("N{}", i - 1), 0.0));
            }
            d.add(&Space::Model, Common::default(), insert(&format!("N{}", levels - 1), 0.0)).unwrap();
            if shortcut {
                d.add(&Space::Model, Common::default(), insert("N0", 0.0)).unwrap();
            }
        })
    };
    assert_eq!(nested(MAX_BLOCK_DEPTH - 1, false), ["gone"]);
    assert!(nested(MAX_BLOCK_DEPTH, false).is_empty());
    assert_eq!(nested(MAX_BLOCK_DEPTH, true), ["gone"]);
}

/// On a layer that is not plotted, a multileader is left out whole, block content included. A block
/// reference there still plots what its block has on other layers, so its xref is missing (#4486).
#[test]
fn publish_follows_the_plot_flag_of_layers_as_the_plot_does() {
    let content = Insert { block: "gone".into(), scale: Vec3::new(1.0, 1.0, 1.0), ..Insert::default() };
    let note = MLeader {
        leaders: Vec::new(),
        landing: Vec3::ZERO,
        dogleg: 0.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(content.clone()),
    };
    let on_notes = |plot: bool, kind: EntityKind| {
        missing_from("Model", |d| {
            d.layers.push(Layer { name: "Notes".into(), plot, ..Layer::default() });
            d.add(&Space::Model, Common { layer: "Notes".into(), ..Common::default() }, kind).unwrap();
        })
    };
    assert_eq!(on_notes(true, EntityKind::MLeader(note.clone())), ["gone"]);
    assert!(on_notes(false, EntityKind::MLeader(note)).is_empty());
    assert_eq!(on_notes(false, EntityKind::Insert(content)), ["gone"]);
}

/// A site plan whose multileader has block content "Tag" with one attribute, its definition on
/// layer Notes in text style Notes.
fn tagged_site() -> Drawing {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Notes" })).unwrap();
    s.doc_mut().unwrap().text_styles.push(cadcraft_engine::doc::TextStyle { name: "Notes".into(), ..Default::default() });
    s.execute("layer.current", &json!({ "name": "Notes" })).unwrap();
    s.execute("attdef", &json!({ "tag": "NO", "at": [0, 1], "style": "Notes" })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({ "name": "Tag", "base": [0, 0], "keep": "delete" })).unwrap();
    s.execute("mleader", &json!({ "points": [[0, 0], [5, 5]], "block": "Tag" })).unwrap();
    let mut d = s.doc().unwrap().clone();
    let definition = d.block("Tag").unwrap().entities.iter().find_map(|e| match &e.kind {
        EntityKind::AttDef(a) => Some(a.clone()),
        _ => None,
    });
    let h = d.model.iter().next().unwrap().handle;
    let mut value = definition.unwrap();
    value.text.value = "A1".into();
    d.modify_entity(h, |e| {
        if let EntityKind::MLeader(m) = &mut e.kind {
            m.block.as_mut().unwrap().attribs = vec![value];
        }
    })
    .unwrap();
    d
}

#[test]
fn a_multileader_attribute_follows_the_names_attach_and_bind_give() {
    hooks();
    let dir = folder("mleader-attribute");
    save(&tagged_site(), &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    // Attached, bound (Bind type) and bound (Insert type).
    for (bind, layer, style) in [(None, "site|Notes", "site|Notes"), (Some(false), "site$0$Notes", "site$0$Notes"), (Some(true), "Notes", "Notes")] {
        let mut s = Session::new();
        open(&mut s, &host);
        if let Some(insert) = bind {
            s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();
        }
        let d = s.doc().unwrap();
        let (block, attribute) = d
            .block("site")
            .unwrap()
            .entities
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::MLeader(m) => m.block.as_ref().map(|b| (b.block.clone(), b.attribs[0].clone())),
                _ => None,
            })
            .unwrap();
        // Read from a file it has no layer of its own, so its definition's is its layer.
        assert_eq!(attribute.props.layer, None, "{bind:?}");
        let defined = d.block(&block).unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().common.layer.clone();
        assert_eq!((defined.as_str(), attribute.text.style.as_str()), (layer, style), "{bind:?}");
        assert!(d.layer(layer).is_some() && d.text_style(style).is_some(), "{bind:?}");
    }
}

/// XBIND of one block brings the text style its multileader's block attribute uses: a value left
/// naming the xref's own would lose it with the xref.
#[test]
fn xbind_block_brings_the_styles_of_multileader_attributes() {
    hooks();
    let dir = folder("xbind-mleader-attribute");
    let mut source = tagged_site();
    let leader = (**source.model.iter().next().unwrap()).clone();
    source.model.remove(leader.handle);
    let mut callout = Block::new("Callout");
    callout.entities.push(leader);
    source.blocks.insert("Callout".into(), Arc::new(callout));
    save(&source, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&host_with(&[("site.dxf", false)]), &host);
    let mut s = Session::new();
    open(&mut s, &host);
    s.execute("xbind", &json!({ "type": "block", "names": "site|Callout" })).unwrap();
    s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
    let d = s.doc().unwrap();
    let style = d
        .block("site$0$Callout")
        .unwrap()
        .entities
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::MLeader(m) => m.block.as_ref().map(|b| b.attribs[0].text.style.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(style, "site$0$Notes");
    assert!(d.text_style(&style).is_some());
}
