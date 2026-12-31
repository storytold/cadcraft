//! PASTEIMAGE: a picture from the system clipboard becomes an embedded OLE object in the drawing
//! (a bitmap inside an OLE2FRAME), so it is in the drawing file itself and shows again when the
//! drawing is saved and opened. Bytes that are not a PNG that reads are refused.

use cadcraft_engine::cmd::file::{base64_encode, set_image_decoder};
use cadcraft_engine::doc::{EntityKind, OleKey, Raster, Unknown, ole_key};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::json;

use crate::temp_dir::TempDir;

fn hooks() {
    crate::refedit_xref::hooks();
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A PNG file of `w` x `h` pixels.
fn png_sized(w: u32, h: u32) -> Vec<u8> {
    let px: Vec<u8> = (0..w * h).flat_map(|i| [(i * 30 % 256) as u8, 255 - (i * 30 % 256) as u8, 7, 255]).collect();
    cadcraft_io::raster::encode_png(&Raster::new(w, h, px).unwrap()).unwrap()
}

/// A PNG file of 4 x 2 pixels, like a small screenshot.
fn png() -> Vec<u8> {
    png_sized(4, 2)
}

/// The picture key of the first object.
fn key(s: &Session) -> OleKey {
    frames(s).first().and_then(|u| ole_key(&u.tags)).expect("an object")
}

fn frames(s: &Session) -> Vec<Unknown> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u.clone()) } else { None }).collect()
}

#[test]
fn a_clipboard_picture_becomes_an_ole_frame_at_the_point_and_is_shown() {
    hooks();
    let mut s = Session::new();
    s.start_paste_image(&png()).unwrap();
    s.input(Input::Point(Vec2::new(10.0, 20.0))).unwrap();
    let all = frames(&s);
    assert_eq!(all.len(), 1);
    assert!(all[0].is_ole_frame());
    let shown = s.doc().unwrap().rasters.get_ole(key(&s)).map(|r| (r.width(), r.height()));
    assert_eq!(shown, Some((4, 2)), "the picture is shown at once");
}

#[test]
fn the_picture_is_in_the_saved_drawing_and_reads_back_with_the_same_pixels() {
    hooks();
    let dir = TempDir::new("paste-image-ole");
    let mut s = Session::new();
    s.start_paste_image(&png_sized(40, 30)).unwrap();
    s.input(Input::Point(Vec2::new(5.0, 6.0))).unwrap();
    let path = dir.path_str("plan.dxf");
    s.execute("saveas", &json!({ "path": path })).unwrap();

    // Readers of the file look for the subclass markers before the object's groups.
    let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    let ole = text.find("OLE2FRAME").expect("the frame is in the file");
    let marker = |name: &str| text[ole..].find(&format!("\n100\n{name}\n")).unwrap_or_else(|| panic!("{name} is missing"));
    let data = text[ole..].find("\n310\n").expect("the object data is in the file");
    assert!(marker("AcDbEntity") < marker("AcDbOle2Frame") && marker("AcDbOle2Frame") < data, "markers come first, in order");

    let mut again = Session::new();
    again.execute("open", &json!({ "path": path })).unwrap();
    let r = again.doc().unwrap().rasters.get_ole(key(&again)).expect("the picture is read from the drawing");
    let want = cadcraft_io::raster::decode(&png_sized(40, 30)).unwrap();
    assert_eq!((r.width(), r.height()), (want.width(), want.height()));
    for (x, y) in [(0, 0), (39, 0), (0, 29), (13, 17), (39, 29)] {
        assert_eq!(r.pixel(x, y), want.pixel(x, y), "pixel {x},{y}");
    }
}

