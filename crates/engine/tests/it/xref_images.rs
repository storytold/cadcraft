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

/// The image names in the drawing at `file`, and those in its block `block`.
fn saved(file: &str, block: &str) -> (Vec<String>, Vec<String>) {
    let d: Drawing = cadcraft_io::read(&std::fs::read(file).unwrap(), std::path::Path::new(file)).unwrap();
    (paths(d.model.iter().map(|e| &e.kind)), d.block(block).map(|b| paths(b.entities.iter().map(|e| &e.kind))).unwrap_or_default())
}

/// A block both drawings define alike, with an image beside them, can be used in the edit, and an image of this drawing
/// that the xref names too gets the xref's name for it. The picture doesn't have to be there.
#[test]
fn an_edit_in_place_takes_a_block_with_an_image_both_drawings_have() {
    for (host, gone) in [("parts/job.dxf", false), ("parts/job.dxf", true), ("job/job.dxf", true)] {
        let dir = TempDir::new("xref-images-alike");
        files(&dir);
        let part = dir.path_str("parts/part.dxf");
        // The two define `B` alike: one starts as a copy of the other.
        std::fs::copy(&part, dir.path_str(host)).unwrap();
        if gone {
            std::fs::remove_file(dir.path_str("parts/seal.png")).unwrap();
            std::fs::remove_file(dir.path_str("job/seal.png")).unwrap();
        }
        let mut s = Session::new();
        run(&mut s, "open", json!({ "path": dir.path_str(host) }));
        run(&mut s, "xattach", json!({ "path": part }));
        let insert = run(&mut s, "insert", json!({ "name": "B", "at": [30, 0] }))["handle"].clone();
        let image = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap().handle.hex();
        let before = saved(&part, "B");
        run(&mut s, "refedit", json!({ "name": "part" }));
        run(&mut s, "refset", json!({ "option": "add", "handles": [insert, image] }));
        run(&mut s, "refclose", json!({ "option": "save" }));
        let after = saved(&part, "B");
        assert_eq!(after.1, before.1, "{host}, gone: {gone}");
        assert_eq!(after.0, [before.0.as_slice(), &["seal.png".to_string()]].concat(), "{host}, gone: {gone}");
    }
}

/// A copy made during the edit is named as the image it was copied from, and an image of this drawing whose picture is
/// gone still names the place it had here.
#[test]
fn an_edit_in_place_names_copies_and_images_that_are_gone() {
    let dir = TempDir::new("xref-images-copy");
    let mut s = files(&dir);
    std::fs::copy(dir.path_str("job/seal.png"), dir.path_str("job/gone.png")).unwrap();
    std::fs::copy(dir.path_str("job/seal.png"), dir.path_str("job/lost.png")).unwrap();
    let lost = run(&mut s, "imageattach", json!({ "path": "lost.png", "at": [20, 0], "width": 2 }))["handle"].clone();
    std::fs::remove_file(dir.path_str("job/lost.png")).unwrap();
    let working = run(&mut s, "refedit", json!({ "name": "part" }))["working"].clone();
    let gone = image_named(&s, &working, "gone.png");
    run(&mut s, "copy", json!({ "handles": [gone], "from": [0, 0], "to": [0, 9] }));
    run(&mut s, "refset", json!({ "option": "add", "handles": [lost] }));
    run(&mut s, "refclose", json!({ "option": "save" }));
    let mut names = saved(&dir.path_str("parts/part.dxf"), "B").0;
    names.sort();
    let lost = names.iter().position(|n| n.ends_with("lost.png")).map(|n| names.remove(n)).unwrap();
    assert_eq!(names, ["gone.png", "gone.png", "seal.png"]);
    assert_eq!(std::path::Path::new(&lost), std::path::Path::new(&dir.path_str("job")).join("lost.png"));
}

