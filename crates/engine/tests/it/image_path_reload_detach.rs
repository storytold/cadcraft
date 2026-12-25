//! IMAGE's `path`, `reload` and `detach` options (#3045): an image whose file is missing is pointed
//! at a file that exists, read again after the file changes, or removed with its references; the
//! command-line form `-IMAGE` reaches the same options.

use std::path::{Path, PathBuf};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_encode, set_image_decoder, set_io};
use cadcraft_engine::doc::geom::{Vec2, Vec3};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Image, Raster, Space};
use serde_json::{Value, json};

fn hooks() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A fresh folder for one test.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft-imagepath-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A PNG file of `w` x 2 pixels.
fn png(w: u32) -> Vec<u8> {
    let px: Vec<u8> = (0..w * 2).flat_map(|i| [(i % 250) as u8, 90, 7, 255]).collect();
    cadcraft_io::raster::encode_png(&Raster::new(w, 2, px).unwrap()).unwrap()
}

fn image(path: &str, name: &str) -> EntityKind {
    EntityKind::Image(Image {
        u: Vec3::new(1.0, 0.0, 0.0),
        v: Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        path: path.into(),
        name: name.into(),
        ..Image::default()
    })
}

/// A drawing saved in `dir` that names images the files of `dir` don't have, opened in a session.
fn session_in(dir: &Path) -> Session {
    hooks();
    let host = dir.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), "host.dxf").unwrap()).unwrap();
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    s
}

fn put(s: &mut Session, path: &str, name: &str) {
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), image(path, name)).unwrap();
}

fn row(s: &mut Session, name: &str) -> Value {
    let l = s.execute("image", &json!({})).unwrap()["images"].clone();
    l.as_array().unwrap().iter().find(|r| r["name"] == name).cloned().unwrap_or(Value::Null)
}

fn image_count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Image(_))).count()
}

/// Attach an image whose pixels are handed over, with no file to read them from again; its handle.
fn attach(s: &mut Session, path: &str, name: &str) -> String {
    let r = s.execute("imageattach", &json!({ "path": path, "data": base64_encode(&png(4)), "name": name })).unwrap();
    r["handle"].as_str().unwrap().to_string()
}

/// The listing row of the file `path`.
fn row_at(s: &mut Session, path: &str) -> Value {
    let l = s.execute("image", &json!({})).unwrap()["images"].clone();
    l.as_array().unwrap().iter().find(|r| r["path"] == path).cloned().unwrap_or(Value::Null)
}

/// `path` and `detach` of the definition `name`.
fn edits(name: &str) -> [Value; 2] {
    [json!({ "option": "path", "names": name, "path": "x.png" }), json!({ "option": "detach", "names": name })]
}

#[test]
fn path_points_a_missing_image_at_a_file_that_exists() {
    let dir = folder("path");
    let mut s = session_in(&dir);
    put(&mut s, "old/logo.png", "logo");
    assert_eq!(row(&mut s, "logo")["status"], "Not Found");

    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let r = s.execute("image", &json!({ "option": "path", "names": "logo", "path": "logo.png" })).unwrap();
    assert_eq!((r["images"][0]["status"].clone(), r["images"][0]["path"].clone()), (json!("Loaded"), json!("logo.png")));
    let listed = row(&mut s, "logo");
    assert_eq!((listed["status"].clone(), listed["path"].clone()), (json!("Loaded"), json!("logo.png")));
    assert!(listed["foundAt"].as_str().is_some_and(|f| f.ends_with("logo.png")));

    // A file that is not there is reported as it is listed, not refused.
    let r = s.execute("image", &json!({ "option": "path", "names": "logo", "path": "nowhere.png" })).unwrap();
    assert_eq!(r["images"][0]["status"], "Not Found");
}

