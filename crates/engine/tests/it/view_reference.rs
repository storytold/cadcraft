//! A drawing view saved by Autodesk Inventor (ACDBVIEWREPBLOCKREFERENCE) is kept as read and drawn
//! as a reference to the block it names (#5428).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, Space, Unknown, Viewport, entity_bounds};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use serde_json::json;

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

#[test]
fn a_view_is_drawn_through_a_layout_viewport() {
    let mut d = read(&file("VIEW_A", "1"));
    let paper = Space::Paper("Layout1".into());
    let port = Viewport {
        center: Vec3::new(50.0, 50.0, 0.0),
        width: 100.0,
        height: 100.0,
        view_center: Vec2::new(100.0, 60.0),
        view_height: 100.0,
        id: 2,
        ..Viewport::default()
    };
    let h = d.add(&paper, Default::default(), EntityKind::Viewport(port)).unwrap();
    let area = Bounds2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(100.0, 100.0) };
    let list = cadcraft_render::viewport_content(&d, &paper, h, area, &cadcraft_render::Options::default());
    assert!(!list.prims.is_empty(), "the view's line shows through the viewport");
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

/// The DWG library writes the view as an ordinary block reference, so its type and its own data
/// are not carried into a DWG. What stays is the reference, once, at the same place.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_save_keeps_the_views_block_reference() {
    use cadcraft_io::{SaveOptions, Version, write_with};
    cadcraft_io::dwg_worker::allow_in_process();
    // Without the invented groups: the library's reader takes a 10 anywhere in the record as the
    // insertion point.
    let d = read(&file("VIEW_A", "1").replace("90\n7\n10\n999\n20\n999\n", ""));
    assert_covers(bounds(&d), [100.0, 50.0], [100.0, 70.0]);
    let options = SaveOptions { version: Some(Version::R2018), binary: false };
    let dwg = write_with(&d, "case.dwg", &options).unwrap();
    let again = cadcraft_io::read(&dwg, "case.dwg").unwrap();
    assert_eq!(again.model.iter().count(), 1, "the drawn reference is not written beside the view");
    let e = again.model.iter().next().unwrap();
    let EntityKind::Insert(reference) = &e.kind else { panic!("{:?}", e.kind) };
    assert_eq!(reference.block, "VIEW_A");
    assert_covers(entity_bounds(&again, e, 0), [100.0, 50.0], [100.0, 70.0]);
}
