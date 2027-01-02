//! A drawing view saved by Autodesk Inventor (ACDBVIEWREPBLOCKREFERENCE) is kept as read and drawn
//! as a reference to the block it names (#5428).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Insert, Layout, Line, RawTag, Space, Text, Unknown, Viewport, entity_bounds};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use serde_json::json;

#[cfg(not(target_arch = "wasm32"))]
use crate::temp_dir::TempDir;

/// A view of block VIEW_A, which holds a reference to block LINES (one line from (0,0) to (10,0)),
/// at (100,50), scaled 2 and turned 90 degrees: it covers (100,50) to (100,70). `name` is the block
/// the view names, `extrusion_z` its normal. The groups after its own subclass marker are not
/// its placement.
fn file(name: &str, extrusion_z: &str) -> String {
    let groups: &[(i32, &str)] = &[
        (0, "SECTION"),
        (2, "BLOCKS"),
        (0, "BLOCK"),
        (8, "0"),
        (2, "LINES"),
        (70, "0"),
        (10, "0"),
        (20, "0"),
        (3, "LINES"),
        (0, "LINE"),
        (8, "0"),
        (10, "0"),
        (20, "0"),
        (11, "10"),
        (21, "0"),
        (0, "ENDBLK"),
        (8, "0"),
        (0, "BLOCK"),
        (8, "0"),
        (2, "VIEW_A"),
        (70, "0"),
        (10, "0"),
        (20, "0"),
        (3, "VIEW_A"),
        (0, "INSERT"),
        (8, "0"),
        (2, "LINES"),
        (10, "0"),
        (20, "0"),
        (0, "ENDBLK"),
        (8, "0"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "ENTITIES"),
        (0, "ACDBVIEWREPBLOCKREFERENCE"),
        (5, "A1"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockReference"),
        (2, name),
        (10, "100"),
        (20, "50"),
        (30, "0"),
        (41, "2"),
        (42, "2"),
        (43, "2"),
        (50, "90"),
        (210, "0"),
        (220, "0"),
        (230, extrusion_z),
        (100, "AcDbViewRepBlockReference"),
        (330, "A2"),
        (90, "7"),
        (10, "999"),
        (20, "999"),
        (0, "VIEWPORT"),
        (5, "A2"),
        (67, "1"),
        (8, "0"),
        (10, "50"),
        (20, "50"),
        (40, "100"),
        (41, "100"),
        (68, "1"),
        (69, "2"),
        (12, "100"),
        (22, "60"),
        (45, "100"),
        (0, "ENDSEC"),
        (0, "EOF"),
    ];
    groups.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

fn read(dxf: &str) -> Drawing {
    cadcraft_io::read_dxf(dxf.as_bytes()).expect("read")
}

fn view(d: &Drawing) -> (Handle, &Unknown) {
    let found = d.model.iter().find_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some((e.handle, u)) } else { None });
    found.unwrap_or_else(|| panic!("the view is kept as read: {:?}", d.model.iter().map(|e| &e.kind).collect::<Vec<_>>()))
}

/// The view's groups, without the owner the writer adds ahead of the first subclass.
fn data(u: &Unknown) -> Vec<(i32, &str)> {
    let first = u.tags.iter().position(|t| t.code == 100).unwrap_or(0);
    u.tags.iter().enumerate().filter(|(i, t)| !(t.code == 330 && *i < first)).map(|(_, t)| (t.code, t.value.as_str())).collect()
}

/// The block the view names (its group 2).
fn named(u: &Unknown) -> Option<&str> {
    u.tags.iter().find(|t| t.code == 2).map(|t| t.value.as_str())
}

fn bounds(d: &Drawing) -> Bounds2 {
    entity_bounds(d, d.entity(view(d).0).unwrap(), 0)
}

fn assert_covers(b: Bounds2, min: [f64; 2], max: [f64; 2]) {
    let near = |p: Vec2, q: [f64; 2]| (p.x - q[0]).abs() < 1e-9 && (p.y - q[1]).abs() < 1e-9;
    assert!(near(b.min, min) && near(b.max, max), "{b:?} instead of {min:?} to {max:?}");
}

fn session(dxf: &str) -> Session {
    let mut s = Session::new();
    *s.doc_mut().unwrap() = read(dxf);
    s
}

#[test]
fn a_view_is_drawn_where_its_block_reference_says() {
    let d = read(&file("VIEW_A", "1"));
    assert_eq!(view(&d).1.dxf_type, "ACDBVIEWREPBLOCKREFERENCE");
    assert_covers(bounds(&d), [100.0, 50.0], [100.0, 70.0]);
}

#[test]
fn a_mirrored_view_is_drawn_mirrored() {
    // With the normal (0,0,-1) the x of the object's own coordinates runs the other way: the
    // point (100,50) is (-100,50) in the world, and the turned line still runs up.
    let d = read(&file("VIEW_A", "-1"));
    assert_covers(bounds(&d), [-100.0, 50.0], [-100.0, 70.0]);
}

#[test]
fn a_view_of_a_missing_block_is_kept_and_not_drawn() {
    let d = read(&file("NOWHERE", "1"));
    assert!(view(&d).1.graphics.is_empty());
    assert_eq!(named(view(&d).1), Some("NOWHERE"));
}