#[test]
fn reload_reads_the_file_again() {
    let dir = folder("reload");
    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "logo.png", "logo");
    s.execute("image", &json!({ "option": "reload", "names": "logo" })).unwrap();
    let before = row(&mut s, "logo")["pixels"].clone();
    assert_eq!(row(&mut s, "logo")["status"], "Loaded");

    std::fs::write(dir.join("logo.png"), png(8)).unwrap();
    let r = s.execute("image", &json!({ "option": "reload", "names": "logo" })).unwrap();
    assert_eq!((r["images"][0]["status"].clone(), r["images"][0]["reloaded"].clone()), (json!("Loaded"), json!(true)));
    let read = row(&mut s, "logo")["pixels"].clone();
    assert_ne!(read, before, "the new file's pixels");

    // The file gone: the result says it was not read again, and the pixels read before stay.
    std::fs::remove_file(dir.join("logo.png")).unwrap();
    let r = s.execute("image", &json!({ "option": "reload", "names": "logo" })).unwrap();
    assert_eq!((r["images"][0]["reloaded"].clone(), r["images"][0]["foundAt"].clone()), (json!(false), Value::Null), "{r}");
    assert!(r["notes"].as_array().is_some_and(|n| !n.is_empty()), "and why: {r}");
    assert_eq!(row(&mut s, "logo")["pixels"], read);
}

/// Enter at -IMAGE's names prompt for Reload reads them all again, as the JSON form without
/// `names` does.
#[test]
fn enter_at_the_reload_names_prompt_reloads_every_image() {
    let dir = folder("reload-enter");
    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "logo.png", "logo");
    s.execute("image", &json!({ "option": "reload" })).unwrap();
    let before = row(&mut s, "logo")["pixels"].clone();
    std::fs::write(dir.join("logo.png"), png(8)).unwrap();
    s.cmdline("-image reload ").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended");
    assert_ne!(row(&mut s, "logo")["pixels"], before, "the file was read again: {:?}", s.log);
}

/// An image may be named `*`: without `names` (Enter at the prompt) every image is still read
/// again and listed, while `*` given names that image.
#[test]
fn every_image_is_reloaded_and_listed_beside_one_named_star() {
    let dir = folder("star");
    std::fs::write(dir.join("a.png"), png(4)).unwrap();
    std::fs::write(dir.join("b.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "*");
    put(&mut s, "b.png", "b");
    let r = s.execute("image", &json!({ "option": "reload" })).unwrap();
    assert_eq!(r["images"].as_array().map(Vec::len), Some(2), "{r}");

    let before = row(&mut s, "b")["pixels"].clone();
    std::fs::write(dir.join("b.png"), png(8)).unwrap();
    s.cmdline("-image reload ").unwrap();
    assert_ne!(row(&mut s, "b")["pixels"], before, "Enter read b again: {:?}", s.log);
    s.cmdline("-image ? ").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Total image(s): 2")), "{:?}", s.log);

    let r = s.execute("image", &json!({ "option": "reload", "names": "*" })).unwrap();
    assert_eq!(r["images"].as_array().map(Vec::len), Some(1), "{r}");
}

#[test]
fn reload_keeps_the_pixels_of_an_image_whose_file_cant_be_read() {
    let dir = folder("reload-keeps");
    let mut s = session_in(&dir);
    // Attached from handed-over bytes: its pixels are all there is of it.
    attach(&mut s, "a.png", "a");
    let r = s.execute("image", &json!({ "option": "reload", "names": "a" })).unwrap();
    assert_eq!(r["images"][0]["reloaded"], false, "{r}");
    assert_eq!(row(&mut s, "a")["status"], "Loaded", "the picture is still there");
}

#[test]
fn detach_removes_the_definition_and_its_images_only() {
    let dir = folder("detach");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "a");
    put(&mut s, "a.png", "a");
    put(&mut s, "b.png", "b");
    s.cmdline("LINE 0,0 5,5").unwrap();
    let others = s.doc().unwrap().model.len() - image_count(&s);

    let r = s.execute("image", &json!({ "option": "detach", "names": "a" })).unwrap();
    assert_eq!(r["erased"], 2);
    assert_eq!(row(&mut s, "a"), Value::Null);
    assert_ne!(row(&mut s, "b"), Value::Null);
    assert_eq!(image_count(&s), 1);
    assert_eq!(s.doc().unwrap().model.len() - image_count(&s), others, "what is not an image stays");
}

#[test]
fn detach_at_the_command_line_says_how_many_images_it_removed() {
    let dir = folder("count");
    let mut s = session_in(&dir);
    for _ in 0..3 {
        put(&mut s, "a.png", "a");
    }
    let before = s.log.len();
    s.cmdline("-image detach a").unwrap();
    assert!(s.log[before..].iter().any(|l| l.contains('3')), "{:?}", &s.log[before..]);
}

/// -IMAGE ends outside undo: the images it detached still leave their groups, as after the JSON
/// form, and a group they emptied is gone, its name free again.
#[test]
fn detach_at_the_command_line_takes_the_images_out_of_their_groups() {
    let dir = folder("groups");
    let mut s = session_in(&dir);
    let h = attach(&mut s, "a.png", "a");
    s.execute("group", &json!({ "name": "G", "handles": [h] })).unwrap();
    s.cmdline("-image detach a").unwrap();
    assert_eq!(image_count(&s), 0);
    assert!(s.doc().unwrap().groups.is_empty(), "{:?}", s.doc().unwrap().groups);
    let h = attach(&mut s, "b.png", "b");
    assert!(s.execute("group", &json!({ "name": "G", "handles": [h] })).is_ok());
}

#[test]
fn unknown_options_names_and_missing_arguments_are_refused() {
    let dir = folder("refused");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "a");
    let bad = |s: &mut Session, p: Value| s.execute("image", &p).is_err();
    assert!(bad(&mut s, json!({ "option": "frobnicate" })));
    assert!(bad(&mut s, json!({ "option": "detach", "names": "nope" })));
    assert!(bad(&mut s, json!({ "option": "reload", "names": "nope" })));
    assert!(bad(&mut s, json!({ "option": "path", "names": "nope", "path": "x.png" })));
    assert!(bad(&mut s, json!({ "option": "path", "names": "a" })), "no path");
    assert!(bad(&mut s, json!({ "option": "path", "path": "x.png" })), "no names");
    assert!(bad(&mut s, json!({ "option": "detach" })), "no names");
    let e = s.execute("image", &json!({ "option": "detach", "names": "nope" })).unwrap_err().to_string();
    assert!(e.contains("nope"), "the error names the image: {e}");
    assert_eq!(image_count(&s), 1, "nothing was changed");
    assert_eq!(row(&mut s, "a")["path"], "a.png");
}