/// An image attached during the edit names this drawing's file, also when the xref has one of that name that is gone.
#[test]
fn an_edit_in_place_names_an_image_it_attaches_from_this_drawing() {
    let dir = TempDir::new("xref-images-attach");
    let mut s = files(&dir);
    let here = dir.path_str("job/gone.png");
    std::fs::copy(dir.path_str("job/seal.png"), &here).unwrap();
    let working = run(&mut s, "refedit", json!({ "name": "part" }))["working"].clone();
    // A copy of the xref's own, made first, stays the xref's. One of the attached image doesn't, also with that one gone.
    let gone = image_named(&s, &working, "gone.png");
    run(&mut s, "copy", json!({ "handles": [gone], "from": [0, 0], "to": [0, 9] }));
    let attached = run(&mut s, "imageattach", json!({ "path": "gone.png", "at": [20, 0], "width": 2 }))["handle"].clone();
    run(&mut s, "copy", json!({ "handles": [attached], "from": [0, 0], "to": [0, 9] }));
    run(&mut s, "erase", json!({ "handles": [attached] }));
    run(&mut s, "refclose", json!({ "option": "save" }));
    let names = saved(&dir.path_str("parts/part.dxf"), "B").0;
    assert_eq!(names[..3], ["seal.png", "gone.png", "gone.png"]);
    assert_eq!((names.len(), std::path::Path::new(&names[3])), (4, std::path::Path::new(&here)));
}

/// The image among the working set `working` that names `path`.
fn image_named(s: &Session, working: &Value, path: &str) -> Value {
    let named = |h: &&Value| {
        let e = s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap();
        matches!(&e.kind, EntityKind::Image(i) if i.path == path)
    };
    working.as_array().unwrap().iter().find(named).unwrap().clone()
}

/// `path`, a file here, by a network path: through the computer's own administrative share. `None` where that is not open.
#[cfg(windows)]
fn on_network(path: &str) -> Option<String> {
    let (drive, rest) = path.split_once(':')?;
    let path = format!(r"\\localhost\{drive}${}", rest.replace('/', "\\"));
    std::path::Path::new(&path).is_file().then_some(path)
}

/// An xref chosen on a network share shows its pictures from there, not those of the same name beside this drawing.
#[cfg(windows)]
#[test]
fn an_xref_on_a_network_share_shows_its_own_images() {
    let dir = TempDir::new("xref-images-share");
    files(&dir);
    let Some(part) = on_network(&dir.path_str("parts/part.dxf")) else { return };
    let mut s = Session::new();
    run(&mut s, "saveas", json!({ "path": dir.path_str("job/share.dxf") }));
    run(&mut s, "xattach", json!({ "path": part }));
    assert_eq!(shown(&s, "part")[0], Some(10));
}

/// A drawing beside this one that is shown for an xref with a network path doesn't lead to pictures on that share.
#[cfg(windows)]
#[test]
fn a_drawing_shown_for_one_on_a_network_share_loads_no_images_from_there() {
    let dir = TempDir::new("xref-images-refused");
    let mut s = files(&dir);
    std::fs::copy(dir.path_str("parts/seal.png"), dir.path_str("parts/gone.png")).unwrap();
    let Some(gone) = on_network(&dir.path_str("parts/gone.png")) else { return };
    let part = gone.replace("gone.png", "none.dxf");
    // Beside this drawing there is a `seal.png`, but no `gone.png`.
    let text = std::fs::read_to_string(dir.path_str("parts/part.dxf")).unwrap();
    std::fs::write(dir.path_str("job/none.dxf"), text.replace("gone.png", &gone)).unwrap();
    run(&mut s, "-xref", json!({ "option": "path", "names": "part", "path": part }));
    assert_eq!(shown(&s, "part"), [Some(200), None]);
    run(&mut s, "-xref", json!({ "option": "reload", "names": "part" }));
    assert_eq!(shown(&s, "part"), [Some(200), None]);
}