#[test]
fn saving_keeps_the_view_as_read() {
    let d = read(&file("VIEW_A", "1"));
    let saved = cadcraft_io::write_dxf(&d);
    let again = read(&saved);
    assert_eq!(view(&again).1.dxf_type, "ACDBVIEWREPBLOCKREFERENCE");
    assert_eq!(data(view(&again).1), data(view(&d).1));
    assert_covers(bounds(&again), [100.0, 50.0], [100.0, 70.0]);
}

/// How much viewport `h` on layout space `paper` draws of model space.
fn drawn_through(d: &Drawing, paper: &Space, h: Handle) -> usize {
    let area = Bounds2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(100.0, 100.0) };
    cadcraft_render::viewport_content(d, paper, h, area, &cadcraft_render::Options::default()).prims.len()
}

/// The layout that holds the file's viewport A2, and a second viewport added to it that looks at
/// the same part of model space.
fn two_viewports(d: &mut Drawing) -> (Space, Handle, Handle) {
    let own = Handle(0xA2);
    let paper = d.layouts.iter().find(|l| l.entities.get(own).is_some()).expect("the file's layout").name.clone();
    let paper = Space::Paper(paper);
    let port = Viewport {
        center: Vec3::new(50.0, 50.0, 0.0),
        width: 100.0,
        height: 100.0,
        view_center: Vec2::new(100.0, 60.0),
        view_height: 100.0,
        id: 3,
        ..Viewport::default()
    };
    let other = d.add(&paper, Default::default(), EntityKind::Viewport(port)).unwrap();
    (paper, own, other)
}

#[test]
fn a_viewport_shows_the_views_drawn_in_it_and_no_others() {
    let mut d = read(&file("VIEW_A", "1"));
    let (paper, own, other) = two_viewports(&mut d);
    let one = picture(&d, &paper, own);
    assert!(!one.is_empty(), "the view's line shows through its viewport");
    let two = add_second_view(&mut d, other);
    assert_eq!(picture(&d, &paper, own), one);
    assert_eq!(picture(&d, &paper, other), two);
    assert_ne!(one, two);
}

/// The points of what viewport `h` draws of model space.
fn picture(d: &Drawing, paper: &Space, h: Handle) -> Vec<Vec2> {
    let area = Bounds2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(100.0, 100.0) };
    cadcraft_render::viewport_content(d, paper, h, area, &cadcraft_render::Options::default()).verts
}

/// A second view over the first, of another block (a line across it), drawn in viewport `port`.
/// Returns what that view alone looks like through a viewport.
fn add_second_view(d: &mut Drawing, port: Handle) -> Vec<Vec2> {
    let mut block = Block::new("VIEW_B");
    block.entities.push(Entity::new(Handle(0x700), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(0.0, 7.0, 0.0) })));
    d.blocks.insert("VIEW_B".into(), Arc::new(block));
    let mut second = view(d).1.clone();
    second.set_drawn_block("VIEW_B");
    for g in &mut second.graphics {
        if let EntityKind::Insert(r) = &mut g.kind {
            r.block = "VIEW_B".into();
        }
    }
    second.tags.iter_mut().filter(|t| t.code == 330 && t.value.trim() == "A2").for_each(|t| t.value = port.hex());
    let mut alone = d.clone();
    let first = view(&alone).0;
    alone.remove_entity(first);
    alone.add(&Space::Model, Default::default(), EntityKind::Unknown(second.clone())).unwrap();
    let paper = alone.layouts.iter().find(|l| l.entities.get(port).is_some()).expect("the layout").name.clone();
    let two = picture(&alone, &Space::Paper(paper), port);
    d.add(&Space::Model, Default::default(), EntityKind::Unknown(second)).unwrap();
    two
}

/// Enough model objects for the viewport to be built in parallel.
#[test]
fn a_large_model_keeps_the_views_apart_too() {
    let mut d = read(&file("VIEW_A", "1"));
    let (paper, own, other) = two_viewports(&mut d);
    for i in 0..600 {
        let y = 20.0 + f64::from(i) * 0.1;
        let line = Line { a: Vec3::new(60.0, y, 0.0), b: Vec3::new(62.0, y, 0.0) };
        d.add(&Space::Model, Default::default(), EntityKind::Line(line)).unwrap();
    }
    let before = picture(&d, &paper, own);
    add_second_view(&mut d, other);
    assert_eq!(picture(&d, &paper, own), before);
}

#[test]
fn erasing_a_viewport_does_not_move_its_view_into_another() {
    let mut d = read(&file("VIEW_A", "1"));
    let (paper, own, other) = two_viewports(&mut d);
    let one = picture(&d, &paper, own);
    add_second_view(&mut d, other);
    d.remove_entity(other);
    assert_eq!(picture(&d, &paper, own), one);
}

/// The file with its viewport's visibility flag off (group 60).
fn hidden_viewport() -> String {
    file("VIEW_A", "1").replace("0\nVIEWPORT\n5\nA2\n", "0\nVIEWPORT\n5\nA2\n60\n1\n")
}