#[test]
fn the_command_line_form_reaches_the_options() {
    let dir = folder("cmdline");
    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "old/logo.png", "logo");
    s.cmdline("-image path \"logo\" \"logo.png\"").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended");
    assert_eq!(row(&mut s, "logo")["status"], "Loaded");

    s.cmdline("-image detach logo").unwrap();
    assert_eq!(image_count(&s), 0);

    // A name nothing has is reported, and the drawing is left as it was.
    put(&mut s, "a.png", "a");
    s.cmdline("-image detach nope").unwrap();
    assert_eq!(image_count(&s), 1);
    assert!(s.log.iter().any(|l| l.contains("nope")), "{:?}", s.log);
}

#[test]
fn the_command_line_form_keeps_a_quoted_path_with_spaces() {
    let dir = folder("cmdline-spaces");
    std::fs::create_dir_all(dir.join("site plans")).unwrap();
    std::fs::write(dir.join("site plans").join("north logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "old/logo.png", "logo");
    s.cmdline("-image path logo \"site plans/north logo.png\"").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended");
    let r = row(&mut s, "logo");
    assert_eq!((r["path"].clone(), r["status"].clone()), (json!("site plans/north logo.png"), json!("Loaded")), "the whole path, read: {r}");
}

/// The names prompt reads a name in quotes as the prompts for layer names do: one with a space
/// fits on the line with the command.
#[test]
fn the_command_line_form_keeps_a_quoted_name_with_spaces() {
    let dir = folder("cmdline-name");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "north logo");
    put(&mut s, "b.png", "north");
    s.cmdline("-image detach \"north logo\"").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended");
    assert_eq!(row(&mut s, "north logo"), Value::Null, "{:?}", s.log);
    assert_ne!(row(&mut s, "north"), Value::Null, "only the image so named");
}

#[test]
fn path_and_detach_are_undone() {
    let dir = folder("undo");
    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "old/gone.png", "logo");
    // Settle the prepared state as the last step to go back to.
    s.execute("image", &json!({ "option": "path", "names": "logo", "path": "logo.png" })).unwrap();
    assert_eq!(row(&mut s, "logo")["status"], "Loaded");
    s.execute("undo", &json!({})).unwrap();
    let r = row(&mut s, "logo");
    assert_eq!((r["path"].clone(), r["status"].clone()), (json!("old/gone.png"), json!("Not Found")));

    s.execute("image", &json!({ "option": "detach", "names": "logo" })).unwrap();
    assert_eq!(image_count(&s), 0);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(image_count(&s), 1);
    assert_ne!(row(&mut s, "logo"), Value::Null);
}

