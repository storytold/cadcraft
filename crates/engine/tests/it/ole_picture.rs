//! A bitmap inside an OLE2FRAME (what AutoCAD stores for a picture pasted with Ctrl+V) is
//! decoded when the drawing is opened and drawn inside the frame; the object itself is untouched.

use crate::temp_dir::TempDir;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, OleKey, RawTag, Space, Unknown, ole_key};

/// The OLE data of a picture 2 pixels wide and 1 high (a compound file with a `CONTENTS` stream
/// holding a 24-bit DIB), as the hex of the 310 groups.
const OLE_HEX: &str = concat!(
    "8055000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000000000000000000000000000000000000000000000000D0CF11E0A1B11AE10000000000000000000000000000",
    "00003E000300FEFF0900060000000000000000000000010000000200000000000000001000000100000001000000FEFFFFFF",
    "0000000003000000FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF28000000020000000100",
    "0000010018000000000000000000000000000000000000000000000000000000FF0000FF0000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000FEFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFF52006F006F007400200045006E0074007200790000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000016000501FFFFFFFFFFFFFFFF01000000000000000000",
    "00000000000000000000000000000000000000000000000000000000000000000000400000000000000043004F004E005400",
    "45004E0054005300000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000012000201FFFFFFFFFFFFFFFFFFFFFFFF00000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000003000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF00000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000FEFFFFFFFEFFFFFFFEFFFFFFFDFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
);

fn frame(data: &str) -> Unknown {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut tags = vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0")];
    for chunk in data.split_whitespace().collect::<String>().as_bytes().chunks(254) {
        tags.push(tag(310, std::str::from_utf8(chunk).unwrap()));
    }
    Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() }
}

fn open(u: Unknown) -> (Session, TempDir) {
    use cadcraft_engine::cmd::file::{IoHooks, set_image_decoder, set_io};
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(u)).unwrap();
    let dir = TempDir::new("ole-picture");
    std::fs::write(dir.path_str("ole.dxf"), cadcraft_io::write(&d, "ole.dxf").unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("open", &serde_json::json!({ "path": dir.path_str("ole.dxf") })).unwrap();
    (s, dir)
}

/// The picture key of the first object in model space.
fn key(d: &Drawing) -> OleKey {
    d.model.iter().find_map(|e| if let EntityKind::Unknown(u) = &e.kind { ole_key(&u.tags) } else { None }).expect("an object")
}

#[test]
fn a_bitmap_in_an_ole_frame_is_loaded_and_drawn_and_the_object_is_unchanged() {
    let before = frame(OLE_HEX);
    let (s, _dir) = open(before.clone());
    let d = s.doc().unwrap();
    let r = d.rasters.get_ole(key(d)).expect("the picture is loaded");
    assert_eq!((r.width(), r.height()), (2, 1));
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "the picture is drawn");
    let data = |u: &Unknown| u.tags.iter().filter(|t| t.code == 310).map(|t| t.value.clone()).collect::<Vec<_>>().concat();
    let kept = d.model.iter().find_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(data(u)) } else { None });
    assert_eq!(kept, Some(data(&before)), "the OLE data is kept as it was read");
}

#[test]
fn an_ole_frame_without_a_bitmap_is_the_frame_only() {
    let (s, _dir) = open(frame("0102030405060708"));
    let d = s.doc().unwrap();
    assert!(d.rasters.get_ole(key(d)).is_none());
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    assert!(list.images.is_empty());
    assert_eq!(list.prims.len(), 1, "the frame is still drawn");
}

#[test]
fn a_copy_and_a_moved_object_still_show_the_picture() {
    let (mut s, _dir) = open(frame(OLE_HEX));
    let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("copy", &serde_json::json!({ "handles": [h], "delta": [0, 50] })).unwrap();
    s.execute("move", &serde_json::json!({ "handles": [h], "delta": [30, 0] })).unwrap();
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 2, "the moved original and its copy both show the picture");
}