#[test]
fn a_hidden_viewport_a_view_names_shows_its_contents_without_the_border() {
    let shown = read(&file("VIEW_A", "1"));
    let mut d = read(&hidden_viewport());
    let (paper, own, other) = two_viewports(&mut d);
    let one = picture(&d, &paper, own);
    assert!(!one.is_empty(), "the view shows through its hidden viewport");
    let two = add_second_view(&mut d, other);
    d.modify_entity(other, |e| e.common.visible = false).unwrap();
    assert_eq!(picture(&d, &paper, own), one);
    assert_eq!(picture(&d, &paper, other), two);
    // The whole sheet, on screen and plotted: the border is the only thing left out.
    let mut hidden = read(&hidden_viewport());
    let options = cadcraft_render::Options::default();
    for build in [cadcraft_render::build, cadcraft_render::build_plot] {
        let (with_border, without) = (build(&shown, &paper, &options), build(&hidden, &paper, &options));
        assert!(!without.verts.is_empty() && without.verts.len() < with_border.verts.len(), "{}", without.verts.len());
    }
    assert!(cadcraft_render::plotted_blocks(&hidden, &paper).iter().any(|b| b.name == "VIEW_A"));
    // Hidden by the user, it shows nothing.
    hidden.hidden_objects.insert(own);
    assert!(picture(&hidden, &paper, own).is_empty());
}

#[test]
fn a_hidden_viewport_no_view_names_stays_hidden() {
    let mut d = read(&hidden_viewport());
    let (paper, _, other) = two_viewports(&mut d);
    d.modify_entity(other, |e| e.common.visible = false).unwrap();
    assert!(picture(&d, &paper, other).is_empty());
}

#[test]
fn text_seen_through_a_hidden_viewport_counts_for_its_layout() {
    let mut s = session(&hidden_viewport());
    let paper = two_viewports(&mut s.doc().unwrap().clone()).0;
    let Space::Paper(layout) = paper else { panic!("a layout") };
    s.execute("text", &json!({ "at": [100, 60], "text": "SECTION", "height": 2 })).unwrap();
    assert_eq!(s.execute("texts", &json!({ "layout": layout })).unwrap()["count"], 1);
}

/// The viewport each view of the model names.
fn named_viewports(d: &Drawing) -> Vec<Option<Handle>> {
    d.model.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.view_viewport()) } else { None }).collect()
}

#[test]
fn a_view_pasted_in_its_own_drawing_keeps_its_viewport() {
    let mut s = session(&file("VIEW_A", "1"));
    let original = view(s.doc().unwrap()).0;
    s.execute("copyclip", &json!({ "handles": [original.hex()] })).unwrap();
    s.execute("pasteclip", &json!({ "at": [500, 500] })).unwrap();
    assert_eq!(named_viewports(s.doc().unwrap()), [Some(Handle(0xA2)), Some(Handle(0xA2))]);
}

#[test]
fn a_view_pasted_in_another_drawing_names_no_viewport() {
    let mut s = session(&file("VIEW_A", "1"));
    let original = view(s.doc().unwrap()).0;
    s.execute("copyclip", &json!({ "handles": [original.hex()] })).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("pasteclip", &json!({ "at": [500, 500] })).unwrap();
    assert_eq!(named_viewports(s.doc().unwrap()), [Some(Handle(0))]);
}