#[test]
fn reload_and_listing_leave_no_undo_step_and_the_saved_drawing_unmodified() {
    let dir = folder("reload-clean");
    std::fs::write(dir.join("logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "logo.png", "logo");
    s.execute("qsave", &json!({})).unwrap();
    assert!(!s.state().unwrap().is_dirty(), "saved");
    let steps = s.state().unwrap().undo.len();
    let before = row(&mut s, "logo")["pixels"].clone();

    std::fs::write(dir.join("logo.png"), png(8)).unwrap();
    s.execute("image", &json!({ "option": "reload", "names": "logo" })).unwrap();
    assert_ne!(row(&mut s, "logo")["pixels"], before, "the file was read again");
    s.execute("image", &json!({ "option": "?" })).unwrap();
    s.cmdline("-image reload logo").unwrap();
    let st = s.state().unwrap();
    assert!(!st.is_dirty(), "reloading is not a change to the drawing");
    assert_eq!(st.undo.len(), steps, "and no step to undo");

    // path and detach still are changes, each one step.
    s.execute("image", &json!({ "option": "detach", "names": "logo" })).unwrap();
    let st = s.state().unwrap();
    assert!(st.is_dirty());
    assert!(st.undo.len() > steps);
}

/// In the Block Editor too, reading pixels again leaves a block with nothing to save, and the
/// drawing as saved.
#[test]
fn reload_in_the_block_editor_leaves_the_block_and_the_drawing_unchanged() {
    let dir = folder("bedit");
    std::fs::write(dir.join("a.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    let h = attach(&mut s, "a.png", "a");
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "delete" })).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    std::fs::write(dir.join("a.png"), png(8)).unwrap();
    for block in ["B", cadcraft_engine::blockedit::CURRENT_DRAWING] {
        s.execute("bedit", &json!({ "name": block })).unwrap();
        let r = s.execute("image", &json!({ "option": "reload" })).unwrap();
        assert_eq!(r["images"][0]["reloaded"], true, "{block}: {r}");
        let st = s.state().unwrap();
        assert!(!st.block_unsaved() && !st.is_dirty(), "{block}: nothing to save");
        s.execute("bclose", &json!({ "save": false })).unwrap();
        assert!(!s.state().unwrap().is_dirty(), "{block}: closed");
    }
}

#[test]
fn names_filter_the_listing_without_an_option() {
    let dir = folder("names-list");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "a");
    put(&mut s, "b.png", "b");
    let names = |r: &Value| -> Vec<Value> { r["images"].as_array().unwrap().iter().map(|r| r["name"].clone()).collect() };
    let bare = s.execute("image", &json!({ "names": "a" })).unwrap();
    let asked = s.execute("image", &json!({ "option": "?", "names": "a" })).unwrap();
    assert_eq!(names(&bare), names(&asked), "`names` alone lists as `?` with names does");
    assert_eq!(names(&bare), vec![json!("a")]);
    assert!(s.execute("image", &json!({ "names": "nope" })).is_err(), "and a name nothing has is refused");
}