#[test]
fn a_loaded_picture_is_drawn_even_when_the_object_also_has_partial_proxy_graphics() {
    let mut u = frame(OLE_HEX);
    // Proxy graphics that draw only a line: the picture is the whole object, so it is the one drawn.
    u.graphics = vec![cadcraft_engine::doc::Entity {
        handle: cadcraft_engine::doc::Handle(0),
        common: Common::default(),
        kind: EntityKind::Line(cadcraft_engine::doc::Line {
            a: cadcraft_engine::geom::Vec3::new(0.0, 0.0, 0.0),
            b: cadcraft_engine::geom::Vec3::new(5.0, 5.0, 0.0),
        }),
    }];
    let mut d = Drawing::new_imperial();
    d.rasters.insert_ole(ole_key(&u.tags).unwrap(), std::sync::Arc::new(cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap()));
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(u)).unwrap();
    let list = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "the picture is drawn, not only the proxy line");
}

#[test]
fn the_data_of_an_ole_object_is_read_after_its_own_marker_not_from_the_entity_section() {
    let mut u = frame(OLE_HEX);
    let with_marker = |tags: Vec<RawTag>| {
        let mut out = vec![RawTag { code: 100, value: "AcDbEntity".into() }, RawTag { code: 310, value: "AABBCCDD".into() }];
        out.push(RawTag { code: 100, value: "AcDbOle2Frame".into() });
        out.extend(tags);
        out
    };
    let plain = key_of(&u);
    u.tags = with_marker(u.tags);
    assert_eq!(key_of(&u), plain, "310 groups of the entity section are not the object's data");
    assert!(!cadcraft_engine::doc::ole_data(&u.tags, usize::MAX).starts_with(&[0xAA, 0xBB]));
}

fn key_of(u: &Unknown) -> Option<OleKey> {
    ole_key(&u.tags)
}

/// The OLE data of a metafile 40 x 20 pixels with a red rectangle in the middle, as the hex of the 310 groups.
const EMF_HEX: &str = concat!(
    "8055000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000000000000000000000000000000000000000000000000D0CF11E0A1B11AE10000000000000000000000000000",
    "00003E000300FEFF0900060000000000000000000000010000000200000000000000001000000100000001000000FEFFFFFF",
    "0000000003000000FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFB4000000010000005800",
    "0000000000000000000027000000130000000000000000000000000000000000000020454D46000001000000000000000000",
    "000000000000000000000000000000000000000000000000000000000000000027000000180000000100000000000000FF00",
    "000000000000250000000C00000001000000250000000C000000080000802B000000180000000A000000050000001E000000",
    "0F0000000E000000140000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000100000002000000FEFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFF52006F006F007400200045006E0074007200790000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000016000501FFFFFFFFFFFFFFFF01000000000000000000",
    "00000000000000000000000000000000000000000000000000000000000000000000C00000000000000043004F004E005400",
    "45004E0054005300000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000012000201FFFFFFFFFFFFFFFFFFFFFFFF00000000000000000000000000000000000000000000000000000000",
    "000000000000000000000000B800000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "00000000000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF00000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000FEFFFFFFFEFFFFFFFEFFFFFFFDFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
);

#[test]
fn a_metafile_in_an_ole_frame_is_played_onto_a_picture_and_the_object_is_unchanged() {
    let before = frame(EMF_HEX);
    let (s, _dir) = open(before.clone());
    let d = s.doc().unwrap();
    let r = d.rasters.get_ole(key(d)).expect("the metafile is drawn onto a picture");
    let at = |fx: f64, fy: f64| r.pixel((fx * f64::from(r.width())) as u32, (fy * f64::from(r.height())) as u32).unwrap();
    assert_eq!(at(0.5, 0.5), [255, 0, 0, 255], "the red rectangle in the middle");
    assert_eq!(at(0.05, 0.05), [255, 255, 255, 255], "white around it");
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "the picture is drawn");
    let data = |u: &Unknown| u.tags.iter().filter(|t| t.code == 310).map(|t| t.value.clone()).collect::<Vec<_>>().concat();
    let kept = d.model.iter().find_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(data(u)) } else { None });
    assert_eq!(kept, Some(data(&before)), "the OLE data is kept as it was read");
}