#[test]
fn editing_a_block_in_place_keeps_the_viewport_of_a_view_in_it() {
    let mut s = session(&file("VIEW_A", "1"));
    let d = s.doc_mut().unwrap();
    let id = view(d).0;
    let record = d.entity(id).unwrap().kind.clone();
    d.remove_entity(id);
    let mut holder = Block::new("HOLDER");
    holder.entities.push(Entity::new(Handle(0x700), record));
    d.blocks.insert("HOLDER".into(), Arc::new(holder));
    let r = s.execute("insert", &json!({ "name": "HOLDER", "at": [0, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let held = s.doc().unwrap().block("HOLDER").unwrap();
    let named: Vec<_> =
        held.entities.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.view_viewport()) } else { None }).collect();
    assert_eq!(named, [Some(Handle(0xA2))]);
}

/// A session whose model holds a reference to a block HOLDER that holds the view, and the
/// reference's handle.
fn holding() -> (Session, String) {
    let mut s = session(&file("VIEW_A", "1"));
    let d = s.doc_mut().unwrap();
    let id = view(d).0;
    let record = d.entity(id).unwrap().kind.clone();
    d.remove_entity(id);
    let mut holder = Block::new("HOLDER");
    holder.entities.push(Entity::new(Handle(0x700), record));
    d.blocks.insert("HOLDER".into(), Arc::new(holder));
    let r = s.execute("insert", &json!({ "name": "HOLDER", "at": [0, 0] })).unwrap();
    let reference = r["handle"].as_str().unwrap().to_string();
    (s, reference)
}

#[test]
fn a_view_in_a_block_pasted_from_another_drawing_names_no_viewport() {
    let (mut s, reference) = holding();
    s.execute("copyclip", &json!({ "handles": [reference] })).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    // At the base point COPYCLIP took, so that the reference stays where it was and explodes.
    s.execute("pasteclip", &json!({ "at": [100, 50] })).unwrap();
    s.execute("explode", &json!({ "handles": [s.doc().unwrap().model.iter().next().unwrap().handle.hex()] })).unwrap();
    assert_eq!(named_viewports(s.doc().unwrap()), [Some(Handle(0))]);
}

#[test]
fn ncopy_leaves_a_view_out() {
    let (mut s, reference) = holding();
    assert!(s.execute("ncopy", &json!({ "handle": reference })).is_err(), "the block holds nothing else");
    assert!(named_viewports(s.doc().unwrap()).is_empty());
}

/// Move view `h` of model space into a block HOLDER referenced at the origin.
fn hold(d: &mut Drawing, h: Handle) {
    let record = d.entity(h).unwrap().kind.clone();
    d.remove_entity(h);
    let mut holder = Block::new("HOLDER");
    holder.entities.push(Entity::new(Handle(0x701), record));
    d.blocks.insert("HOLDER".into(), Arc::new(holder));
    let reference = Insert { block: "HOLDER".into(), ..Insert::default() };
    d.add(&Space::Model, Default::default(), EntityKind::Insert(reference)).unwrap();
}

#[test]
fn a_view_in_a_block_keeps_to_its_viewport() {
    let mut d = read(&hidden_viewport());
    let (paper, own, other) = two_viewports(&mut d);
    let one = picture(&d, &paper, own);
    let first = view(&d).0;
    let two = add_second_view(&mut d, other);
    hold(&mut d, first);
    assert_eq!(picture(&d, &paper, own), one);
    assert_eq!(picture(&d, &paper, other), two);
}

#[test]
fn a_view_shown_in_a_viewport_is_not_exploded() {
    let mut s = session(&hidden_viewport());
    let d = s.doc_mut().unwrap();
    let (paper, own, other) = two_viewports(d);
    add_second_view(d, other);
    d.modify_entity(other, |e| e.common.visible = false).unwrap();
    let first = view(d).0;
    let before = (picture(d, &paper, own), picture(d, &paper, other));
    s.log.clear();
    s.execute("explode", &json!({ "handles": [first.hex()] })).unwrap();
    assert_eq!(s.log.iter().filter(|l| l.contains("can't be exploded")).count(), 1, "{:?}", s.log);
    let d = s.doc().unwrap();
    assert!(matches!(d.entity(first).map(|e| &e.kind), Some(EntityKind::Unknown(_))));
    assert_eq!((picture(d, &paper, own), picture(d, &paper, other)), before);
}

#[test]
fn a_view_whose_viewport_is_gone_explodes() {
    let mut s = session(&file("VIEW_A", "1"));
    let first = view(s.doc().unwrap()).0;
    s.doc_mut().unwrap().remove_entity(Handle(0xA2));
    s.execute("explode", &json!({ "handles": [first.hex()] })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(first).is_none());
    assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "VIEW_A")));
}

#[test]
fn exploding_the_proxies_leaves_the_views() {
    let mut s = session(&file("VIEW_A", "1"));
    let first = view(s.doc().unwrap()).0;
    let r = s.execute("explode", &json!({ "proxies": true })).unwrap();
    assert_eq!(r["exploded"], 0);
    assert!(s.doc().unwrap().entity(first).is_some());
}

#[test]
fn a_reference_that_would_move_a_view_is_not_exploded() {
    let (mut s, _) = holding();
    let moved = s.execute("insert", &json!({ "name": "HOLDER", "at": [50, 0] })).unwrap();
    let moved = Handle(u64::from_str_radix(moved["handle"].as_str().unwrap(), 16).unwrap());
    s.execute("explode", &json!({ "handles": [moved.hex()] })).unwrap();
    assert!(s.doc().unwrap().entity(moved).is_some());
    assert!(named_viewports(s.doc().unwrap()).is_empty());
    // A grid of it is refused as minserted, and that is all that is said.
    s.doc_mut()
        .unwrap()
        .modify_entity(moved, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.cols = 2;
                i.col_spacing = 100.0;
            }
        })
        .unwrap();
    s.log.clear();
    s.execute("explode", &json!({ "handles": [moved.hex()] })).unwrap();
    let said: Vec<_> = s.log.iter().filter(|l| l.contains("minserted") || l.contains("drawing view")).collect();
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn an_array_whose_items_would_move_a_view_is_not_exploded() {
    let mut s = session(&file("VIEW_A", "1"));
    let id = view(s.doc().unwrap()).0;
    let r = s.execute("arrayrect", &json!({ "handles": [id.hex()], "base": [0, 0], "rows": 1, "cols": 2, "colSpacing": 100 })).unwrap();
    let array = Handle(u64::from_str_radix(r["handle"].as_str().unwrap(), 16).unwrap());
    s.execute("explode", &json!({ "handles": [array.hex()] })).unwrap();
    assert!(s.doc().unwrap().entity(array).is_some(), "the array stays whole");
}

#[test]
fn a_moved_array_of_a_view_is_not_exploded() {
    let mut s = session(&file("VIEW_A", "1"));
    let id = view(s.doc().unwrap()).0;
    let r = s.execute("arrayrect", &json!({ "handles": [id.hex()], "base": [0, 0], "rows": 1, "cols": 1 })).unwrap();
    let array = Handle(u64::from_str_radix(r["handle"].as_str().unwrap(), 16).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(array, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.insert = Vec3::new(30.0, 0.0, 0.0);
            }
        })
        .unwrap();
    s.execute("explode", &json!({ "handles": [array.hex()] })).unwrap();
    assert!(s.doc().unwrap().entity(array).is_some(), "the array stays whole");
}