/// An xref on a network share that shows a drawing on this computer lends it no way to pictures on that share.
#[cfg(windows)]
#[test]
fn an_xref_on_a_network_share_lends_a_nested_drawing_no_images_from_it() {
    let dir = TempDir::new("xref-images-lent");
    let mut s = files(&dir);
    for folder in ["far", "plan"] {
        std::fs::create_dir_all(dir.path_str(folder)).unwrap();
    }
    std::fs::copy(dir.path_str("parts/seal.png"), dir.path_str("far/gone.png")).unwrap();
    let Some(gone) = on_network(&dir.path_str("far/gone.png")) else { return };
    let text = std::fs::read_to_string(dir.path_str("parts/part.dxf")).unwrap();
    std::fs::write(dir.path_str("parts/part.dxf"), text.replace("gone.png", &gone)).unwrap();
    let mut plan = Session::new();
    run(&mut plan, "saveas", json!({ "path": dir.path_str("plan/plan.dxf") }));
    run(&mut plan, "xattach", json!({ "path": dir.path_str("parts/part.dxf") }));
    // An image of the drawing on the share itself is its own to show.
    run(&mut plan, "imageattach", json!({ "path": dir.path_str("job/seal.png"), "at": [0, 0], "width": 2 }));
    run(&mut plan, "qsave", json!({}));
    run(&mut s, "xattach", json!({ "path": on_network(&dir.path_str("plan/plan.dxf")).unwrap() }));
    assert_eq!(shown(&s, "plan|part"), [Some(10), None]);
    assert_eq!(shown(&s, "plan"), [Some(200)]);
}

/// A block both drawings define alike can be used in the edit when the xref also names its picture another way.
#[test]
fn an_edit_in_place_takes_a_block_whose_picture_has_two_names() {
    let dir = TempDir::new("xref-images-two-names");
    files(&dir);
    let (file, seal) = (dir.path_str("parts/part.dxf"), dir.path_str("parts/seal.png"));
    let mut part = Session::new();
    run(&mut part, "saveas", json!({ "path": file }));
    // The full name first: the objects of the drawing come before those of its blocks.
    run(&mut part, "imageattach", json!({ "path": seal, "at": [0, 0], "width": 2 }));
    let image = run(&mut part, "imageattach", json!({ "path": "seal.png", "at": [0, 0], "width": 2 }))["handle"].clone();
    run(&mut part, "block", json!({ "name": "B", "base": [0, 0], "handles": [image], "keep": "delete" }));
    run(&mut part, "insert", json!({ "name": "B", "at": [5, 0] }));
    run(&mut part, "qsave", json!({}));
    let host = dir.path_str("parts/job.dxf");
    std::fs::copy(&file, &host).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": host }));
    run(&mut s, "xattach", json!({ "path": file }));
    let insert = run(&mut s, "insert", json!({ "name": "B", "at": [30, 0] }))["handle"].clone();
    run(&mut s, "refedit", json!({ "name": "part" }));
    run(&mut s, "refset", json!({ "option": "add", "handles": [insert] }));
    run(&mut s, "refclose", json!({ "option": "save" }));
    assert_eq!(saved(&file, "B"), (vec![seal], vec!["seal.png".to_string()]));
}

/// Images nobody moved keep the way the file spells them, each its own, and when their picture went missing during the
/// edit while this drawing has another of that name.
#[test]
fn an_edit_in_place_keeps_each_spelling_of_a_picture() {
    let dir = TempDir::new("xref-images-spelling");
    let mut s = files(&dir);
    let (file, seal) = (dir.path_str("parts/part.dxf"), dir.path_str("parts/seal.png"));
    let mut part = Session::new();
    run(&mut part, "open", json!({ "path": file }));
    run(&mut part, "imageattach", json!({ "path": seal, "at": [9, 0], "width": 2 }));
    run(&mut part, "qsave", json!({}));
    run(&mut s, "-xref", json!({ "option": "reload", "names": "part" }));
    let names = |file: &str| {
        let part: Drawing = cadcraft_io::read(&std::fs::read(file).unwrap(), std::path::Path::new(file)).unwrap();
        paths(part.model.iter().map(|e| &e.kind))
    };
    let before = names(&file);
    assert_eq!(before, ["seal.png", "gone.png", seal.as_str()]);
    for gone in [false, true] {
        run(&mut s, "refedit", json!({ "name": "part" }));
        if gone {
            std::fs::remove_file(&seal).unwrap();
        }
        run(&mut s, "refclose", json!({ "option": "save" }));
        assert_eq!(names(&file), before, "picture gone: {gone}");
    }
}