#[test]
fn the_picture_of_an_object_in_an_attached_xref_is_loaded() {
    let (_first, dir) = open(frame(OLE_HEX));
    // Another drawing, with no picture of its own, attaches the one that was just written.
    let mut s = Session::new();
    s.execute("xattach", &serde_json::json!({ "path": dir.path_str("ole.dxf"), "name": "PIC", "at": [0, 0] })).unwrap();
    let d = s.doc().unwrap();
    let block = d.block("PIC").expect("the xref block");
    let key = block
        .entities
        .iter()
        .find_map(|e| if let EntityKind::Unknown(u) = &e.kind { ole_key(&u.tags) } else { None })
        .expect("an OLE object came in with the xref");
    assert!(d.rasters.get_ole(key).is_some(), "its picture is decoded");
}

#[test]
fn the_pictures_of_a_detached_xref_are_released() {
    let (_first, dir) = open(frame(OLE_HEX));
    let mut s = Session::new();
    s.execute("xattach", &serde_json::json!({ "path": dir.path_str("ole.dxf"), "name": "PIC", "at": [0, 0] })).unwrap();
    assert!(!s.doc().unwrap().rasters.is_empty(), "the xref's picture is loaded");
    s.execute("-xref", &serde_json::json!({ "option": "detach", "names": "PIC" })).unwrap();
    assert!(s.doc().unwrap().rasters.is_empty(), "nothing uses it any more");
}

#[test]
fn an_xref_repointed_with_the_path_option_shows_the_picture_of_the_new_file() {
    let (_first, dir) = open(frame(OLE_HEX));
    let empty = cadcraft_io::write(&Drawing::new_imperial(), "empty.dxf").unwrap();
    std::fs::write(dir.path_str("empty.dxf"), empty).unwrap();
    let mut s = Session::new();
    s.execute("xattach", &serde_json::json!({ "path": dir.path_str("empty.dxf"), "name": "PIC", "at": [0, 0] })).unwrap();
    assert!(s.doc().unwrap().rasters.is_empty(), "the file it points at first has no picture");
    s.execute("-xref", &serde_json::json!({ "option": "path", "names": "PIC", "path": dir.path_str("ole.dxf") })).unwrap();
    assert!(!s.doc().unwrap().rasters.is_empty(), "the picture of the file it points at now is loaded");
}

/// A drawing with the picture's frame in model space (corners (0, 10) and (20, 0)) and layout "A"
/// holding a line from (0, 0) to (100, 50), saved on that layout (`$TILEMODE` 0) or on Model (1);
/// with `sheet`, the layout's sheet viewport (centre, height). The header stores no view, so OPEN
/// fits the extents, and again once the picture is loaded.
fn open_with_layout(tilemode: i32, sheet: Option<(cadcraft_engine::geom::Vec2, f64)>) -> (Session, TempDir) {
    use cadcraft_engine::cmd::file::{IoHooks, set_image_decoder, set_io};
    use cadcraft_engine::doc::{Layout, Line, Viewport};
    use cadcraft_engine::geom::Vec3;
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let mut d = Drawing::new_imperial();
    d.layouts = vec![Layout::new("A", 1)].into();
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(frame(OLE_HEX))).unwrap();
    let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
    d.add(&Space::Paper("A".into()), Common::default(), line).unwrap();
    if let Some((center, height)) = sheet {
        let vp = Viewport { center: center.to3(0.0), width: height * 1.5, height, id: 1, ..Viewport::default() };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    }
    let text = String::from_utf8(cadcraft_io::write(&d, "l.dxf").unwrap()).unwrap();
    // The writer stores the view it frames the drawing with, in the *Active VPORT (12/22): drop its
    // centre, so the file stores no view and OPEN fits the extents.
    let mut out = String::new();
    let (mut in_active, mut dropped) = (false, 0);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    for pair in lines.chunks(2) {
        let (code, value) = (pair[0].trim(), pair.get(1).map_or("", |v| v.trim()));
        if code == "0" {
            in_active = false;
        }
        if code == "2" && value.eq_ignore_ascii_case("*Active") {
            in_active = true;
        }
        if in_active && (code == "12" || code == "22") {
            dropped += 1;
            continue;
        }
        out.push_str(&pair.concat());
        if code == "2" && value == "HEADER" {
            let nl = if pair[0].ends_with("\r\n") { "\r\n" } else { "\n" };
            out.push_str(&format!("  9{nl}$TILEMODE{nl} 70{nl}{tilemode}{nl}"));
        }
    }
    assert_eq!(dropped, 2, "one *Active record, one centre");
    let back = cadcraft_io::read(out.as_bytes(), "l.dxf").unwrap();
    assert!(back.header.saved_view().is_none(), "the file stores no view");
    let dir = TempDir::new("ole-picture-layout");
    std::fs::write(dir.path_str("l.dxf"), out).unwrap();
    let mut s = Session::new();
    s.execute("open", &serde_json::json!({ "path": dir.path_str("l.dxf") })).unwrap();
    (s, dir)
}