#[test]
fn a_view_of_an_empty_block_is_drawn_once_the_block_is_filled() {
    let mut d = read(&file("VIEW_A", "1").replace("0\nINSERT\n8\n0\n2\nLINES\n10\n0\n20\n0\n", ""));
    let mut block = Block::new("VIEW_A");
    block.entities.push(Entity::new(Handle(0x700), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })));
    d.blocks.insert("VIEW_A".into(), Arc::new(block));
    assert_covers(bounds(&d), [100.0, 50.0], [100.0, 70.0]);
}

#[test]
fn a_view_follows_its_block_renamed_for_a_layout_on_saving() {
    let mut d = read(&file("VIEW_A", "1"));
    d.layouts.first_mut().unwrap().block_name = Some("*Paper_Space".into());
    let mut second = Layout::new("Second", 2);
    second.block_name = Some("VIEW_A".into());
    d.layouts.push(second);
    let again = read(&cadcraft_io::write_dxf(&d));
    assert_ne!(named(view(&again).1), Some("VIEW_A"), "the block took another name");
    assert_covers(bounds(&again), [100.0, 50.0], [100.0, 70.0]);
}

/// An empty drawing with the view's file attached as an xref `site`.
#[cfg(not(target_arch = "wasm32"))]
fn attached(dir: &TempDir) -> Session {
    crate::refedit_xref::hooks();
    let site = dir.file("site.dxf", file("VIEW_A", "1"));
    let mut s = Session::new();
    s.execute("xattach", &json!({ "path": site })).unwrap();
    s
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_view_exploded_out_of_an_xref_names_no_viewport() {
    let dir = TempDir::new("view-explode");
    let mut s = attached(&dir);
    s.execute("explode", &json!({ "handles": [s.doc().unwrap().model.iter().next().unwrap().handle.hex()] })).unwrap();
    assert_eq!(named_viewports(s.doc().unwrap()), [Some(Handle(0))]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_xref_pasted_into_another_drawing_keeps_the_viewports_of_its_views() {
    let dir = TempDir::new("view-paste-xref");
    let mut s = attached(&dir);
    let reference = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("copyclip", &json!({ "handles": [reference.hex()] })).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    let site = s.doc().unwrap().block("site").expect("the xref came along");
    let named: Vec<_> =
        site.entities.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.view_viewport()) } else { None }).collect();
    assert_eq!(named, [Some(Handle(0xA2))]);
}

#[test]
fn an_xref_pasted_keeps_a_viewport_handle_that_the_host_gave_another_object() {
    let (mut s, reference) = holding();
    // The block stands for an xref's; an object of it has the handle a viewport of the other file could have.
    let block = s.doc_mut().unwrap().blocks.get_mut("HOLDER").map(Arc::make_mut).expect("the block");
    block.xref_path = Some("site.dxf".into());
    let other = Handle(0x7001);
    block.entities.push(Entity::new(other, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    let view = block.entities.iter().find(|e| matches!(e.kind, EntityKind::Unknown(_))).expect("the view").handle;
    block.entities.modify(view, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.set_view_viewport(other);
        }
    });
    s.execute("copyclip", &json!({ "handles": [reference] })).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    let held = s.doc().unwrap().block("HOLDER").expect("the block came along");
    let named: Vec<_> =
        held.entities.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.view_viewport()) } else { None }).collect();
    assert_eq!(named, [Some(other)]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_view_of_a_bound_xref_names_no_viewport() {
    let dir = TempDir::new("view-bind");
    let mut s = attached(&dir);
    s.execute("-xref", &json!({ "option": "bind", "names": "site" })).unwrap();
    s.execute("explode", &json!({ "handles": [s.doc().unwrap().model.iter().next().unwrap().handle.hex()] })).unwrap();
    assert_eq!(named_viewports(s.doc().unwrap()), [Some(Handle(0))]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_view_of_a_block_bound_on_its_own_names_no_viewport() {
    let dir = TempDir::new("view-xbind");
    crate::refedit_xref::hooks();
    // The view in a block of the other file.
    let (other, _) = holding();
    let site = dir.path_str("site.dxf");
    std::fs::write(&site, cadcraft_io::write_dxf(other.doc().unwrap())).unwrap();
    let mut s = Session::new();
    s.execute("xattach", &json!({ "path": site })).unwrap();
    s.execute("xbind", &json!({ "type": "block", "names": "site|HOLDER" })).unwrap();
    let bound = s.doc().unwrap().block("site$0$HOLDER").expect("the bound block");
    let named: Vec<_> =
        bound.entities.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.view_viewport()) } else { None }).collect();
    assert_eq!(named, [Some(Handle(0))]);
}