#[test]
fn recover_loads_pictures_and_xrefs_without_marking_repairs_or_copies_as_saved() {
    use cadcraft_engine::doc::{Common, Drawing, Line, Space};
    use cadcraft_engine::geom::Vec3;

    hooks();
    let dir = TempDir::new("recover-references");
    dir.file("map.png", png());
    let mut source = Drawing::new_metric();
    let line = |a, b| EntityKind::Line(Line { a, b });
    source.add(&Space::Model, Common::default(), line(Vec3::ZERO, Vec3::new(10.0, 5.0, 0.0))).unwrap();
    dir.file("site.dxf", cadcraft_io::write(&source, "site.dxf").unwrap());
    let host = dir.file("host.dxf", cadcraft_io::write(&Drawing::new_metric(), "host.dxf").unwrap());
    let mut author = Session::new();
    author.execute("open", &json!({ "path": host })).unwrap();
    author.execute("imageattach", &json!({ "path": "map.png" })).unwrap();
    author.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 20], "width": 10 })).unwrap();
    author.execute("xattach", &json!({ "path": "site.dxf", "name": "SITE" })).unwrap();
    author.execute("qsave", &json!({})).unwrap();

    let mut damaged = cadcraft_io::read(&std::fs::read(&host).unwrap(), &host).unwrap();
    damaged.add(&Space::Model, Common::default(), line(Vec3::ZERO, Vec3::ZERO)).unwrap();
    let damaged = dir.file("damaged.dxf", cadcraft_io::write(&damaged, "damaged.dxf").unwrap());
    for (path, copy, repaired) in [(&host, false, false), (&host, true, false), (&damaged, false, true)] {
        let mut recovered = Session::new();
        let result = recovered.execute("recover", &json!({ "path": path, "copy": copy })).unwrap();
        assert_eq!(result["fixed"].as_u64().unwrap() > 0, repaired, "{result}");
        let d = recovered.doc().unwrap();
        assert!(d.rasters.get_ole(key(&recovered)).is_some(), "the embedded picture is loaded");
        assert!(d.rasters.get("map.png").is_some(), "the external image is loaded relative to the source");
        assert_eq!(d.block("SITE").unwrap().entities.len(), 1, "the xref is loaded");
        let st = recovered.state().unwrap();
        assert_eq!(st.is_dirty(), repaired || copy, "only repairs and unsaved copies need saving");
        assert_eq!(st.path.as_ref(), (!copy).then_some(path), "a recovered copy has no save path");
    }
}

#[test]
fn a_big_picture_under_the_bitmap_limit_is_stored_whole() {
    hooks();
    let mut s = Session::new();
    // About 8 MB of pixels: the compound file's tables take a stream of any size under the bitmap limit, so nothing is halved.
    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png_sized(1700, 1700)), "at": [0, 0], "width": 10 })).unwrap();
    assert_eq!(r["pixels"][0].as_f64(), Some(1700.0));
    let shown = s.doc().unwrap().rasters.get_ole(key(&s)).expect("the picture is shown");
    assert!(shown.width() >= 1700 && shown.height() >= 1700, "not made smaller: {} x {}", shown.width(), shown.height());
    assert_eq!(frames(&s).len(), 1);
}

#[test]
fn without_a_width_the_picture_is_half_as_tall_as_the_view_and_a_width_is_taken_as_given() {
    hooks();
    let mut s = Session::new();
    let view = s.execute("getvar", &json!({ "name": "VIEWSIZE" })).unwrap()["value"].as_f64().unwrap();
    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0] })).unwrap();
    let size = r["size"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(size[1] < view && size[1] > view / 4.0, "the picture {size:?} is a part of the view {view}");
    assert!((size[0] / size[1] - 2.0).abs() < 1e-9, "the picture keeps its proportions: 4 x 2 pixels");

    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0], "width": 40 })).unwrap();
    assert_eq!(r["size"][0].as_f64(), Some(40.0));
}