/// The view OPEN gives extents `e` on the session's 1200 x 800 canvas: centred, the larger of the
/// height and the width at that aspect, with 10% to spare.
fn model_fit(e: cadcraft_engine::geom::Bounds2) -> (cadcraft_engine::geom::Vec2, f64) {
    (e.center(), e.height().max(e.width() / 1.5) * 1.1)
}

fn near(a: cadcraft_engine::geom::Vec2, b: cadcraft_engine::geom::Vec2) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
}

#[test]
fn loading_the_picture_does_not_fit_the_model_over_the_sheet_view_of_the_layout_shown() {
    use cadcraft_engine::geom::Vec2;
    let (mut s, _dir) = open_with_layout(0, Some((Vec2::new(30.0, 20.0), 60.0)));
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    assert!(s.doc().unwrap().rasters.get_ole(key(s.doc().unwrap())).is_some(), "the picture is loaded");
    let v = s.state().unwrap().view();
    assert_eq!((v.center, v.height), (Vec2::new(30.0, 20.0), 60.0), "the sheet view the file holds");
    // The Model tab is fitted to the extents with the picture.
    let ext = s.doc().unwrap().extents(&Space::Model);
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    let m = s.state().unwrap().view();
    let (center, height) = model_fit(ext);
    assert!(near(m.center, center) && (m.height - height).abs() < 1e-9, "{m:?} for {ext:?}");
}

#[test]
fn loading_the_picture_does_not_fit_the_model_over_a_layout_fitted_to_its_content() {
    use cadcraft_engine::geom::Vec2;
    let (mut s, _dir) = open_with_layout(0, None);
    assert_eq!(s.state().unwrap().space, Space::Paper("A".into()));
    // The layout has no sheet view: it is fitted to its line (0, 0) - (100, 50), 15% to spare.
    let v = s.state().unwrap().view();
    let height = (50.0_f64).max(100.0 / 1.5) * 1.15;
    assert!(near(v.center, Vec2::new(50.0, 25.0)) && (v.height - height).abs() < 1e-9, "{v:?}");
    let ext = s.doc().unwrap().extents(&Space::Model);
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    let m = s.state().unwrap().view();
    let (center, height) = model_fit(ext);
    assert!(near(m.center, center) && (m.height - height).abs() < 1e-9, "{m:?} for {ext:?}");
}

#[test]
fn loading_the_picture_still_fits_the_model_tab_a_drawing_opens_on() {
    let (s, _dir) = open_with_layout(1, None);
    assert_eq!(s.state().unwrap().space, Space::Model);
    let ext = s.doc().unwrap().extents(&Space::Model);
    let v = s.state().unwrap().view();
    let (center, height) = model_fit(ext);
    assert!(near(v.center, center) && (v.height - height).abs() < 1e-9, "{v:?} for {ext:?}");
}
