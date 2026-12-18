//! A drawing saved while a layout tab is current reopens on that layout, at the view it was
//! saved showing: `$TILEMODE` is 0, the layout is the one in `*Paper_Space`, and its own
//! paper-space viewport (id 1) holds the shown view. Saved from the Model tab it is 1.

use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Layout, Line, Space, Viewport};
use cadcraft_engine::{Session, View};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::json;

/// A drawing of layouts A, B (tab order 1, 2); B has a paper-space viewport (id 1) of 90 x 60
/// centred at (45, 30), A has none. `TILEMODE` 0 as read from a file saved on a layout.
fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1), Layout::new("B", 2)].into();
    d.header.set_i64("TILEMODE", 0);
    let vp = Viewport {
        center: Vec3::new(45.0, 30.0, 0.0),
        width: 90.0,
        height: 60.0,
        view_center: Vec2::new(45.0, 30.0),
        view_height: 60.0,
        id: 1,
        ..Viewport::default()
    };
    d.add(&Space::Paper("B".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    d
}

/// A folder removed when the test ends, whether it passes or not.
struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> Folder {
    crate::refedit_xref::hooks();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("save-tilemode-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

/// Open `d`, make `tab` current at `view` (inside the viewport `enter`, if any), save it as DXF
/// and read the file back.
fn saved(d: Drawing, tab: &str, view: View, enter: Option<Handle>) -> (Session, Drawing) {
    let dir = folder(tab);
    let path = dir.0.join("t.dxf");
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", Some(path.to_string_lossy().into_owned()));
    s.execute("layout.set", &json!({ "name": tab })).unwrap();
    s.state_mut().unwrap().set_view_quiet(view);
    if let Some(h) = enter {
        s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    }
    s.execute("saveas", &json!({ "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    (s, back)
}

fn sheet(d: &Drawing, layout: &str) -> Option<Viewport> {
    d.layouts.iter().find(|l| l.name == layout)?.entities.iter().find_map(|e| match &e.kind {
        EntityKind::Viewport(v) if v.is_sheet() => Some(v.clone()),
        _ => None,
    })
}

#[test]
fn saved_on_a_layout_it_reopens_on_that_layout_at_that_view() {
    let view = View { center: Vec2::new(30.0, 20.0), height: 24.0, twist: 0.0 };
    let (s, back) = saved(drawing(), "B", view, None);
    assert_eq!(back.header.i64("TILEMODE", 1), 0);
    assert_eq!(back.paper_space_layouts().first().map(|l| l.name.as_str()), Some("B"), "B is in *Paper_Space");
    let v = sheet(&back, "B").expect("the sheet viewport");
    // Both sets carry the view, so a reader using either gets it; the frame keeps its 3:2 shape.
    assert_eq!((v.center.xy(), v.height, v.width), (Vec2::new(30.0, 20.0), 24.0, 36.0));
    assert_eq!((v.view_center, v.view_height), (Vec2::new(30.0, 20.0), 24.0));
    assert_eq!(sheet(&back, "A"), None, "the other layout is left alone");
    // What was saved is a copy: the open drawing keeps its own sheet viewport and header.
    let live = &s.state().unwrap().doc;
    assert_eq!(sheet(live, "B").unwrap().height, 60.0);
    assert_eq!(live.header.i64("TILEMODE", 1), 0);
}

#[test]
fn a_layout_without_a_sheet_viewport_gets_one_holding_the_view() {
    let d = drawing();
    let page = cadcraft_render::paper::sheet(&d, "A").unwrap().size;
    let view = View { center: Vec2::new(5.0, 6.0), height: 8.0, twist: 0.0 };
    let (_, back) = saved(d, "A", view, None);
    assert_eq!(back.header.i64("TILEMODE", 1), 0);
    assert_eq!(back.paper_space_layouts().first().map(|l| l.name.as_str()), Some("A"));
    let v = sheet(&back, "A").expect("a sheet viewport was written");
    assert_eq!((v.center.xy(), v.height, v.view_center, v.view_height), (Vec2::new(5.0, 6.0), 8.0, Vec2::new(5.0, 6.0), 8.0));
    // The frame takes the sheet's shape.
    assert!((v.width - 8.0 * page.x / page.y).abs() < 1e-9, "{} for a {page:?} sheet", v.width);
}

#[test]
fn saved_inside_a_model_viewport_it_is_the_paper_view_that_is_written() {
    let mut d = drawing();
    // A 1:100 viewport on B, showing a model region far from the sheet.
    let vp = Viewport {
        center: Vec3::new(45.0, 30.0, 0.0),
        width: 90.0,
        height: 60.0,
        view_center: Vec2::new(5000.0, 4000.0),
        view_height: 6000.0,
        id: 2,
        ..Viewport::default()
    };
    let h = d.add(&Space::Paper("B".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let view = View { center: Vec2::new(30.0, 20.0), height: 24.0, twist: 0.0 };
    let (_, back) = saved(d, "B", view, Some(h));
    let v = sheet(&back, "B").unwrap();
    assert_eq!((v.center.xy(), v.height, v.view_center, v.view_height), (Vec2::new(30.0, 20.0), 24.0, Vec2::new(30.0, 20.0), 24.0));
}

#[test]
fn saved_on_the_model_tab_it_is_tilemode_1_and_the_sheet_views_stay() {
    let (_, back) = saved(drawing(), "Model", View { center: Vec2::new(1.0, 2.0), height: 3.0, twist: 0.0 }, None);
    assert_eq!(back.header.i64("TILEMODE", 0), 1);
    let v = sheet(&back, "B").unwrap();
    assert_eq!((v.center.xy(), v.height), (Vec2::new(45.0, 30.0), 60.0));
}

#[test]
fn a_wblock_of_objects_or_the_whole_drawing_from_model_opens_on_model() {
    let mut d = drawing();
    let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) });
    let h = d.add(&Space::Model, Common::default(), line).unwrap();
    let dir = folder("wblock");
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", None);
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    for (name, params) in [("objects", json!({ "handles": [h.hex()] })), ("whole", json!({ "name": "*" }))] {
        let path = dir.0.join(format!("{name}.dxf"));
        let mut p = params;
        p["path"] = json!(path.to_string_lossy());
        s.execute("wblock", &p).unwrap();
        let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back.header.i64("TILEMODE", 0), 1, "{name}");
    }
}

#[test]
fn a_layout_template_opens_on_model() {
    let dir = folder("template");
    let path = dir.0.join("t.dxf");
    let mut s = Session::empty();
    s.open_drawing(drawing(), "t.dxf", None);
    s.execute("layout.set", &json!({ "name": "B" })).unwrap();
    s.execute("layout.saveas", &json!({ "name": "B", "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.header.i64("TILEMODE", 0), 1);
}

#[test]
fn saved_from_the_block_editor_it_is_the_tab_of_the_drawing_outside_it() {
    let mut d = drawing();
    d.blocks.insert("DOOR".into(), std::sync::Arc::new(cadcraft_doc::Block::new("DOOR")));
    let dir = folder("bedit");
    let path = dir.0.join("t.dxf");
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", Some(path.to_string_lossy().into_owned()));
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("bedit", &json!({ "name": "DOOR" })).unwrap();
    assert!(s.state().unwrap().block_editor().is_some());
    s.execute("saveas", &json!({ "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.header.i64("TILEMODE", 0), 1, "the host drawing shows Model, whatever the file it was read from said");
}