/// `path` onto a file another name already shows: the moved images keep their name, so the file
/// has two definitions, and each name still reaches only its own images.
#[test]
fn path_onto_a_file_another_name_uses_keeps_both_names() {
    let dir = folder("coalesce");
    std::fs::write(dir.join("b.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "a");
    put(&mut s, "b.png", "b");
    let r = s.execute("image", &json!({ "option": "path", "names": "a", "path": "b.png" })).unwrap();
    let rows = r["images"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "the row of the changed definition: {r}");
    assert_eq!((rows[0]["name"].clone(), rows[0]["path"].clone(), rows[0]["status"].clone()), (json!("a"), json!("b.png"), json!("Loaded")));
    assert_eq!(rows[0]["references"], 1, "{r}");
    assert_eq!((row(&mut s, "b")["path"].clone(), row(&mut s, "b")["references"].clone()), (json!("b.png"), json!(1)));
    let r = s.execute("image", &json!({ "option": "detach", "names": "b" })).unwrap();
    assert_eq!((r["erased"].clone(), image_count(&s)), (json!(1), 1), "b's image only");
    assert_eq!(row(&mut s, "a")["path"], "b.png");
}

/// One file shown under two names, as a drawing read from a file can show it (one IMAGEDEF each):
/// two images of `shared.png` named A and one named B.
fn shared_file(tag: &str) -> (PathBuf, Session) {
    let dir = folder(tag);
    std::fs::write(dir.join("shared.png"), png(4)).unwrap();
    std::fs::write(dir.join("new.png"), png(6)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "shared.png", "A");
    put(&mut s, "shared.png", "A");
    put(&mut s, "shared.png", "B");
    (dir, s)
}

/// The images of the definition `name` (with that name) of `s`, as their paths.
fn paths_of(s: &Session, name: &str) -> Vec<String> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Image(i) if i.name == name => Some(i.path.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn each_name_of_a_file_shown_under_two_is_listed_and_named() {
    let (_dir, mut s) = shared_file("two-names-list");
    let refs = |s: &mut Session, n: &str| row(s, n)["references"].clone();
    assert_eq!((refs(&mut s, "A"), refs(&mut s, "B")), (json!(2), json!(1)), "a row for each name");
    let r = s.execute("image", &json!({ "names": "B" })).unwrap();
    let rows = r["images"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{r}");
    assert_eq!((rows[0]["name"].clone(), rows[0]["path"].clone()), (json!("B"), json!("shared.png")));
    let r = s.execute("image", &json!({ "option": "reload", "names": "B" })).unwrap();
    assert_eq!(r["images"][0]["reloaded"], true, "{r}");
}

#[test]
fn detach_of_one_name_of_a_shared_file_leaves_the_other_names_images() {
    let (_dir, mut s) = shared_file("two-names-detach");
    let r = s.execute("image", &json!({ "option": "detach", "names": "A" })).unwrap();
    assert_eq!((r["erased"].clone(), r["detached"].clone()), (json!(2), json!(["A"])), "{r}");
    assert_eq!(paths_of(&s, "B"), vec!["shared.png".to_string()], "B's image stays");
    assert!(paths_of(&s, "A").is_empty());
    assert!(s.execute("image", &json!({ "names": "B" })).is_ok());
}

#[test]
fn path_of_one_name_of_a_shared_file_leaves_the_other_names_images() {
    let (_dir, mut s) = shared_file("two-names-path");
    let r = s.execute("image", &json!({ "option": "path", "names": "A", "path": "new.png" })).unwrap();
    assert_eq!((r["images"][0]["name"].clone(), r["images"][0]["references"].clone()), (json!("A"), json!(2)), "{r}");
    assert_eq!(paths_of(&s, "A"), vec!["new.png".to_string(); 2], "A's images moved and keep their name");
    assert_eq!(paths_of(&s, "B"), vec!["shared.png".to_string()], "B's image keeps its file and name");
}

// The refusals below come from #4192 (`repath`), there for `path` only; here they hold for
// `detach` too.

#[test]
fn an_image_on_a_locked_layer_is_refused_also_inside_a_block() {
    let dir = folder("locked");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "a");
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    for p in edits("a") {
        let e = s.execute("image", &p).unwrap_err().to_string();
        assert!(e.contains("locked"), "{e}");
    }
    assert_eq!((image_count(&s), row(&mut s, "a")["path"].clone()), (1, json!("a.png")), "nothing was changed");
    s.execute("layer.set", &json!({ "name": "0", "locked": false })).unwrap();

    // Also inside a block definition.
    let h = attach(&mut s, "b.png", "inblock");
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "delete" })).unwrap();
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    for p in edits("inblock") {
        assert!(s.execute("image", &p).is_err(), "{p}");
    }
    assert_eq!(row(&mut s, "inblock")["path"], "b.png");
    s.execute("layer.set", &json!({ "name": "0", "locked": false })).unwrap();
    s.execute("image", &json!({ "option": "path", "names": "inblock", "path": "x.png" })).unwrap();
    assert_eq!(row(&mut s, "inblock")["path"], "x.png", "unlocked, it changes");
}

