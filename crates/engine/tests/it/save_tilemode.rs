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

/// A folder of its own for each call, so that tests running side by side never share a path.
fn folder(name: &str) -> Folder {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    crate::refedit_xref::hooks();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("save-tilemode-{}-{n}-{name}", std::process::id()));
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

#[test]
fn saved_from_the_block_editor_entered_from_a_layout_it_reopens_on_that_layout() {
    let dir = folder("bedit-layout");
    let path = dir.0.join("t.dxf");
    let mut s = Session::empty();
    s.open_drawing(drawing_with_a_door(1), "t.dxf", Some(path.to_string_lossy().into_owned()));
    let model = View { center: Vec2::new(40.0, 30.0), height: 12.0, twist: 0.0 };
    let paper = View { center: Vec2::new(30.0, 20.0), height: 24.0, twist: 0.0 };
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(s.state_mut().unwrap().set_view(model));
    s.execute("layout.set", &json!({ "name": "B" })).unwrap();
    assert!(s.state_mut().unwrap().set_view(paper));
    s.execute("bedit", &json!({ "name": "DOOR" })).unwrap();
    assert!(s.state_mut().unwrap().set_view(View { center: Vec2::new(1.0, 0.0), height: 3.0, twist: 0.0 }));
    s.execute("saveas", &json!({ "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.header.i64("TILEMODE", 1), 0);
    assert_eq!(back.paper_space_layouts().first().map(|l| l.name.as_str()), Some("B"));
    let v = sheet(&back, "B").expect("the sheet viewport");
    assert_eq!((v.view_center, v.view_height), (paper.center, paper.height), "the layout's view, not the block's");
    assert_eq!(back.header.saved_view(), Some((model.center, model.height)), "the Model tab's view, not the block's");
    assert_eq!(model_line_ends(&back), vec![100.0], "the host's model space, not the block's objects");
    assert!(back.block("DOOR").is_some_and(|b| b.entities.len() == 1), "the block is kept");
}

/// The `b.x` of every line in `d`'s model space.
fn model_line_ends(d: &Drawing) -> Vec<f64> {
    d.model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.x) } else { None }).collect()
}

/// The drawing of `drawing()` with a line to x = 100 in model space and a block `DOOR` holding a
/// line to x = 5.
fn drawing_with_a_door(tilemode: i64) -> Drawing {
    let mut d = drawing();
    d.header.set_i64("TILEMODE", tilemode);
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
    let mut door = cadcraft_doc::Block::new("DOOR");
    let h = d.new_handle();
    door.entities.push(cadcraft_doc::Entity {
        handle: h,
        common: Common::default(),
        kind: EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 5.0, 0.0) }),
    });
    d.blocks.insert("DOOR".into(), std::sync::Arc::new(door));
    d
}

/// That drawing open in the Block Editor on `DOOR` from the tab `tab` of the host.
fn in_the_block_editor(tab: &str, tilemode: i64) -> Session {
    let d = drawing_with_a_door(tilemode);
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", None);
    s.execute("layout.set", &json!({ "name": tab })).unwrap();
    s.execute("bedit", &json!({ "name": "DOOR" })).unwrap();
    assert!(s.state().unwrap().block_editor().is_some());
    s
}

/// What EXPORT and a whole-drawing WBLOCK wrote before `$TILEMODE` was written, and still write:
/// in the Block Editor, the drawing being edited (the block's objects), whichever tab the drawing
/// outside it shows and whatever `$TILEMODE` it was read with. Only a save is the host's.
#[test]
fn in_the_block_editor_export_and_wblock_write_the_drawing_being_edited_whatever_the_host_shows() {
    for (tab, tilemode) in [("Model", 1), ("Model", 0), ("B", 0), ("B", 1)] {
        let mut s = in_the_block_editor(tab, tilemode);
        let dir = folder(&format!("bedit-export-{tab}-{tilemode}"));
        for (cmd, p) in [("export", json!({})), ("wblock", json!({ "name": "*" }))] {
            let path = dir.0.join(format!("{cmd}.dxf"));
            let mut p = p;
            p["path"] = json!(path.to_string_lossy());
            s.execute(cmd, &p).unwrap();
            let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(model_line_ends(&back), vec![5.0], "{cmd}, host on {tab}, $TILEMODE {tilemode}");
            assert_eq!(
                back.header.i64("TILEMODE", 0),
                1,
                "{cmd}: the drawing being edited is the block in model space, host on {tab}, $TILEMODE {tilemode}"
            );
        }
    }
}