#[test]
fn a_block_bound_on_its_own_keeps_the_name_of_a_block_its_view_lacks() {
    // A loaded xref `site` whose block HOLDER holds a view of a block that its file does not define.
    let record = view(&read(&file("site|NOWHERE", "1"))).1.clone();
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut site = Block::new("site");
    site.xref_path = Some("site.dxf".into());
    site.xref_status = cadcraft_engine::doc::XrefStatus::Loaded;
    d.blocks.insert("site".into(), Arc::new(site));
    let mut holder = Block::new("site|HOLDER");
    holder.entities.push(Entity::new(Handle(0x700), EntityKind::Unknown(record)));
    d.blocks.insert("site|HOLDER".into(), Arc::new(holder));
    s.execute("xbind", &json!({ "type": "block", "names": "site|HOLDER" })).unwrap();
    let bound = s.doc().unwrap().block("site$0$HOLDER").expect("the bound block");
    let names: Vec<_> = bound.entities.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { named(u) } else { None }).collect();
    assert_eq!(names, ["site|NOWHERE"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_view_moved_into_an_xref_names_no_viewport_there() {
    let dir = TempDir::new("view-refedit");
    crate::refedit_xref::hooks();
    // The xref's file has a viewport with the handle of the one the view names here, A2, and no
    // view: a line stands where the view was.
    let text = file("VIEW_A", "1");
    let (from, to) = (text.find("0\nACDBVIEWREPBLOCKREFERENCE\n").unwrap(), text.find("0\nVIEWPORT\n").unwrap());
    let other = format!("{}0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n{}", &text[..from], &text[to..]);
    let site = dir.file("site.dxf", other);
    let mut s = session(&file("VIEW_A", "1"));
    let own = view(s.doc().unwrap()).0;
    let r = s.execute("xattach", &json!({ "path": site, "at": [0, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
    s.execute("refset", &json!({ "add": [own.hex()] })).unwrap();
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let saved = cadcraft_io::read_dxf(&std::fs::read(&site).unwrap()).unwrap();
    assert_eq!(named_viewports(&saved), [Some(Handle(0))]);
}

#[test]
fn comparing_sees_a_change_inside_the_block_of_a_view() {
    // How many objects a comparison with `dxf` finds added, removed or changed.
    let differences = |dxf: &str| {
        let mut s = session(&file("VIEW_A", "1"));
        s.open_drawing(read(dxf), "Other", None);
        s.execute("document.switch", &json!({"index": 0})).unwrap();
        let r = s.execute("compare", &json!({"document": "Other"})).unwrap();
        ["added", "removed", "changed"].iter().map(|k| r["counts"][*k].as_u64().unwrap()).sum::<u64>()
    };
    assert_eq!(differences(&file("VIEW_A", "1")), 0);
    // The line two blocks down is longer: only the view draws it.
    assert!(differences(&file("VIEW_A", "1").replace("11\n10\n21\n0\n", "11\n12\n21\n0\n")) > 0);
}

#[test]
fn replacing_a_block_keeps_one_a_view_in_another_definition_names() {
    let mut s = session(&file("VIEW_A", "1"));
    let d = s.doc_mut().unwrap();
    let id = view(d).0;
    let record = d.entity(id).unwrap().kind.clone();
    d.remove_entity(id);
    let mut holder = Block::new("HOLDER");
    holder.entities.push(Entity::new(Handle(0x700), record));
    d.blocks.insert("HOLDER".into(), Arc::new(holder));
    s.execute("blockreplace", &json!({ "block": "VIEW_A", "with": "LINES", "purge": true })).unwrap();
    assert!(s.doc().unwrap().block("VIEW_A").is_some());
}

#[test]
fn a_block_a_view_draws_is_counted_as_used_by_an_object() {
    let mut s = session(&file("VIEW_A", "1"));
    let r = s.execute("usage", &json!({ "type": "blocks" })).unwrap();
    let row = r["items"].as_array().unwrap().iter().find(|i| i["name"] == "VIEW_A").expect("its row");
    assert_eq!(row["entities"], 1, "{row}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_save_renames_the_block_in_the_view_as_it_renames_the_block() {
    // DWG block names ignore case, so one of the two is saved under another name.
    let mut d = read(&file("VIEW_A", "1").replace("90\n7\n10\n999\n20\n999\n", ""));
    let mut block = Block::new("view_a");
    block.entities.push(Entity::new(Handle(0x700), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(3.0, 0.0, 0.0) })));
    d.blocks.insert("view_a".into(), Arc::new(block));
    let id = view(&d).0;
    d.modify_entity(id, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.set_drawn_block("view_a");
            for g in &mut u.graphics {
                if let EntityKind::Insert(r) = &mut g.kind {
                    r.block = "view_a".into();
                }
            }
        }
    })
    .unwrap();
    // The line of 3, scaled 2 and turned 90 degrees.
    let again = dwg_round(&d);
    assert_covers(entity_bounds(&again, again.model.iter().next().unwrap(), 0), [100.0, 50.0], [100.0, 56.0]);
}

/// As a viewport made or copied after the drawing was saved: no view names it.
#[test]
fn a_viewport_no_view_names_shows_them_all() {
    let mut d = read(&file("VIEW_A", "1"));
    let (paper, own, other) = two_viewports(&mut d);
    let through_own = drawn_through(&d, &paper, own);
    assert!(through_own > 0);
    assert_eq!(drawn_through(&d, &paper, other), through_own);
}

#[test]
fn a_view_that_names_no_viewport_of_the_drawing_shows_in_all_of_them() {
    for dxf in [file("VIEW_A", "1").replace("330\nA2\n", ""), file("VIEW_A", "1").replace("330\nA2\n", "330\nFFF0\n")] {
        let mut d = read(&dxf);
        let (paper, own, other) = two_viewports(&mut d);
        assert!(drawn_through(&d, &paper, own) > 0 && drawn_through(&d, &paper, other) > 0, "{dxf}");
    }
}

#[test]
fn purge_keeps_the_blocks_a_view_draws() {
    let mut s = session(&file("VIEW_A", "1"));
    s.execute("purge", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("VIEW_A").is_some() && d.block("LINES").is_some());
}

#[test]
fn renaming_the_block_renames_it_in_the_view() {
    let mut s = session(&file("VIEW_A", "1"));
    s.execute("rename", &json!({"table": "block", "from": "VIEW_A", "to": "Plan"})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(named(view(d).1), Some("Plan"));
    assert_covers(bounds(d), [100.0, 50.0], [100.0, 70.0]);
    let again = read(&cadcraft_io::write_dxf(d));
    assert_eq!(named(view(&again).1), Some("Plan"));
    assert_covers(bounds(&again), [100.0, 50.0], [100.0, 70.0]);
}

#[test]
fn moving_a_view_leaves_it_as_read() {
    let mut s = session(&file("VIEW_A", "1"));
    let (h, before) = view(s.doc().unwrap());
    let before = before.clone();
    // Whatever MOVE answers, the object must not be drawn anywhere but where its data puts it.
    let _ = s.execute("move", &json!({"handles": [h.hex()], "delta": [5, 0]}));
    let d = s.doc().unwrap();
    assert_eq!(view(d).1, &before);
    assert_covers(bounds(d), [100.0, 50.0], [100.0, 70.0]);
}

/// Save as DWG and read it back.
#[cfg(not(target_arch = "wasm32"))]
fn dwg_save(dxf: &str) -> Drawing {
    // Without the invented groups: the DWG library's reader takes a 10 anywhere in the record as
    // the insertion point.
    let d = read(&dxf.replace("90\n7\n10\n999\n20\n999\n", ""));
    assert_covers(bounds(&d), [100.0, 50.0], [100.0, 70.0]);
    dwg_round(&d)
}

/// `d` saved as a DWG and read back.
#[cfg(not(target_arch = "wasm32"))]
fn dwg_round(d: &Drawing) -> Drawing {
    use cadcraft_io::{SaveOptions, Version, write_with};
    cadcraft_io::dwg_worker::allow_in_process();
    let options = SaveOptions { version: Some(Version::R2018), binary: false };
    let dwg = write_with(d, "case.dwg", &options).unwrap();
    let again = cadcraft_io::read(&dwg, "case.dwg").unwrap();
    assert_eq!(again.model.iter().count(), 1, "the drawn reference is not written beside the view");
    again
}

/// A file whose CLASSES section doesn't declare the view's class: the DWG library writes an
/// ordinary block reference.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_save_of_an_undeclared_view_keeps_its_block_reference() {
    let again = dwg_save(&file("VIEW_A", "1"));
    let e = again.model.iter().next().unwrap();
    let EntityKind::Insert(reference) = &e.kind else { panic!("{:?}", e.kind) };
    assert_eq!(reference.block, "VIEW_A");
    assert_covers(entity_bounds(&again, e, 0), [100.0, 50.0], [100.0, 70.0]);
}

/// With the class declared, the DWG keeps the view's type and the viewport it is drawn in.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_save_of_a_declared_view_keeps_the_view() {
    let classes = "0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nACDBVIEWREPBLOCKREFERENCE\n2\nAcDbViewRepBlockReference\n3\nObjectDBX Classes\n90\n0\n91\n1\n280\n0\n281\n1\n0\nENDSEC\n";
    let again = dwg_save(&format!("{classes}{}", file("VIEW_A", "1")));
    let u = view(&again).1;
    assert_eq!(u.dxf_type, "ACDBVIEWREPBLOCKREFERENCE");
    assert_eq!(named(u), Some("VIEW_A"));
    let own = u.tags.iter().skip_while(|t| !(t.code == 100 && t.value == "AcDbViewRepBlockReference"));
    let viewport = own.skip(1).find(|t| t.code == 330).and_then(|t| Handle::parse_hex(t.value.trim())).expect("the viewport's handle");
    assert!(again.entity(viewport).is_some_and(|e| matches!(e.kind, EntityKind::Viewport(_))), "{:?}", u.tags);
    assert_covers(bounds(&again), [100.0, 50.0], [100.0, 70.0]);
}

/// The note a DWG save gives about what it doesn't keep counts the view once, not the reference
/// that draws it.
#[test]
fn a_dwg_save_note_counts_the_view() {
    use cadcraft_engine::cmd::file::{Version, not_saved_as};
    let lost = not_saved_as(&read(&file("VIEW_A", "1")), Version::R2018);
    assert_eq!(lost.into_iter().collect::<Vec<_>>(), [("ACDBVIEWREPBLOCKREFERENCE".to_string(), 1)]);
}

#[test]
fn a_comparison_copies_a_view_with_the_block_of_its_own_drawing() {
    // Both drawings define PART, with lines of different length; only the other one has a view
    // of it.
    let part = |end: f64, handle: u64| {
        let mut b = Block::new("PART");
        b.entities.push(Entity::new(Handle(handle), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(end, 0.0, 0.0) })));
        Arc::new(b)
    };
    let mut s = Session::new();
    s.doc_mut().unwrap().blocks.insert("PART".into(), part(1.0, 0x700));
    let mut other = Drawing::new_imperial();
    other.handseed = 0x9000;
    other.blocks.insert("PART".into(), part(5.0, 0x8000));
    let tags = [(100, "AcDbBlockReference"), (2, "PART"), (10, "9"), (20, "9")];
    let record = Unknown {
        dxf_type: "ACDBVIEWREPBLOCKREFERENCE".into(),
        tags: tags.iter().map(|&(code, value)| RawTag { code, value: value.into() }).collect(),
        graphics: Vec::new(),
    };
    other.add(&Space::Model, Default::default(), EntityKind::Unknown(record)).unwrap();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let group = d.groups.iter().find(|g| Some(g.name.as_str()) == r["compared"].as_str()).expect("the compared group");
    let block = group
        .members
        .iter()
        .find_map(|h| match &d.entity(*h)?.kind {
            EntityKind::Unknown(u) => named(u),
            _ => None,
        })
        .expect("the view is copied");
    let ends: Vec<f64> =
        d.block(block).unwrap().entities.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.x) } else { None }).collect();
    assert_eq!(ends, [5.0], "the view draws {block}");
}