#[test]
fn an_xrefs_images_are_left_to_its_own_drawing() {
    let dir = folder("xref");
    std::fs::write(dir.join("site.png"), png(4)).unwrap();
    hooks();
    let mut x = Session::new();
    x.execute("saveas", &json!({ "path": dir.join("site.dxf").to_string_lossy() })).unwrap();
    x.execute("imageattach", &json!({ "path": "site.png" })).unwrap();
    x.execute("qsave", &json!({})).unwrap();

    let mut s = session_in(&dir);
    s.execute("xattach", &json!({ "path": "site.dxf" })).unwrap();
    let before = row(&mut s, "site");
    assert_ne!(before, Value::Null, "the xref's image is listed");
    for p in edits("site") {
        let e = s.execute("image", &p).unwrap_err().to_string();
        assert!(e.contains("xref"), "{e}");
    }
    assert_eq!(row(&mut s, "site"), before, "nothing was changed");
}

/// An xref's image is read again from the xref's folder, not from beside this drawing, where a file
/// of that name is another picture. One on a network share this drawing may not read keeps its pixels.
#[test]
fn reload_never_takes_an_xrefs_image_from_beside_this_drawing() {
    let dir = folder("xref-reload");
    hooks();
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::write(dir.join("parts").join("seal.png"), png(4)).unwrap();
    std::fs::write(dir.join("seal.png"), png(16)).unwrap();
    let mut x = Session::new();
    x.execute("saveas", &json!({ "path": dir.join("parts").join("part.dxf").to_string_lossy() })).unwrap();
    x.execute("imageattach", &json!({ "path": "seal.png" })).unwrap();
    x.execute("qsave", &json!({})).unwrap();
    let mut s = session_in(&dir);
    s.execute("xattach", &json!({ "path": "parts/part.dxf" })).unwrap();
    std::fs::write(dir.join("parts").join("seal.png"), png(8)).unwrap();
    let r = s.execute("image", &json!({ "option": "reload" })).unwrap();
    assert_eq!((r["images"][0]["reloaded"].clone(), r["images"][0]["pixels"].clone()), (json!(true), json!([8, 2])), "{r}");

    // As an xref the user chose on a share leaves it: named there, its pixels loaded.
    let far = r"\\192.0.2.1\plans\seal.png";
    let d = s.doc_mut().unwrap();
    let block = std::sync::Arc::make_mut(d.blocks.values_mut().find(|b| b.xref_path.is_some()).unwrap());
    let h = block.entities.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap().handle;
    block.entities.modify(h, |e| {
        if let EntityKind::Image(i) = &mut e.kind {
            i.path = far.into();
        }
    });
    d.rasters.insert(far, std::sync::Arc::new(Raster::new(4, 2, vec![9; 32]).unwrap()));
    let r = s.execute("image", &json!({ "option": "reload" })).unwrap();
    assert_eq!((r["images"][0]["reloaded"].clone(), r["images"][0]["pixels"].clone()), (json!(false), json!([4, 2])), "{r}");
    assert!(r["notes"][0].as_str().is_some_and(|n| n.contains(far)), "and why: {r}");
}

