//! PASTEIMAGE: a picture from the system clipboard becomes a PNG file next to the saved drawing
//! and an IMAGE that names it, so it is still there when the drawing is opened again. A drawing
//! not saved yet, or bytes that are not a PNG that reads, are refused before anything is written.

use cadcraft_engine::cmd::file::{IoHooks, base64_encode, set_image_decoder, set_io};
use cadcraft_engine::doc::{EntityKind, Image, Raster};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::json;

use crate::temp_dir::TempDir;

fn hooks() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A PNG file of 4 x 2 pixels, like a small screenshot.
fn png() -> Vec<u8> {
    let px: Vec<u8> = (0..8u8).flat_map(|i| [i * 30, 255 - i * 30, 7, 255]).collect();
    cadcraft_io::raster::encode_png(&Raster::new(4, 2, px).unwrap()).unwrap()
}

/// A session whose drawing is saved as `plan.dxf` in `dir`.
fn saved(dir: &TempDir) -> Session {
    hooks();
    let mut s = Session::new();
    s.execute("saveas", &json!({ "path": dir.path_str("plan.dxf") })).unwrap();
    s
}

fn images(s: &Session) -> Vec<Image> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.clone()) } else { None }).collect()
}

fn pasted_files(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(&**dir).unwrap().filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.starts_with("pasted-image")).collect();
    names.sort();
    names
}

#[test]
fn a_clipboard_picture_is_saved_next_to_the_drawing_and_placed_at_the_point() {
    let dir = TempDir::new("paste-image");
    let mut s = saved(&dir);
    s.start_paste_image(&png()).unwrap();
    s.input(Input::Point(Vec2::new(10.0, 20.0))).unwrap();

    let all = images(&s);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].insert.x, all[0].insert.y), (10.0, 20.0));
    assert_eq!(pasted_files(&dir), ["pasted-image-1.png"]);
    assert_eq!(std::fs::read(dir.path_str("pasted-image-1.png")).unwrap(), png(), "the file holds the picture as it was copied");

    // A second picture takes the next name, and never replaces the first.
    s.start_paste_image(&png()).unwrap();
    s.input(Input::Point(Vec2::new(50.0, 20.0))).unwrap();
    assert_eq!(pasted_files(&dir), ["pasted-image-1.png", "pasted-image-2.png"]);
    assert_eq!(images(&s).len(), 2);

    // The drawing opened again finds the pictures: the files are where it says.
    s.execute("qsave", &json!({})).unwrap();
    let mut again = Session::new();
    again.execute("open", &json!({ "path": dir.path_str("plan.dxf") })).unwrap();
    let listed = again.execute("image", &json!({})).unwrap()["images"].clone();
    assert!(listed.as_array().unwrap().iter().all(|i| i["status"] == "Loaded"), "{listed}");
    assert_eq!(listed.as_array().unwrap().len(), 2);
}

#[test]
fn without_a_width_the_picture_is_half_as_tall_as_the_view_and_a_width_is_taken_as_given() {
    let dir = TempDir::new("paste-image-size");
    let mut s = saved(&dir);
    let view = s.execute("getvar", &json!({ "name": "VIEWSIZE" })).unwrap()["value"].as_f64().unwrap();
    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0] })).unwrap();
    let size = r["size"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(size[1] < view && size[1] > view / 4.0, "the picture {size:?} is a part of the view {view}");
    assert!((size[0] / size[1] - 2.0).abs() < 1e-9, "the picture keeps its proportions: 4 x 2 pixels");

    let r = s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": [0, 0], "width": 40 })).unwrap();
    assert_eq!(r["size"][0].as_f64(), Some(40.0));
}

#[test]
fn a_drawing_not_saved_yet_is_told_to_save_and_nothing_is_started() {
    hooks();
    let mut s = Session::new();
    let err = s.start_paste_image(&png()).unwrap_err().to_string();
    assert!(err.contains("save the drawing first"), "{err}");
    assert!(s.execute("pasteimage", &json!({ "data": base64_encode(&png()) })).is_err());
    assert!(images(&s).is_empty());
}

#[test]
fn bytes_that_are_not_a_png_that_reads_are_refused_and_leave_no_file() {
    let dir = TempDir::new("paste-image-bad");
    let mut s = saved(&dir);
    let mut cut = png();
    cut.truncate(20);
    for (what, bytes) in [("text", b"not a picture".to_vec()), ("a cut PNG", cut), ("a JPEG", vec![0xff, 0xd8, 0xff, 0xe0, 0, 0x10])] {
        assert!(s.start_paste_image(&bytes).is_err(), "{what}");
        assert!(s.execute("pasteimage", &json!({ "data": base64_encode(&bytes) })).is_err(), "{what}");
    }
    assert!(s.execute("pasteimage", &json!({ "data": "%%%" })).is_err(), "not base64");
    // A point that is not a point is refused before the file is written.
    assert!(s.execute("pasteimage", &json!({ "data": base64_encode(&png()), "at": "here" })).is_err());
    assert!(pasted_files(&dir).is_empty(), "{:?}", pasted_files(&dir));
    assert!(images(&s).is_empty());
}