/// A view's picture is its block, so a strongly leaning text in it is drawn as through an
/// INSERT: with the lean limit of ordinary text, not the longer one of proxy graphics.
#[test]
fn a_leaning_text_in_a_view_is_drawn_as_in_an_inserted_block() {
    let mut d = read(&file("VIEW_A", "1"));
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 1.0,
        value: "L".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 50.0_f64.atan(),
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let mut block = Block::clone(d.block("VIEW_A").unwrap());
    block.entities.push(Entity::new(Handle(0x702), EntityKind::Text(text)));
    d.blocks.insert("VIEW_A".into(), Arc::new(block));
    let mut plain = d.clone();
    let (h, u) = view(&d);
    let insert = u.graphics[0].kind.clone();
    plain.remove_entity(h);
    plain.add(&Space::Model, Default::default(), insert).unwrap();
    let drawn = |d: &Drawing| cadcraft_render::build(d, &Space::Model, &Default::default()).verts;
    assert_eq!(drawn(&d), drawn(&plain));
}

/// A handle inside an application group is that application's own, not the view's viewport.
#[test]
fn a_handle_in_an_application_group_is_not_the_viewport() {
    let marker = "100\nAcDbViewRepBlockReference\n";
    let grouped = file("VIEW_A", "1").replace(marker, &format!("{marker}102\n{{APP\n330\nFFF0\n102\n}}\n"));
    let d = read(&grouped);
    assert_eq!(view(&d).1.view_viewport(), Some(Handle(0xA2)));
}