#[test]
fn bytes_that_are_not_a_png_that_reads_are_refused_and_add_nothing() {
    hooks();
    let mut s = Session::new();
    let mut cut = png();
    cut.truncate(20);
    for (what, bytes) in [("text", b"not a picture".to_vec()), ("a cut PNG", cut), ("a JPEG", vec![0xff, 0xd8, 0xff, 0xe0, 0, 0x10])] {
        assert!(s.start_paste_image(&bytes).is_err(), "{what}");
        assert!(s.execute("pasteimage", &json!({ "data": base64_encode(&bytes) })).is_err(), "{what}");
    }
    assert!(s.execute("pasteimage", &json!({ "data": "%%%" })).is_err(), "not base64");
    assert!(s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": "here" })).is_err());
    assert!(frames(&s).is_empty());
}

#[test]
fn enter_after_a_paste_asks_for_another_point_with_the_same_picture() {
    hooks();
    let mut s = Session::new();
    s.start_paste_image(&png()).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    assert!(s.running.is_none());
    s.input(Input::Enter).unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("pasteimage"), "Enter repeats the command");
    s.input(Input::Point(Vec2::new(30.0, 0.0))).unwrap();
    assert_eq!(frames(&s).len(), 2);
}

#[test]
fn a_copy_and_a_moved_picture_still_show_it() {
    hooks();
    let mut s = Session::new();
    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0], "width": 8 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    s.execute("copy", &json!({ "handles": [h], "delta": [0, 50] })).unwrap();
    s.execute("move", &json!({ "handles": [h], "delta": [30, 0] })).unwrap();
    let d = s.doc().unwrap();
    let list = cadcraft_render::build(d, &cadcraft_engine::doc::Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 2, "the original, moved, and its copy both show the picture");
}

#[test]
fn the_picture_shown_is_the_one_stored_laid_over_white() {
    hooks();
    let mut s = Session::new();
    // A fully transparent pixel is stored white (the object holds a plain bitmap), and is shown white.
    let clear = cadcraft_io::raster::encode_png(&Raster::new(2, 1, vec![10, 20, 30, 0, 10, 20, 30, 255]).unwrap()).unwrap();
    s.execute("pasteimage", &json!({ "data": base64_encode(&clear), "at": [0, 0], "width": 8 })).unwrap();
    let shown = s.doc().unwrap().rasters.get_ole(key(&s)).cloned().expect("shown");
    assert_eq!(shown.pixel(0, 0), Some([255, 255, 255, 255]));
    assert_eq!(shown.pixel(1, 0), Some([10, 20, 30, 255]));
}

#[test]
fn a_picture_pasted_into_another_drawing_is_shown_there() {
    hooks();
    let mut s = Session::new();
    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0], "width": 8 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    s.execute("copyclip", &json!({ "handles": [h] })).unwrap();
    s.new_drawing(true);
    s.execute("pasteclip", &json!({ "at": [5, 5] })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(frames(&s).len(), 1, "the object is in the new drawing");
    let list = cadcraft_render::build(d, &cadcraft_engine::doc::Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "and shows its picture at once");
}

#[test]
fn a_refused_clipboard_picture_leaves_the_last_good_one_to_repeat() {
    hooks();
    let mut s = Session::new();
    s.start_paste_image(&png()).unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    assert!(s.start_paste_image(b"not a png").is_err());
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::new(30.0, 0.0))).unwrap();
    assert_eq!(frames(&s).len(), 2, "Enter pasted the good picture again, not the refused bytes");
}

#[test]
fn a_picture_pasted_from_the_system_clipboard_text_of_another_window_is_shown() {
    hooks();
    let mut a = Session::new();
    let r = a.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0], "width": 8 })).unwrap();
    a.execute("copyclip", &json!({ "handles": [r["handle"].as_str().unwrap()] })).unwrap();
    let text = cadcraft_engine::cmd::clipboard::system_text(&a).expect("DXF text");
    let mut b = Session::new();
    assert!(cadcraft_engine::cmd::clipboard::load_system_text(&mut b, &text));
    b.execute("pasteclip", &json!({ "at": [5, 5] })).unwrap();
    let list = cadcraft_render::build(b.doc().unwrap(), &cadcraft_engine::doc::Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "the picture comes with the text, read from the object");
}

#[test]
fn a_frame_whose_corner_would_overflow_is_refused_and_adds_nothing() {
    hooks();
    let mut s = Session::new();
    let e = s.execute("pasteimage", &json!({ "data": base64_encode(&png_sized(1, 1)), "at": [1e308, 0], "width": 1e308 })).unwrap_err();
    assert!(e.to_string().contains("too small or too large"), "{e}");
    assert!(frames(&s).is_empty());
}