#[test]
fn an_open_refedit_refuses_path_and_detach() {
    let dir = folder("refedit");
    let mut s = session_in(&dir);
    let h = attach(&mut s, "a.png", "a");
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "delete" })).unwrap();
    let r = s.execute("insert", &json!({ "name": "B", "at": [10, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
    for p in edits("a") {
        let e = s.execute("image", &p).unwrap_err().to_string();
        assert!(e.contains("REFEDIT"), "{e}");
    }
    s.execute("refclose", &json!({ "save": false })).unwrap();
    assert_eq!(row(&mut s, "a")["path"], "a.png", "nothing was changed");
    s.execute("image", &json!({ "option": "detach", "names": "a" })).unwrap();
    assert_eq!(row(&mut s, "a"), Value::Null, "closed, it goes");
}

#[test]
fn a_pattern_longer_than_the_matcher_reads_is_refused() {
    let dir = folder("long");
    let mut s = session_in(&dir);
    let name = "a".repeat(1024);
    put(&mut s, "a.png", &name);
    for p in edits(&format!("{name}Z")) {
        assert!(s.execute("image", &p).is_err(), "not compared cut short");
    }
    assert_eq!((image_count(&s), row(&mut s, &name)["path"].clone()), (1, json!("a.png")));
}

#[test]
fn path_and_detach_keep_the_pixels_an_erased_image_shows_again() {
    let dir = folder("oops");
    let mut s = session_in(&dir);
    // Two images of one file whose pixels were handed over: no file to read them from again.
    let erased = attach(&mut s, "a.png", "a");
    attach(&mut s, "a.png", "a");
    s.execute("erase", &json!({ "handles": [erased] })).unwrap();
    s.execute("image", &json!({ "option": "path", "names": "a", "path": "b.png" })).unwrap();
    s.execute("oops", &json!({})).unwrap();
    assert_eq!(row_at(&mut s, "a.png")["status"], "Loaded", "the image OOPS brought back has its picture");

    let erased = attach(&mut s, "c.png", "c");
    attach(&mut s, "c.png", "c");
    s.execute("erase", &json!({ "handles": [erased] })).unwrap();
    s.execute("image", &json!({ "option": "detach", "names": "c" })).unwrap();
    s.execute("oops", &json!({})).unwrap();
    assert_eq!(row_at(&mut s, "c.png")["status"], "Loaded");
}

#[test]
fn a_drawing_with_no_images_lists_none_and_reloads_none() {
    let dir = folder("none");
    let mut s = session_in(&dir);
    assert_eq!(s.execute("image", &json!({ "option": "reload" })).unwrap()["images"], json!([]));
    assert_eq!(s.execute("image", &json!({ "option": "?", "names": "*" })).unwrap()["images"], json!([]));
    s.cmdline("-image ? ").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Total image(s): 0")), "{:?}", s.log);
    // Changing nothing is still refused, and leaves no step to undo.
    let steps = s.state().unwrap().undo.len();
    assert!(s.execute("image", &json!({ "option": "detach", "names": "*" })).is_err());
    assert_eq!(s.state().unwrap().undo.len(), steps);
}

#[test]
fn a_name_is_matched_exactly_before_it_is_read_as_a_pattern() {
    let dir = folder("exact");
    let mut s = session_in(&dir);
    put(&mut s, "a.png", "plan#");
    put(&mut s, "b.png", "site, north");
    put(&mut s, "c.png", "plan1");
    let names = |r: Value| -> Vec<Value> { r["images"].as_array().unwrap().iter().map(|r| r["name"].clone()).collect() };
    assert_eq!(names(s.execute("image", &json!({ "names": "PLAN#" })).unwrap()), vec![json!("plan#")], "# is the name's own");
    assert_eq!(names(s.execute("image", &json!({ "names": "site, north" })).unwrap()), vec![json!("site, north")], "so is the comma");
    assert_eq!(names(s.execute("image", &json!({ "names": "pla?#" })).unwrap()), vec![json!("plan1")], "a pattern is still one");
    let r = s.execute("image", &json!({ "option": "detach", "names": "plan#" })).unwrap();
    assert_eq!(r["detached"], json!(["plan#"]), "{r}");
    assert_ne!(row(&mut s, "plan1"), Value::Null, "the image the pattern would match stays");
}

#[test]
fn a_script_gives_the_inputs_on_one_line_and_goes_on() {
    let dir = folder("script");
    std::fs::create_dir_all(dir.join("site plans")).unwrap();
    std::fs::write(dir.join("site plans").join("north logo.png"), png(4)).unwrap();
    let mut s = session_in(&dir);
    put(&mut s, "old/logo.png", "logo");
    s.script("-image path logo \"site plans/north logo.png\"\nLINE 0,0 5,5\n\n").unwrap();
    let r = row(&mut s, "logo");
    assert_eq!((r["path"].clone(), r["status"].clone()), (json!("site plans/north logo.png"), json!("Loaded")), "{:?}", s.log);
    let lines = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 1, "the next line is the next command: {:?}", s.log);
}