/// A name the xref has for a picture only because its file is beside the xref, though the name says a folder, is not given
/// to a copy of the picture, nor to an image of this drawing that names the file in full: a file that appears at the
/// place the name says would be shown instead. A name that reaches the picture where it says is.
#[test]
fn an_edit_in_place_names_a_picture_by_a_name_that_reaches_it() {
    for direct in [false, true] {
        let dir = TempDir::new("xref-images-fallback");
        let mut s = files(&dir);
        let (file, seal) = (dir.path_str("parts/two.dxf"), dir.path_str("parts/seal.png"));
        std::fs::create_dir_all(dir.path_str("parts/old")).unwrap();
        std::fs::copy(&seal, dir.path_str("parts/old/seal.png")).unwrap();
        let mut two = Session::new();
        run(&mut two, "saveas", json!({ "path": file }));
        run(&mut two, "imageattach", json!({ "path": "old/seal.png", "at": [0, 0], "width": 2 }));
        if direct {
            run(&mut two, "imageattach", json!({ "path": "seal.png", "at": [0, 0], "width": 2 }));
        }
        run(&mut two, "qsave", json!({}));
        std::fs::remove_file(dir.path_str("parts/old/seal.png")).unwrap();
        run(&mut s, "xattach", json!({ "path": "../parts/two.dxf" }));
        let own = run(&mut s, "imageattach", json!({ "path": seal, "at": [20, 0], "width": 2 }))["handle"].clone();
        let working = run(&mut s, "refedit", json!({ "name": "two" }))["working"].clone();
        run(&mut s, "copy", json!({ "handles": [working[0]], "from": [0, 0], "to": [0, 9] }));
        run(&mut s, "refset", json!({ "option": "add", "handles": [own] }));
        run(&mut s, "refclose", json!({ "option": "save" }));
        let names = saved(&file, "").0;
        let (theirs, new) = names.split_at(1 + usize::from(direct));
        assert_eq!(theirs[0], "old/seal.png", "{names:?}");
        assert_eq!(new.len(), 2, "{names:?}");
        for n in new {
            // Named as the file names the picture where it says, or in full.
            let want = if direct { "seal.png" } else { &seal };
            assert_eq!(std::path::Path::new(n), std::path::Path::new(want), "direct: {direct}, {names:?}");
        }
    }
}

/// An image of a nested xref that is not beside its own drawing is not taken from beside the drawing between.
#[test]
fn a_nested_xrefs_image_is_not_taken_from_the_drawing_between() {
    let dir = TempDir::new("xref-images-nested");
    let mut s = files(&dir);
    std::fs::create_dir_all(dir.path_str("plan")).unwrap();
    std::fs::copy(dir.path_str("job/seal.png"), dir.path_str("plan/seal.png")).unwrap();
    std::fs::copy(dir.path_str("job/seal.png"), dir.path_str("plan/gone.png")).unwrap();
    let mut plan = Session::new();
    run(&mut plan, "saveas", json!({ "path": dir.path_str("plan/plan.dxf") }));
    run(&mut plan, "xattach", json!({ "path": "../parts/part.dxf" }));
    run(&mut plan, "qsave", json!({}));
    run(&mut s, "xattach", json!({ "path": "../plan/plan.dxf" }));
    assert_eq!(shown(&s, "plan|part"), [Some(10), None]);
}