#[test]
fn a_one_pixel_high_picture_under_the_bitmap_limit_is_stored_whole_and_a_collapsed_frame_is_refused() {
    hooks();
    let mut s = Session::new();
    // 2 400 000 pixels wide and one high: a long table, but under the bitmap limit, so nothing is halved.
    let wide = png_sized(2_400_000, 1);
    s.execute("pasteimage", &json!({ "data": base64_encode(&wide), "at": [0, 0], "width": 10 })).unwrap();
    assert_eq!(frames(&s).len(), 1);
    // Its bitmap is three bytes a pixel (7.2 MB); halved, the object would hold at most half of that.
    let stored: usize = frames(&s)[0].tags.iter().find(|t| t.code == 90).and_then(|t| t.value.parse().ok()).expect("the object's size");
    assert!(stored > 7_000_000, "not made smaller: {stored} bytes");
    // The width vanishes against the insertion point: the frame would have no size.
    let e = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [1e20, 1e20], "width": 1 })).unwrap_err();
    assert!(e.to_string().contains("too small or too large"), "{e}");
    assert_eq!(frames(&s).len(), 1);
}

#[test]
fn a_metafile_from_the_clipboard_is_kept_as_it_is_and_shown_as_a_picture() {
    hooks();
    let source = crate::ole_picture::frame(crate::ole_picture::EMF_HEX);
    let emf = cadcraft_engine::doc::ole_emf_bytes(&cadcraft_engine::doc::ole_data(&source.tags, usize::MAX)).expect("a metafile");
    let mut s = Session::new();
    s.start_paste_image(&emf).unwrap();
    s.input(Input::Point(Vec2::new(3.0, 4.0))).unwrap();
    let all = frames(&s);
    assert_eq!(all.len(), 1);
    assert!(all[0].is_ole_frame());
    let kept = cadcraft_engine::doc::ole_emf_bytes(&cadcraft_engine::doc::ole_data(&all[0].tags, usize::MAX));
    assert_eq!(kept.as_deref(), Some(emf.as_slice()), "the object holds the metafile itself, not a bitmap of it");
    assert!(s.doc().unwrap().rasters.get_ole(key(&s)).is_some(), "it is shown at once");
}

#[test]
fn a_metafile_the_drawing_would_not_read_back_is_not_pasted() {
    hooks();
    let source = crate::ole_picture::frame(crate::ole_picture::EMF_HEX);
    let mut emf = cadcraft_engine::doc::ole_emf_bytes(&cadcraft_engine::doc::ole_data(&source.tags, usize::MAX)).expect("a metafile");
    // A version no metafile has: shown now, it would vanish when the drawing is opened again.
    emf[44..48].copy_from_slice(&7u32.to_le_bytes());
    let mut s = Session::new();
    assert!(s.start_paste_image(&emf).is_err());
    assert!(frames(&s).is_empty());
}

#[test]
fn a_picture_whose_bitmap_the_reader_would_refuse_is_stored_smaller_and_shown() {
    hooks();
    let mut s = Session::new();
    // 6700 x 6700 pixels at three bytes each is over the 128 MB a stored bitmap may take.
    let (w, h) = (6700, 6700);
    let big = Raster::new(w, h, [200u8, 100, 50, 255].repeat(w as usize * h as usize)).unwrap();
    let png = cadcraft_io::raster::encode_png(&big).unwrap();
    drop(big);
    s.execute("pasteimage", &json!({ "data": base64_encode(&png), "at": [0, 0], "width": 10 })).unwrap();
    let shown = s.doc().unwrap().rasters.get_ole(key(&s)).expect("the picture is shown");
    assert!(shown.width() < w && shown.height() < h, "stored smaller: {} x {}", shown.width(), shown.height());
    assert_eq!(shown.pixel(0, 0), Some([200, 100, 50, 255]), "the same picture, smaller");
}
