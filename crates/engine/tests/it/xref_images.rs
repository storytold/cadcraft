//! The images of a referenced drawing (#4814): relative paths are from that drawing's folder, they
//! are loaded with it, and an edit in place leaves their names in its file alone.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Raster};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The paths of the images among these objects.
fn paths<'a>(entities: impl Iterator<Item = &'a EntityKind>) -> Vec<String> {
    entities.filter_map(|k| if let EntityKind::Image(i) = k { Some(i.path.clone()) } else { None }).collect()
}

/// The grey each image of block `name` shows; `None` for one that is not loaded.
fn shown(s: &Session, name: &str) -> Vec<Option<u8>> {
    let d = s.doc().unwrap();
    let paths = paths(d.block(name).unwrap().entities.iter().map(|e| &e.kind));
    paths.iter().map(|p| d.rasters.get(p).map(|r| r.rgba()[0])).collect()
}

/// `parts/part.dxf` with images `seal.png` (grey 10) in the drawing and in a block `B`, and `gone.png`,
/// which is nowhere; and a drawing `job/job.dxf` in a folder with a `seal.png` of its own (grey 200).
fn files(dir: &TempDir) -> Session {
    crate::refedit_xref::hooks();
    cadcraft_engine::cmd::file::set_image_decoder(|bytes| cadcraft_io::raster::decode(bytes).map_err(|e| e.to_string()));
    for (folder, grey) in [("parts", 10), ("job", 200)] {
        std::fs::create_dir_all(dir.path_str(folder)).unwrap();
        let seal = Raster::new(1, 1, vec![grey, grey, grey, 255]).unwrap();
        dir.file(&format!("{folder}/seal.png"), cadcraft_io::raster::encode_png(&seal).unwrap());
    }
    dir.file("parts/gone.png", std::fs::read(dir.path_str("parts/seal.png")).unwrap());
    let mut part = Session::new();
    run(&mut part, "saveas", json!({ "path": dir.path_str("parts/part.dxf") }));
    let attach = |s: &mut Session, path: &str| run(s, "imageattach", json!({ "path": path, "at": [0, 0], "width": 2 }))["handle"].clone();
    let in_block = attach(&mut part, "seal.png");
    run(&mut part, "block", json!({ "name": "B", "base": [0, 0], "handles": [in_block], "keep": "delete" }));
    run(&mut part, "insert", json!({ "name": "B", "at": [5, 0] }));
    attach(&mut part, "seal.png");
    attach(&mut part, "gone.png");
    run(&mut part, "qsave", json!({}));
    std::fs::remove_file(dir.path_str("parts/gone.png")).unwrap();
    let mut job = Session::new();
    run(&mut job, "saveas", json!({ "path": dir.path_str("job/job.dxf") }));
    run(&mut job, "xattach", json!({ "path": "../parts/part.dxf" }));
    run(&mut job, "qsave", json!({}));
    job
}

/// The pictures of an xref come from its own folder: when it is attached, reloaded, opened again and
/// bound.
#[test]
fn an_xrefs_images_are_found_from_its_folder() {
    let dir = TempDir::new("xref-images");
    let mut s = files(&dir);
    let want = [Some(10), None];
    assert_eq!((shown(&s, "part").as_slice(), shown(&s, "part|B").as_slice()), (&want[..], &want[..1]), "attached");
    run(&mut s, "-xref", json!({ "option": "unload", "names": "part" }));
    run(&mut s, "-xref", json!({ "option": "reload", "names": "part" }));
    assert_eq!(shown(&s, "part"), want, "reloaded");
    run(&mut s, "open", json!({ "path": dir.path_str("job/job.dxf") }));
    assert_eq!((shown(&s, "part").as_slice(), shown(&s, "part|B").as_slice()), (&want[..], &want[..1]), "opened");
    run(&mut s, "-xref", json!({ "option": "bind", "names": "part" }));
    run(&mut s, "qsave", json!({}));
    run(&mut s, "open", json!({ "path": dir.path_str("job/job.dxf") }));
    assert_eq!(shown(&s, "part"), want, "bound");
}

/// An edit in place writes the names the xref's file had, and names an image of this drawing so that
/// the xref finds it too.
#[test]
fn an_edit_in_place_keeps_the_names_of_the_xrefs_images() {
    let dir = TempDir::new("xref-images-edit");
    let mut s = files(&dir);
    // This drawing's own seal, added to the xref.
    let own = run(&mut s, "imageattach", json!({ "path": "seal.png", "at": [20, 0], "width": 2 }))["handle"].clone();
    run(&mut s, "refedit", json!({ "name": "part" }));
    run(&mut s, "refset", json!({ "option": "add", "handles": [own] }));
    run(&mut s, "refclose", json!({ "option": "save" }));
    assert_eq!(shown(&s, "part"), [Some(10), None, Some(200)]);
    let file = dir.path_str("parts/part.dxf");
    let part: Drawing = cadcraft_io::read(&std::fs::read(&file).unwrap(), std::path::Path::new(&file)).unwrap();
    let names = paths(part.model.iter().map(|e| &e.kind));
    assert_eq!(names[..2], ["seal.png", "gone.png"]);
    assert!(std::path::Path::new(&names[2]).is_absolute(), "{names:?}");
    assert_eq!(paths(part.block("B").unwrap().entities.iter().map(|e| &e.kind)), ["seal.png"]);
}