/// What an application group holds is that application's: not the view's block, its placement
/// or the end of its groups.
#[test]
fn an_application_group_does_not_name_the_block() {
    let marker = "100\nAcDbBlockReference\n";
    let group = "102\n{APP\n2\nLINES\n10\n999\n100\nOther\n102\n}\n";
    let d = read(&file("VIEW_A", "1").replace(marker, &format!("{marker}{group}")));
    assert_eq!(view(&d).1.drawn_block(), Some("VIEW_A"));
    assert_covers(bounds(&d), [100.0, 50.0], [100.0, 70.0]);
    let mut renamed = view(&d).1.clone();
    renamed.set_drawn_block("OTHER");
    assert_eq!(renamed.drawn_block(), Some("OTHER"));
    assert!(renamed.tags.iter().any(|t| t.code == 2 && t.value == "LINES"));
}

/// The proxy graphics a view keeps lean as a proxy's do: drawn as the same record of a proxy
/// entity is.
fn assert_leans_as_a_proxy(mut d: Drawing) {
    let h = view(&d).0;
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 1.0,
        value: "L".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 50.0_f64.atan(),
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    d.model.modify(h, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.graphics = vec![Entity::new(Handle(0x702), EntityKind::Text(text.clone()))];
        }
    });
    let mut proxy = d.clone();
    proxy.model.modify(h, |e| {
        if let EntityKind::Unknown(u) = &mut e.kind {
            u.dxf_type = "ACAD_PROXY_ENTITY".into();
        }
    });
    let drawn = |d: &Drawing| cadcraft_render::build(d, &Space::Model, &Default::default()).verts;
    assert!(!drawn(&d).is_empty());
    assert_eq!(drawn(&d), drawn(&proxy));
}

#[test]
fn a_view_of_a_missing_block_draws_its_proxy_graphics_as_a_proxy_does() {
    assert_leans_as_a_proxy(read(&file("NOWHERE", "1")));
}

#[test]
fn a_view_of_an_empty_block_draws_its_proxy_graphics_as_a_proxy_does() {
    let mut d = read(&file("VIEW_A", "1"));
    let mut block = Block::clone(d.block("VIEW_A").unwrap());
    block.entities = Default::default();
    d.blocks.insert("VIEW_A".into(), Arc::new(block));
    assert_leans_as_a_proxy(d);
}