#[test]
fn a_whole_drawing_wblock_from_a_layout_opens_on_model() {
    let mut s = Session::empty();
    s.open_drawing(drawing(), "t.dxf", None);
    s.execute("layout.set", &json!({ "name": "B" })).unwrap();
    let dir = folder("wblock-layout");
    let path = dir.0.join("whole.dxf");
    s.execute("wblock", &json!({ "name": "*", "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.header.i64("TILEMODE", 0), 1);
    // The open drawing is as it was.
    assert_eq!(s.state().unwrap().drawing().header.i64("TILEMODE", 1), 0);
}

#[test]
fn an_export_from_a_layout_keeps_the_tab_it_shows() {
    let mut s = Session::empty();
    s.open_drawing(drawing(), "t.dxf", None);
    s.execute("layout.set", &json!({ "name": "B" })).unwrap();
    let dir = folder("export-layout");
    let path = dir.0.join("e.dxf");
    s.execute("export", &json!({ "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read_dxf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.header.i64("TILEMODE", 1), 0);
}

/// A frame whose width and height are each finite but whose ratio is not (1e200 by 1e-200) has no
/// shape to keep: the sheet's is taken, and the shown view is still written.
#[test]
fn a_frame_whose_ratio_overflows_takes_the_sheets_shape() {
    let mut d = drawing();
    let id = d
        .layouts
        .iter()
        .find(|l| l.name == "B")
        .unwrap()
        .entities
        .iter()
        .find(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.is_sheet()))
        .unwrap()
        .handle;
    d.modify_entity(id, |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.width = 1e200;
            v.height = 1e-200;
        }
    })
    .unwrap();
    let view = View { center: Vec2::new(30.0, 20.0), height: 24.0, twist: 0.0 };
    let (_, back) = saved(d, "B", view, None);
    let v = sheet(&back, "B").expect("the sheet viewport");
    assert_eq!((v.view_center, v.view_height), (Vec2::new(30.0, 20.0), 24.0));
    assert!(v.width.is_finite() && v.width > 0.0 && v.width < 1e6, "{}", v.width);
}

/// An autosave follows the drawing's changes, not its tab switches, so it does not say which tab
/// was current: it opens on Model, also when the drawing was read from a file saved on a layout.
#[test]
fn an_autosaved_copy_of_a_drawing_read_on_a_layout_opens_on_model() {
    crate::refedit_xref::hooks();
    for block_editor in [false, true] {
        let mut s = Session::empty();
        s.open_drawing(drawing(), "t.dxf", None);
        assert!(s.state().unwrap().space.layout().is_some(), "read with TILEMODE 0 it opens on a layout");
        s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap();
        if block_editor {
            s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
        }
        let copy = s.state().unwrap().recovery_drawing().unwrap();
        let bytes = cadcraft_io::write(&copy, "t.dxf").unwrap();
        let mut reopened = Session::empty();
        reopened.open_drawing(cadcraft_io::read_dxf(&bytes).unwrap(), "t.dxf", None);
        assert_eq!(reopened.state().unwrap().space.layout(), None, "block editor {block_editor}");
    }
}

/// The Last selection takes the last entity of a layout's list, and a reader that does not skip
/// the sheet viewport would take it: the one a save adds goes ahead of the layout's own objects.
#[test]
fn a_sheet_viewport_added_by_a_save_goes_ahead_of_the_objects_of_the_layout() {
    let mut d = drawing();
    let a = Space::Paper("A".into());
    let line = Line { a: Vec3::new(1.0, 1.0, 0.0), b: Vec3::new(4.0, 2.0, 0.0) };
    d.add(&a, Common::default(), EntityKind::Line(line)).unwrap();
    let view = View { center: Vec2::new(5.0, 6.0), height: 8.0, twist: 0.0 };
    let (_, back) = saved(d, "A", view, None);
    assert!(sheet(&back, "A").is_some(), "a sheet viewport was written");
    let layout = back.layouts.iter().find(|l| l.name == "A").unwrap();
    let last = layout.entities.iter().last().expect("the layout has entities");
    assert!(matches!(last.kind, EntityKind::Line(_)), "the last object is the drawing's own, not the sheet: {:?}", last.kind);
}