/// Pictures only an xref showed go with it, and those another image shows stay.
#[test]
fn an_xref_that_goes_takes_its_pictures_along() {
    let dir = TempDir::new("xref-images-gone");
    for option in ["unload", "detach", "path"] {
        let mut s = files(&dir);
        run(&mut s, "imageattach", json!({ "path": "seal.png", "at": [0, 0], "width": 2 }));
        let loaded = s.doc().unwrap().rasters.len();
        let mut part = Session::new();
        run(&mut part, "saveas", json!({ "path": dir.path_str("parts/empty.dxf") }));
        run(&mut s, "-xref", json!({ "option": option, "names": "part", "path": "../parts/empty.dxf" }));
        assert_eq!(s.doc().unwrap().rasters.len(), loaded - 1, "{option}");
    }
    // Erased in an edit in place: the picture is shown by nothing else.
    let file = dir.path_str("parts/one.dxf");
    let mut one = Session::new();
    run(&mut one, "saveas", json!({ "path": file }));
    run(&mut one, "imageattach", json!({ "path": "seal.png", "at": [0, 0], "width": 2 }));
    run(&mut one, "line", json!({ "points": [[0, 0], [5, 5]] }));
    run(&mut one, "qsave", json!({}));
    let mut s = Session::new();
    run(&mut s, "saveas", json!({ "path": dir.path_str("job/two.dxf") }));
    run(&mut s, "xattach", json!({ "path": file }));
    assert_eq!(s.doc().unwrap().rasters.len(), 1);
    let working = run(&mut s, "refedit", json!({ "name": "one" }))["working"].clone();
    run(&mut s, "erase", json!({ "handles": [working[0]] }));
    run(&mut s, "refclose", json!({ "option": "save" }));
    assert_eq!((shown(&s, "one").len(), s.doc().unwrap().rasters.len()), (0, 0));
}

/// No more than 1000 image files are loaded at once. A reload goes on with the rest, still from the xref's folder (also
/// for one that is right beside the xref though its path says a folder), or from below this drawing's when it is only there.
#[test]
fn images_past_the_first_load_are_the_xrefs_own_too() {
    let dir = TempDir::new("xref-images-many");
    let mut s = files(&dir);
    let seal = std::fs::read(dir.path_str("parts/seal.png")).unwrap();
    let mut part = Session::new();
    run(&mut part, "open", json!({ "path": dir.path_str("parts/part.dxf") }));
    for n in 0..1000 {
        dir.file(&format!("parts/{n}.png"), seal.clone());
        run(&mut part, "imageattach", json!({ "path": format!("{n}.png"), "at": [0, 0], "width": 2 }));
    }
    for folder in ["parts", "job"] {
        std::fs::create_dir_all(dir.path_str(&format!("{folder}/maps"))).unwrap();
        std::fs::copy(dir.path_str("job/seal.png"), dir.path_str(&format!("{folder}/maps/city.png"))).unwrap();
    }
    run(&mut part, "imageattach", json!({ "path": "maps/city.png", "at": [0, 0], "width": 2 }));
    std::fs::remove_file(dir.path_str("parts/maps/city.png")).unwrap();
    for folder in ["parts", "job"] {
        std::fs::copy(dir.path_str("job/seal.png"), dir.path_str(&format!("{folder}/maps/logo.png"))).unwrap();
    }
    run(&mut part, "imageattach", json!({ "path": "maps/logo.png", "at": [0, 0], "width": 2 }));
    std::fs::rename(dir.path_str("parts/maps/logo.png"), dir.path_str("parts/maps/old.png")).unwrap();
    dir.file("parts/logo.png", seal.clone());
    run(&mut part, "qsave", json!({}));
    std::fs::copy(dir.path_str("job/seal.png"), dir.path_str("job/999.png")).unwrap();
    for _ in 0..2 {
        run(&mut s, "-xref", json!({ "option": "reload", "names": "part" }));
    }
    assert_eq!(shown(&s, "part")[1001..], [Some(10), Some(200), Some(10)]);
}
