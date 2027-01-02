//! REFEDIT on xrefs and nested references (gap F2): the source drawing written back on REFCLOSE
//! Save (with a backup; refused for read-only, locked or changed files) and nesting levels.
//! Files go in a folder under Cargo's temporary directory for integration tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_engine::cmd::file::{IoHooks, Version, set_dwg_notes, set_io, set_write_as};
use cadcraft_engine::doc::geom::{Vec2, Vec3};
use cadcraft_engine::doc::{Block, Circle, Drawing, Entity, EntityKind, Handle, Insert, Layer, Line, XrefStatus};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

/// The real file formats, for every test in this binary that opens or saves files (the hooks are
/// process-wide and the first ones set stay).
pub(crate) fn hooks() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        // The test output exposes the exact area sent to the plotter before a LISP routine ends.
        plot: Some(|d, _, _| {
            let area = d
                .model
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Insert(i) => Some(i),
                    _ => None,
                })
                .flat_map(|i| &i.attribs)
                .find(|a| a.tag == "AREA")
                .ok_or("no plotted area")?;
            Ok(area.text.value.as_bytes().to_vec())
        }),
    });
    set_write_as(|d, name, o| {
        cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
    });
    set_dwg_notes(cadcraft_io::dwg_notes);
}

/// A fresh folder for one test, removed when the test ends however it ends (a skip, a failed
/// assertion).
struct Folder(PathBuf);

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(tag: &str) -> Folder {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("refedit-xref").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

fn save(d: &Drawing, path: &Path) {
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
}

fn read(path: &Path) -> Drawing {
    cadcraft_io::read(&std::fs::read(path).unwrap(), path).unwrap()
}

fn line(d: &mut Drawing, layer: &str, a: (f64, f64), b: (f64, f64)) -> Handle {
    let h = d.new_handle();
    let mut e = Entity::new(h, EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }));
    e.common.layer = layer.into();
    d.model.push(e);
    h
}

fn insert(block: &str, at: Vec3) -> Insert {
    Insert {
        block: block.into(),
        insert: at,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

/// A site plan: a line on layer Walls and a reference to its block Tree (a circle).
fn site() -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Walls".into(), ..Layer::default() });
    let wall = line(&mut d, "Walls", (0.0, 0.0), (10.0, 0.0));
    let mut tree = Block::new("Tree");
    let c = d.new_handle();
    tree.entities.push(Entity::new(c, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    d.blocks.insert("Tree".into(), Arc::new(tree));
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Insert(insert("Tree", Vec3::new(5.0, 0.0, 0.0)))));
    (d, wall)
}

/// A host drawing (saved as host.dxf) with site.dxf attached at (100, 0).
fn attached(tag: &str) -> (Session, Folder, Handle, String) {
    hooks();
    let dir = folder(tag);
    let (d, wall) = site();
    save(&d, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    let r = s.execute("xattach", &json!({ "path": "site.dxf", "at": [100, 0] })).unwrap();
    let insert = r["handle"].as_str().unwrap().to_string();
    (s, dir, wall, insert)
}

fn hx(v: Value) -> String {
    v.get("handle").unwrap_or(&v["handles"][0]).as_str().unwrap().to_string()
}

fn working(r: &Value) -> Vec<String> {
    r["working"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

fn find_line(s: &Session, hs: &[String]) -> String {
    let d = s.doc().unwrap();
    hs.iter().find(|h| matches!(d.entity(Handle::parse_hex(h).unwrap()).unwrap().kind, EntityKind::Line(_))).unwrap().clone()
}

#[test]
fn editing_an_xref_writes_its_drawing_back_with_a_backup() {
    let (mut s, dir, wall, insert) = attached("save");
    let file = dir.join("site.dxf");
    // A layer of the host only, current for what is drawn during the edit.
    s.execute("layer.new", &json!({ "name": "Added", "current": true })).unwrap();
    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    assert_eq!(r["xref"]["name"], "site");
    let work = working(&r);
    assert_eq!(work.len(), 2);
    // Everything but the working set is locked while editing, and drawn faded.
    let l = find_line(&s, &work);
    s.execute("move", &json!({ "handles": [l], "delta": [0, 5] })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(out["objects"], 3);
    assert!(out.get("notSaved").is_none() && !s.log.iter().any(|m| m.contains("Not saved")), "the file keeps everything: no warning");
    assert!(out["file"].as_str().unwrap().ends_with("site.dxf"));
    let bak = dir.join("site.dxf.bak");
    assert!(out["backup"].as_str().unwrap().ends_with("site.dxf.bak"), "{out}");
    assert_eq!(read(&bak).model.len(), 2, "the previous file is kept");
    // The file holds the edit, in its own coordinates, with the line's own handle.
    let back = read(&file);
    assert_eq!(back.model.len(), 3);
    let moved = back.entity(wall).expect("the edited line keeps its handle");
    let EntityKind::Line(ln) = &moved.kind else { panic!() };
    assert!((ln.a.y - 5.0).abs() < 1e-9 && (ln.a.x).abs() < 1e-9, "{ln:?}");
    assert_eq!(moved.common.layer, "Walls", "the xref's layer loses its prefix");
    let new_line = back.model.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.y - 20.0).abs() < 1e-9)).unwrap();
    assert_eq!(new_line.common.layer, "Added");
    assert!(back.layer("Added").is_some(), "a host layer the new line uses comes along");
    // The host shows the xref as written (loaded again), and nothing of the edit is left.
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none());
    assert_eq!(d.block("site").unwrap().entities.len(), 3);
    assert_eq!(d.block("site").unwrap().xref_status, XrefStatus::Loaded);
}

#[test]
fn a_block_of_the_xref_is_written_into_that_block() {
    let (mut s, dir, _, insert) = attached("nested");
    let levels = s.execute("refedit.levels", &json!({ "handle": insert })).unwrap();
    let names: Vec<&str> = levels["levels"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["site", "site|Tree"]);
    let r = s.execute("refedit", &json!({ "handle": insert, "nested": "site|Tree" })).unwrap();
    assert_eq!(r["block"], "site|Tree");
    assert_eq!(r["path"].as_array().unwrap().len(), 1);
    assert!(r["faded"].as_u64().unwrap() >= 1, "the site's other objects stand faded around it");
    let c = working(&r)[0].clone();
    // The circle shows at the tree's place in the drawing: (100 + 5, 0).
    let EntityKind::Circle(circle) = &s.doc().unwrap().entity(Handle::parse_hex(&c).unwrap()).unwrap().kind else { panic!() };
    assert!((circle.center.x - 105.0).abs() < 1e-9);
    s.execute("scale", &json!({ "handles": [c], "base": [105, 0], "factor": 2 })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    let back = read(&dir.join("site.dxf"));
    let EntityKind::Circle(c) = &back.block("Tree").unwrap().entities.iter().next().unwrap().kind else { panic!() };
    assert!((c.radius - 2.0).abs() < 1e-9);
}

#[test]
fn a_block_of_the_xref_is_written_into_its_own_spelling() {
    hooks();
    let dir = folder("spelling");
    let mut d = Drawing::new_metric();
    let mut other = Block::new("TAG");
    other.entities.push(Entity::new(d.new_handle(), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    let mut own = Block::new("tag");
    own.entities.push(Entity::new(d.new_handle(), EntityKind::Insert(insert("TAG", Vec3::ZERO))));
    let l = d.new_handle();
    own.entities.push(Entity::new(l, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    d.blocks.insert("TAG".into(), Arc::new(other));
    d.blocks.insert("tag".into(), Arc::new(own));
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Insert(insert("tag", Vec3::ZERO))));
    save(&d, &dir.join("site.dxf"));

    let (mut s, host) = host_with(&dir, "site.dxf", "site");
    let r = s.execute("refedit", &json!({ "handle": host, "nested": "site|tag" })).unwrap();
    let line = find_line(&s, &working(&r));
    s.execute("erase", &json!({ "handles": [line] })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    let back = read(&dir.join("site.dxf"));
    assert!(matches!(back.blocks["TAG"].entities.iter().next().unwrap().kind, EntityKind::Circle(_)), "the other definition was overwritten");
    assert_eq!(back.blocks["tag"].entities.len(), 1);
}

#[test]
fn locked_read_only_or_changed_files_are_not_overwritten() {
    // A lock file of another program: refused at the start.
    let (mut s, dir, _, insert) = attached("locked");
    let file = dir.join("site.dxf");
    std::fs::write(dir.join("site.dwl"), b"lock").unwrap();
    let e = s.execute("refedit", &json!({ "handle": insert })).unwrap_err().to_string();
    assert!(e.contains("open in another program"), "{e}");
    std::fs::remove_file(dir.join("site.dwl")).unwrap();

    // Changed on disk while editing: the save is refused, the edit stays, Discard ends it.
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let mut other = read(&file);
    line(&mut other, "0", (0.0, 50.0), (1.0, 50.0));
    std::thread::sleep(std::time::Duration::from_millis(20));
    save(&other, &file);
    let e = s.execute("refclose", &json!({ "option": "save" })).unwrap_err().to_string();
    assert!(e.contains("changed since"), "{e}");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(read(&file).model.len(), 3, "the other program's change is kept");

    // Changed since it was loaded: reload first.
    let e = s.execute("refedit", &json!({ "handle": insert })).unwrap_err().to_string();
    assert!(e.contains("since") && e.contains("reload"), "{e}");
    s.execute("-xref", &json!({ "option": "reload", "names": "site" })).unwrap();

    // Read-only: refused.
    let mut perm = std::fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&file, perm.clone()).unwrap();
    let e = s.execute("refedit", &json!({ "handle": insert })).unwrap_err().to_string();
    assert!(e.contains("read-only"), "{e}");
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&file, perm).unwrap();

    // Open in another drawing tab of this session: refused.
    s.execute("qsave", &json!({})).unwrap();
    let host = s.state().unwrap().path.clone().unwrap();
    s.execute("open", &json!({ "path": file.to_string_lossy() })).unwrap();
    s.execute("open", &json!({ "path": host })).unwrap();
    let ih = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    let e = s.execute("refedit", &json!({ "handle": ih.hex() })).unwrap_err().to_string();
    assert!(e.contains("another drawing tab"), "{e}");
}

#[test]
fn nested_block_references_are_picked_through_their_parents() {
    let mut s = Session::new();
    let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Inner", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let i = hx(s.execute("insert", &json!({ "name": "Inner", "at": [10, 0] })).unwrap());
    let l = hx(s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap());
    s.execute("block", &json!({ "name": "Outer", "base": [0, 0], "handles": [i, l], "keep": "delete" })).unwrap();
    let o = hx(s.execute("insert", &json!({ "name": "Outer", "at": [100, 100] })).unwrap());

    // At the command line: pick, Next to the nested level, OK.
    s.start("refedit").unwrap();
    s.input(Input::Pick(vec![Handle::parse_hex(&o).unwrap()])).unwrap();
    assert!(s.prompt_text().contains("Select nesting level"), "{}", s.prompt_text());
    assert!(s.log.iter().any(|m| m.contains("Reference name: Outer")));
    s.input(Input::Enter).unwrap(); // Next
    assert!(s.log.iter().any(|m| m.contains("Reference name: Inner")));
    s.cmdline("o").unwrap();
    let d = s.doc().unwrap();
    let r = d.refedit.clone().unwrap();
    assert_eq!(r.block, "Inner");
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.ghosts.len(), 1, "Outer's line stands faded");
    let EntityKind::Circle(circle) = &d.entity(r.items[0].copy).unwrap().kind else { panic!() };
    assert!(circle.center.xy().near(Vec2::new(110.0, 100.0), 1e-9));
    // Only the working set can change: Outer's faded line is locked.
    s.execute("move", &json!({ "handles": [r.items[0].copy.hex()], "delta": [0, 3] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Circle(c) = &d.block("Inner").unwrap().entities.iter().next().unwrap().kind else { panic!() };
    assert!(c.center.xy().near(Vec2::new(0.0, 3.0), 1e-9), "{c:?}");
    assert_eq!(d.block("Outer").unwrap().entities.len(), 2, "the parent is untouched");
    // Bad paths are refused.
    assert!(s.execute("refedit", &json!({ "handle": o, "path": ["FFFFF"] })).is_err());
    assert!(s.execute("refedit", &json!({ "handle": o, "path": "x" })).is_err());
    assert!(s.execute("refedit", &json!({ "handle": o, "nested": "Nope" })).is_err());
    let _ = Vec2::ZERO;
}

/// A symbolic link at `link` to `target`; `None` where the system doesn't let a test make one
/// (Windows without the privilege), and the test is skipped there. CI runs it on Linux.
fn symlink(target: &Path, link: &Path) -> Option<()> {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(not(any(unix, windows)))]
    let made: std::io::Result<()> = Err(std::io::Error::other("no symbolic links"));
    match made {
        Ok(()) => Some(()),
        Err(e) => {
            eprintln!("skipped: symbolic links can't be made here ({e})");
            None
        }
    }
}

fn is_plain_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// Review of #2355: a link planted at the temporary or backup path beside the xref must not take
/// the write (CWE-59). Before, the new bytes went into `victim.txt` through `site.dxf.cadcraft-tmp`
/// and `site.dxf` itself became that link.
#[test]
fn links_planted_beside_the_xref_are_not_written_through() {
    let (mut s, dir, _, insert) = attached("planted");
    let file = dir.join("site.dxf");
    let (victim, other) = (dir.join("victim.txt"), dir.join("other.txt"));
    std::fs::write(&victim, b"victim").unwrap();
    std::fs::write(&other, b"other").unwrap();
    if symlink(&victim, &dir.join("site.dxf.cadcraft-tmp")).is_none() {
        return;
    }
    symlink(&other, &dir.join("site.dxf.bak")).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim", "nothing is written through the planted link");
    assert_eq!(std::fs::read(&other).unwrap(), b"other", "nor through a link at the backup");
    assert!(is_plain_file(&file), "the xref's file is still a file, not a link");
    assert_eq!(read(&file).model.len(), 3, "and holds the edit");
    assert!(is_plain_file(&dir.join("site.dxf.bak")), "the link at the backup is replaced by the backup");
    assert_eq!(read(&dir.join("site.dxf.bak")).model.len(), 2);
}

/// Review of #2355: the xref's own path turned into a link to another file during the edit (here
/// a byte-identical copy with the same time, so the change check can't tell) is not written.
#[test]
fn an_xref_path_turned_into_a_link_during_the_edit_is_not_written() {
    let (mut s, dir, _, insert) = attached("swapped");
    let file = dir.join("site.dxf");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let target = elsewhere.join("victim.dxf");
    if symlink(&file, &dir.join("probe")).is_none() {
        return;
    }
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::copy(&file, &target).unwrap();
    std::fs::OpenOptions::new().write(true).open(&target).unwrap().set_modified(modified).unwrap();
    std::fs::rename(&file, dir.join("moved.dxf")).unwrap();
    symlink(&target, &file).unwrap();
    let before = std::fs::read(&target).unwrap();
    let e = s.execute("refclose", &json!({ "option": "save" })).unwrap_err().to_string();
    assert!(e.contains("leads to another file"), "{e}");
    assert_eq!(std::fs::read(&target).unwrap(), before, "the link's target is untouched");
    assert!(!elsewhere.join("victim.dxf.bak").exists() && !dir.join("site.dxf.bak").exists(), "no backup either");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

/// Review of #2355: `site.dxf` and `site.dwg` in one folder both used to back up to `site.bak`,
/// so editing one and then the other lost the first one's old copy. They keep their own now, named
/// as SAVE names them (`site.dxf.bak`, `site.bak`).
#[test]
fn xrefs_of_one_name_in_one_folder_keep_their_own_backups() {
    // These files are our own: DWG is read and written in this process.
    cadcraft_io::dwg_worker::allow_in_process();
    hooks();
    let dir = folder("two-backups");
    let (d, _) = site();
    let (dxf, dwg) = (dir.join("site.dxf"), dir.join("site.dwg"));
    save(&d, &dxf);
    save(&d, &dwg);
    let (old_dxf, old_dwg) = (std::fs::read(&dxf).unwrap(), std::fs::read(&dwg).unwrap());
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    for (path, name, x) in [("site.dxf", "a", 0), ("site.dwg", "b", 100)] {
        let r = s.execute("xattach", &json!({ "path": path, "name": name, "at": [x, 0] })).unwrap();
        s.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
        s.execute("line", &json!({ "points": [[x, 20], [x + 10, 20]] })).unwrap();
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
    }
    assert_eq!(std::fs::read(dir.join("site.dxf.bak")).unwrap(), old_dxf, "the DXF's previous file");
    assert_eq!(std::fs::read(dir.join("site.bak")).unwrap(), old_dwg, "the DWG's previous file");
    assert_eq!((read(&dxf).model.len(), read(&dwg).model.len()), (3, 3), "both hold their edit");
}

/// A host drawing (host.dxf in `dir`) with `file` of `dir` attached as xref `name` at (100, 0).
fn host_with(dir: &Path, file: &str, name: &str) -> (Session, String) {
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    let r = s.execute("xattach", &json!({ "path": file, "name": name, "at": [100, 0] })).unwrap();
    (s, r["handle"].as_str().unwrap().to_string())
}

/// The `$ACADVER` an ASCII DXF declares.
fn dxf_version(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.windows(3).find(|w| w[0] == "$ACADVER" && w[1] == "1").map(|w| w[2].to_string())
}

/// Review of #2355: the xref was saved in the writer's default version (an R2000 DWG came back
/// as 2004, AC1018). It is written back in the version, and form, it was read in.
#[test]
fn an_xref_is_written_back_in_the_version_it_was_read_in() {
    // These files are our own: DWG is read and written in this process.
    cadcraft_io::dwg_worker::allow_in_process();
    hooks();
    let dir = folder("versions");
    let (d, _) = site();
    let write = |name: &str, version: Version, binary: bool| {
        let p = dir.join(name);
        let opts = cadcraft_io::SaveOptions { version: Some(version), binary };
        std::fs::write(&p, cadcraft_io::write_with(&d, &p, &opts).unwrap()).unwrap();
        p
    };
    let dwg = write("old.dwg", Version::R2000, false);
    let dxf = write("old.dxf", Version::R2004, false);
    let bin = write("bin.dxf", Version::R2010, true);
    assert_eq!((&std::fs::read(&dwg).unwrap()[..6], dxf_version(&std::fs::read(&dxf).unwrap()).as_deref()), (&b"AC1015"[..], Some("AC1018")));
    for (file, name) in [("old.dwg", "a"), ("old.dxf", "b"), ("bin.dxf", "c")] {
        let (mut s, insert) = host_with(&dir, file, name);
        let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
        assert_eq!(r["xref"]["binary"], file == "bin.dxf", "{r}");
        s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
    }
    let (dwg_bytes, dxf_bytes, bin_bytes) = (std::fs::read(&dwg).unwrap(), std::fs::read(&dxf).unwrap(), std::fs::read(&bin).unwrap());
    assert_eq!(&dwg_bytes[..6], b"AC1015", "the R2000 DWG stays R2000");
    assert_eq!(dxf_version(&dxf_bytes).as_deref(), Some("AC1018"), "the 2004 DXF stays 2004");
    assert!(bin_bytes.starts_with(b"AutoCAD Binary DXF"), "the binary DXF stays binary");
    assert_eq!(read(&bin).header.get("ACADVER").and_then(cadcraft_engine::doc::HVal::as_str), Some("AC1024"), "and 2010");
    assert_eq!((read(&dwg).model.len(), read(&dxf).model.len(), read(&bin).model.len()), (3, 3, 3), "each holds its edit");
}

/// Review of #2355: an R12 DXF xref came back as an R2000 one. CADCraft doesn't write R12, so the
/// edit is refused before it begins (no work lost), and the file is left as it is.
#[test]
fn an_xref_in_a_version_cadcraft_cannot_write_is_not_edited_in_place() {
    hooks();
    let dir = folder("r12");
    let r12 = "0
SECTION
2
HEADER
9
$ACADVER
1
AC1009
0
ENDSEC
0
SECTION
2
ENTITIES
0
LINE
8
0
10
0
20
0
11
1
21
1
0
ENDSEC
0
EOF
";
    std::fs::write(dir.join("r12.dxf"), r12).unwrap();
    let (mut s, insert) = host_with(&dir, "r12.dxf", "old");
    let e = s.execute("refedit", &json!({ "handle": insert })).unwrap_err().to_string();
    assert!(e.contains("AC1009") && e.contains("XOPEN"), "{e}");
    assert!(s.doc().unwrap().refedit.is_none());
    assert_eq!(std::fs::read_to_string(dir.join("r12.dxf")).unwrap(), r12, "the file is untouched");
}

/// Review of #2355: SAVE says what a file can't keep; the write-back said nothing. A 2013 DXF xref
/// holding a solid whose ACIS geometry is SAT text (no data store record) loses it when written:
/// the save says so, names it in `notSaved`, and points at the backup that still has it.
#[test]
fn what_the_xref_file_cannot_keep_is_reported() {
    hooks();
    let dir = folder("lost");
    let dxf = "0
SECTION
2
HEADER
9
$ACADVER
1
AC1027
0
ENDSEC
0
SECTION
2
ENTITIES
               0
LINE
5
20
8
0
10
0
20
0
11
1
21
1
               0
3DSOLID
5
21
100
AcDbEntity
8
0
100
AcDbModelerGeometry
70
1
1
400 0 1 0
               0
ENDSEC
0
EOF
";
    std::fs::write(dir.join("solid.dxf"), dxf).unwrap();
    let (mut s, insert) = host_with(&dir, "solid.dxf", "solid");
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(out["notSaved"], json!({ "3DSOLID": 1 }), "{out}");
    let warning = s.log.iter().find(|m| m.contains("Not saved in the DXF file")).expect("a warning on the command line");
    assert!(warning.contains("1 3DSOLID") && warning.contains("solid.dxf.bak"), "{warning}");
    assert!(std::fs::read_to_string(dir.join("solid.dxf.bak")).unwrap().contains("3DSOLID"), "the backup still has it");
}

/// SAVE says what a DWG keeps only in part; the write-back of a DWG xref didn't. A linetype of this
/// drawing with more dashes than a DWG counts comes along cut, and REFCLOSE says so. A DXF xref
/// keeps all of it, and a DWG that keeps the edit whole gets no note.
#[test]
fn what_a_dwg_xref_keeps_in_part_is_reported() {
    use cadcraft_engine::doc::Linetype;
    // The file is our own: DWG is read and written in this process.
    cadcraft_io::dwg_worker::allow_in_process();
    hooks();
    let dir = folder("dwg-notes");
    let (d, _) = site();
    for (file, dashes, cut) in [("long.dwg", 256, true), ("short.dwg", 4, false), ("long.dxf", 256, false)] {
        save(&d, &dir.join(file));
        let (mut s, insert) = host_with(&dir, file, "plan");
        let pattern: Vec<f64> = (0..dashes).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        s.doc_mut().unwrap().linetypes.push(Linetype::simple("Dashes", "", &pattern));
        s.execute("refedit", &json!({ "handle": insert })).unwrap();
        let l = Handle::parse_hex(&hx(s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap())).unwrap();
        s.doc_mut().unwrap().modify_entity(l, |e| e.common.linetype = "Dashes".into()).unwrap();
        let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
        let kept = read(&dir.join(file)).linetype("Dashes").map(|l| l.pattern.len());
        let said = s.log.iter().filter(|m| m.contains(file) && m.contains("1 linetype has more than")).count();
        if cut {
            assert_eq!(kept, Some(255), "{file}");
            assert_eq!(said, 1, "{file}: {:?}", s.log);
            let warnings = out["warnings"].as_array().expect("the note in the result");
            assert!(matches!(warnings.as_slice(), [w] if w.as_str().is_some_and(|w| w.contains(file) && w.contains("1 linetype"))), "{out}");
        } else {
            assert_eq!(kept, Some(dashes), "{file}");
            assert_eq!(said, 0, "{file}: {:?}", s.log);
            assert!(out.get("warnings").is_none(), "{out}");
        }
    }
}

/// Review of #2355: a reference nested with different X and Y scales was offered as a level, and
/// OK then refused it. It isn't offered (nor anything below it); a uniformly scaled one is.
#[test]
fn nested_references_refedit_cannot_open_are_not_offered() {
    let mut s = Session::new();
    let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Leaf", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let uniform = hx(s.execute("insert", &json!({ "name": "Leaf", "at": [10, 0], "scale": 2 })).unwrap());
    let stretched = hx(s.execute("insert", &json!({ "name": "Leaf", "at": [20, 0], "scale": [2, 1] })).unwrap());
    s.execute("block", &json!({ "name": "Holder", "base": [0, 0], "handles": [uniform, stretched], "keep": "delete" })).unwrap();
    let o = hx(s.execute("insert", &json!({ "name": "Holder", "at": [0, 0] })).unwrap());
    let levels = s.execute("refedit.levels", &json!({ "handle": o })).unwrap();
    let names: Vec<&str> = levels["levels"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Holder", "Leaf"], "{levels}");
    // The one offered opens.
    let path = levels["levels"][1]["path"].clone();
    s.execute("refedit", &json!({ "handle": o, "path": path })).unwrap();
}

/// Review of #2355: the faded copies carried XFADECTL in their own transparency, so lowering
/// XFADECTL during the edit left them faded. They keep the object's own transparency now; the
/// fade is drawn from the current XFADECTL.
#[test]
fn faded_copies_keep_their_own_transparency() {
    let mut s = Session::new();
    let a = hx(s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap());
    let b = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Pair", "base": [0, 0], "handles": [a, b], "keep": "delete" })).unwrap();
    let i = hx(s.execute("insert", &json!({ "name": "Pair", "at": [0, 0] })).unwrap());
    let d = s.doc().unwrap();
    let blk = d.block("Pair").unwrap();
    let line = blk.entities.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    let own = blk.entities.iter().find(|e| matches!(e.kind, EntityKind::Circle(_))).unwrap().common.transparency;
    s.execute("refedit", &json!({ "handle": i, "objects": [line.hex()] })).unwrap();
    let d = s.doc().unwrap();
    let r = d.refedit.clone().unwrap();
    let ghost = d.entity(r.ghosts[0].0).unwrap();
    assert_eq!(ghost.common.transparency, own, "the circle's copy is faded by the renderer, not by its own transparency");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

/// Review of #2355: the xref's file opened in another tab after the edit began was overwritten
/// by REFCLOSE Save; the save is refused while it is open there.
#[test]
fn an_xref_opened_in_another_tab_during_the_edit_is_not_written() {
    let (mut s, dir, _, insert) = attached("tab-later");
    let file = dir.join("site.dxf");
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let host = s.active;
    s.execute("open", &json!({ "path": file.to_string_lossy() })).unwrap();
    s.execute("document.switch", &json!({ "index": host })).unwrap();
    let before = std::fs::read(&file).unwrap();
    let e = s.execute("refclose", &json!({ "option": "save" })).unwrap_err().to_string();
    assert!(e.contains("another drawing tab"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the file is untouched");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
}

/// Review of #2355: the "loaded" stamp was one per file for the whole process, so a second drawing
/// loading the xref later moved the first drawing's baseline. Here the file changes (same objects,
/// moved) after the first drawing loaded it: that drawing still shows the old geometry, and REFEDIT
/// there must refuse rather than pair the old geometry with the new file.
#[test]
fn each_drawing_keeps_its_own_xref_baseline() {
    let (mut first, dir, _, insert) = attached("baseline");
    let file = dir.join("site.dxf");
    let mut moved = read(&file);
    let h = moved.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    moved
        .modify_entity(h, |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.y += 1.0;
            }
        })
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    save(&moved, &file);
    // Another drawing loads the changed file.
    let other_host = dir.join("other.dxf");
    save(&Drawing::new_metric(), &other_host);
    let mut second = Session::new();
    second.execute("open", &json!({ "path": other_host.to_string_lossy() })).unwrap();
    let r = second.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
    second.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
    second.execute("refclose", &json!({ "option": "discard" })).unwrap();
    // The first drawing loaded the earlier file.
    let e = first.execute("refedit", &json!({ "handle": insert })).unwrap_err().to_string();
    assert!(e.contains("changed since") && e.contains("reload"), "{e}");
}

/// Review of #2355: multileader and table styles of the host that objects drawn during the edit
/// use were not copied into the xref's file, so they lost their style there.
#[test]
fn host_multileader_and_table_styles_come_along() {
    let (mut s, dir, _, insert) = attached("styles");
    s.execute("mleaderstyle", &json!({ "name": "Callout", "textHeight": 7, "current": true })).unwrap();
    s.execute("tablestyle", &json!({ "name": "Schedule", "textHeight": 4, "current": true })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("mleader", &json!({ "points": [[100, 30], [110, 40]], "text": "A" })).unwrap();
    s.execute("table", &json!({ "at": [120, 30], "rows": 1, "cols": 1 })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&dir.join("site.dxf"));
    let mleader = back.model.iter().find_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m.style.clone()) } else { None }).unwrap();
    let table = back.model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t.style.clone()) } else { None }).unwrap();
    assert_eq!((mleader.as_str(), table.as_str()), ("Callout", "Schedule"));
    let ml = back.mleader_styles.iter().find(|t| t.name == "Callout").expect("the multileader style is in the file");
    assert!((ml.text_height - 7.0).abs() < 1e-9);
    let ts = back.table_styles.iter().find(|t| t.name == "Schedule").expect("the table style is in the file");
    assert!((ts.text_height - 4.0).abs() < 1e-9);
}

/// Automation roots (#1472): an agent confined to its folders can't have REFCLOSE write an xref, or
/// the xref's `.bak`, outside its write root, and can't start an edit in place of one it may not
/// write. The refusals leave the xref, its backup and the host as they were.
#[test]
fn a_confined_session_does_not_write_an_xref_outside_its_write_root() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};
    let (mut s, dir, _, insert) = attached("confined");
    let file = dir.join("site.dxf");
    let before = std::fs::read(&file).unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // The xref's folder may be read but not written.
    let roots = AutomationRoots::new(Some(&dir), Some(&out)).unwrap();

    // REFEDIT of an xref it couldn't save is refused before the edit begins.
    let e = confine(roots.as_ref(), || s.execute("refedit", &json!({ "handle": insert }))).unwrap_err().to_string();
    assert!(e.contains("outside") || e.contains("write"), "{e}");
    assert!(s.doc().unwrap().refedit.is_none(), "no edit began");

    // An edit begun without the roots isn't written once they are in force.
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let e = confine(roots.as_ref(), || s.execute("refclose", &json!({ "option": "save" }))).unwrap_err().to_string();
    assert!(e.contains("outside") || e.contains("write"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the xref is unchanged");
    assert!(std::fs::symlink_metadata(dir.join("site.dxf.bak")).is_err(), "no backup was written");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
    assert_eq!(s.doc().unwrap().block("site").unwrap().entities.len(), 2, "the host still shows the xref as it was");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();

    // Roots that don't reach the xref's folder: it isn't read for an edit either.
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("out")).unwrap();
    let roots = AutomationRoots::new(Some(&elsewhere), Some(&elsewhere.join("out"))).unwrap();
    let e = confine(roots.as_ref(), || s.execute("refedit", &json!({ "handle": insert }))).unwrap_err().to_string();
    assert!(s.doc().unwrap().refedit.is_none(), "no edit began: {e}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

/// The write-back reports what a file can't keep as SAVE does (`lost_writing`), not only solids
/// in a 2013 DXF: an R2000 DXF xref has no place for a proxy's separate strings (#3229), so the
/// save names the proxy it leaves out, with the DXF's reason and the backup that keeps it.
#[test]
fn a_proxy_an_r2000_dxf_xref_cannot_keep_is_reported() {
    hooks();
    let dir = folder("proxy");
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n20\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n0\nACAD_PROXY_ENTITY\n5\n21\n100\nAcDbEntity\n8\n0\n100\nAcDbProxyEntity\n90\n498\n91\n500\n162\n8\n161\n16\n310\nAABB\n0\nENDSEC\n0\nEOF\n";
    std::fs::write(dir.join("proxy.dxf"), dxf).unwrap();
    let (mut s, insert) = host_with(&dir, "proxy.dxf", "proxy");
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(out["notSaved"], json!({ "ACAD_PROXY_ENTITY": 1 }), "{out}");
    let warning = s.log.iter().find(|m| m.contains("Not saved in the DXF file")).expect("a warning on the command line");
    assert!(warning.contains("before 2007") && warning.contains("1 ACAD_PROXY_ENTITY") && warning.contains("proxy.dxf.bak"), "{warning}");
}

/// Review of #2355: a reference to another xref of the host, added to the working set with
/// REFSET, would be written into the xref's drawing naming a block that drawing doesn't define.
/// The save is refused instead; the file, its backup and the edit stay as they were.
#[test]
fn a_reference_to_another_xref_of_the_host_is_not_written_into_the_xref() {
    let (mut s, dir, _, insert) = attached("other-xref");
    let (other, _) = site();
    save(&other, &dir.join("other.dxf"));
    let r = s.execute("xattach", &json!({ "path": "other.dxf", "at": [0, 100] })).unwrap();
    let other_insert = r["handle"].as_str().unwrap().to_string();
    let file = dir.join("site.dxf");
    let before = std::fs::read(&file).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("refset", &json!({ "add": [other_insert] })).unwrap();
    let e = s.execute("refclose", &json!({ "option": "save" })).unwrap_err().to_string();
    assert!(e.contains("\"other\""), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the xref is unchanged");
    assert!(std::fs::symlink_metadata(dir.join("site.dxf.bak")).is_err(), "no backup was written");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

/// A dimension drawn during the edit with a host dimension style whose arrowhead is a block of
/// the host: the block comes along with the style, so the xref's drawing defines what it names.
#[test]
fn a_host_dimension_styles_arrow_block_comes_along() {
    let (mut s, dir, _, insert) = attached("arrow-block");
    {
        let d = s.doc_mut().unwrap();
        let mut pin = Block::new("Pin");
        let h = d.new_handle();
        pin.entities.push(Entity::new(h, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 0.5 })));
        d.blocks.insert("Pin".into(), Arc::new(pin));
        d.dim_styles.push(cadcraft_engine::doc::DimStyle { name: "Pinned".into(), arrow_block: "Pin".into(), ..Default::default() });
        d.header.set_str("DIMSTYLE", "Pinned");
    }
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [100, 30], "p2": [110, 30], "at": [105, 40] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&dir.join("site.dxf"));
    assert_eq!(back.dim_style("Pinned").expect("the style comes along").arrow_block, "Pin");
    assert!(back.block("Pin").is_some(), "and the block its arrowheads are");
}

/// Whether `d`'s model holds a dimension attached to the objects it measures.
fn associative_dimensions(d: &Drawing) -> usize {
    d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Dimension(dm) if !dm.assoc.is_empty())).count()
}

/// Review of #2355: loading an xref drops its dimensions' associations, so the write-back leaves
/// them out of the file. Until that is kept, the save says so, as for anything else the file
/// can't keep, and names the backup that still has them. A dimension drawn during the edit
/// attaches to the host's copies, whose handles mean nothing in the xref's file: it is written
/// without them, and counted too.
#[test]
fn dimension_associations_the_write_back_drops_are_reported() {
    hooks();
    let dir = folder("assoc");
    let mut src = Session::new();
    src.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    src.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    let file = dir.join("dims.dxf");
    src.execute("saveas", &json!({ "path": file.to_string_lossy() })).unwrap();
    assert_eq!(associative_dimensions(&read(&file)), 1, "the file has an associative dimension");

    let (mut s, insert) = host_with(&dir, "dims.dxf", "dims");
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    // On the copy of the line, at (100, 0)..(110, 0) in the host.
    s.execute("dimlinear", &json!({ "p1": [100, 0], "p2": [110, 0], "at": [105, -5] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(out["notSaved"]["dimension associations"], 2, "{out}");
    let warning = s.log.iter().find(|m| m.contains("dimension associations")).expect("a warning on the command line");
    assert!(warning.contains("dims.dxf.bak"), "{warning}");
    let back = read(&file);
    assert_eq!(associative_dimensions(&back), 0, "{:?}", back.model.iter().map(|e| &e.kind).collect::<Vec<_>>());
    assert_eq!(associative_dimensions(&read(&dir.join("dims.dxf.bak"))), 1, "the backup keeps them");
}

/// Review of #2355 (follow-up): a nested reference is offered only when the reference with
/// everything above it can be opened. Each of two uniform scales of 0.0001 is fine alone, but
/// together they flatten the inner block past what REFEDIT opens, so it isn't offered.
#[test]
fn a_nested_reference_too_small_with_its_parents_is_not_offered() {
    let mut s = Session::new();
    let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Leaf", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let tiny = hx(s.execute("insert", &json!({ "name": "Leaf", "at": [0, 0], "scale": 0.0001 })).unwrap());
    let l = hx(s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap());
    s.execute("block", &json!({ "name": "Holder", "base": [0, 0], "handles": [tiny, l], "keep": "delete" })).unwrap();
    let o = hx(s.execute("insert", &json!({ "name": "Holder", "at": [0, 0], "scale": 0.0001 })).unwrap());
    let levels = s.execute("refedit.levels", &json!({ "handle": o })).unwrap();
    let names: Vec<&str> = levels["levels"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Holder"], "{levels}");
}

/// Review of #3352: the outer reference wasn't checked when listing levels, so one scaled (2, 1)
/// offered the uniformly scaled reference nested in it, which REFEDIT then refused. An outer
/// reference REFEDIT can't open offers no level; one scaled equally still offers its children.
#[test]
fn an_outer_reference_refedit_cannot_open_offers_no_nested_level() {
    let mut s = Session::new();
    let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Leaf", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let leaf = hx(s.execute("insert", &json!({ "name": "Leaf", "at": [10, 0] })).unwrap());
    s.execute("block", &json!({ "name": "Holder", "base": [0, 0], "handles": [leaf], "keep": "delete" })).unwrap();
    let stretched = hx(s.execute("insert", &json!({ "name": "Holder", "at": [0, 0], "scale": [2, 1] })).unwrap());
    let e = s.execute("refedit.levels", &json!({ "handle": stretched })).unwrap_err().to_string();
    assert!(e.contains("scaled equally"), "{e}");
    let e = s.execute("refedit", &json!({ "handle": stretched, "nested": "Leaf" })).unwrap_err().to_string();
    assert!(e.contains("scaled equally"), "{e}");
    let uniform = hx(s.execute("insert", &json!({ "name": "Holder", "at": [0, 50], "scale": 2 })).unwrap());
    let levels = s.execute("refedit.levels", &json!({ "handle": uniform })).unwrap();
    let names: Vec<&str> = levels["levels"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Holder", "Leaf"], "{levels}");
}

/// Review of #3352: an associative dimension of the xref erased during the edit was still
/// reported as written without its associations. Only dimensions that are written count.
#[test]
fn an_associative_dimension_erased_during_the_edit_is_not_reported() {
    hooks();
    let dir = folder("assoc-erased");
    let mut src = Session::new();
    src.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    src.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    let file = dir.join("dims.dxf");
    src.execute("saveas", &json!({ "path": file.to_string_lossy() })).unwrap();
    assert_eq!(associative_dimensions(&read(&file)), 1, "the file has an associative dimension");

    let (mut s, insert) = host_with(&dir, "dims.dxf", "dims");
    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let d = s.doc().unwrap();
    let dim = working(&r).into_iter().find(|h| matches!(d.entity(Handle::parse_hex(h).unwrap()).unwrap().kind, EntityKind::Dimension(_))).unwrap();
    s.execute("erase", &json!({ "handles": [dim] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(out.get("notSaved").is_none(), "{out}");
    assert!(!s.log.iter().any(|m| m.contains("dimension associations")), "{:?}", s.log);
    assert!(!read(&file).model.iter().any(|e| matches!(e.kind, EntityKind::Dimension(_))), "the dimension is gone from the file");
}

/// Review of #3352: the write-back refuses a block name the edit brings in that the xref's drawing
/// doesn't define. A reference the file already had to a block it doesn't define is not the edit's
/// doing: the save goes ahead and keeps it as it was.
#[test]
fn a_dangling_reference_the_xref_file_already_had_is_saved_as_it_was() {
    hooks();
    let dir = folder("dangling");
    let (mut d, _) = site();
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Insert(insert("Ghost", Vec3::new(3.0, 3.0, 0.0)))));
    let file = dir.join("ghost.dxf");
    save(&d, &file);
    let before = read(&file);
    assert!(before.block("Ghost").is_none() && before.entity(h).is_some(), "the file names a block it doesn't define");
    let (mut s, ins) = host_with(&dir, "ghost.dxf", "ghost");
    s.execute("refedit", &json!({ "handle": ins })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&file);
    assert_eq!(back.model.len(), before.model.len() + 1, "the edit is written");
    let EntityKind::Insert(i) = &back.entity(h).expect("the reference is kept").kind else { panic!() };
    assert_eq!((i.block.as_str(), i.insert), ("Ghost", Vec3::new(3.0, 3.0, 0.0)), "as it was");
    assert!(back.block("Ghost").is_none(), "and nothing is made up for it");
}

/// Review of #3352: a host linetype copied into the xref's drawing came without the text style its
/// text elements name, so the file named a style it doesn't define. The style comes along.
#[test]
fn a_host_linetype_brings_the_text_styles_its_dashes_use() {
    use cadcraft_engine::doc::{DashElement, Linetype, TextStyle};
    let (mut s, dir, _, insert) = attached("ltype-style");
    {
        let d = s.doc_mut().unwrap();
        d.text_styles.push(TextStyle { name: "Marks".into(), ..TextStyle::default() });
        let mut text = DashElement::dash(0.0);
        text.text = Some("G".into());
        text.style = Some("Marks".into());
        let pattern = vec![DashElement::dash(5.0), DashElement::dash(-1.0), text, DashElement::dash(-1.0)];
        d.linetypes.push(Linetype { name: "Gas".into(), description: "Gas ---- G ----".into(), pattern });
    }
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let l = Handle::parse_hex(&hx(s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap())).unwrap();
    s.doc_mut().unwrap().modify_entity(l, |e| e.common.linetype = "Gas".into()).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&dir.join("site.dxf"));
    let gas = back.linetype("Gas").expect("the linetype is in the file");
    assert!(gas.pattern.iter().any(|e| e.style.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("Marks"))), "{gas:?}");
    assert!(back.text_style("Marks").is_some(), "and the text style it uses");
}

/// The xref valve.dxf (a site plan, plus a block Valve: a line) attached as "plant" to a new host
/// in `dir`, with `valve` (given the file as read) as the host's own block Valve and a reference
/// to it at (120, 30). Returns the session, the xref's reference and the host's Valve reference.
fn host_with_its_own_valve(dir: &Path, valve: impl FnOnce(&Drawing) -> Block) -> (Session, String, String) {
    let (mut d, _) = site();
    let mut b = Block::new("Valve");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(2.0, 0.0, 0.0) })));
    d.blocks.insert("Valve".into(), Arc::new(b));
    save(&d, &dir.join("valve.dxf"));
    let (mut s, ins) = host_with(dir, "valve.dxf", "plant");
    let own = valve(&read(&dir.join("valve.dxf")));
    s.doc_mut().unwrap().blocks.insert("Valve".into(), Arc::new(own));
    let v = s.execute("insert", &json!({ "name": "Valve", "at": [120, 30] })).unwrap();
    (s, ins, hx(v))
}

/// Review of #3352: the host and the xref's drawing both define a block Valve, differently. A
/// reference to the host's Valve added with REFSET was written under that name, so in the file it
/// showed the file's Valve. The save is refused, naming the block; nothing is written.
#[test]
fn a_host_block_that_differs_from_the_xrefs_block_of_that_name_is_not_written() {
    hooks();
    let dir = folder("valve-differs");
    let (mut s, ins, v) = host_with_its_own_valve(&dir, |_| {
        let mut b = Block::new("Valve");
        b.entities.push(Entity::new(Handle(0x500), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
        b
    });
    let file = dir.join("valve.dxf");
    let before = std::fs::read(&file).unwrap();
    s.execute("refedit", &json!({ "handle": ins })).unwrap();
    s.execute("refset", &json!({ "add": [v] })).unwrap();
    let e = s.execute("refclose", &json!({ "option": "save" })).unwrap_err().to_string();
    assert!(e.contains("\"Valve\""), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the xref is unchanged");
    assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

/// Review of #3352: a host block defined exactly as the xref's block of that name is the same
/// block: a reference to it is written, naming the file's own definition.
#[test]
fn a_host_block_identical_to_the_xrefs_block_of_that_name_is_written() {
    hooks();
    let dir = folder("valve-same");
    let (mut s, ins, v) = host_with_its_own_valve(&dir, |file| (**file.block("Valve").unwrap()).clone());
    s.execute("refedit", &json!({ "handle": ins })).unwrap();
    s.execute("refset", &json!({ "add": [v] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&dir.join("valve.dxf"));
    assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "Valve")), "the reference is written");
    let valve = back.block("Valve").unwrap();
    assert_eq!(valve.entities.len(), 1);
    assert!(matches!(valve.entities.iter().next().unwrap().kind, EntityKind::Line(_)), "the file's Valve is unchanged");
}

/// Review of #3352: REFEDIT on a reference with several columns or rows (one object, many
/// instances) opened the first instance and hid them all. It is refused, saying why; nested in a
/// block, such a reference isn't offered as a level.
#[test]
fn a_reference_with_several_columns_or_rows_is_not_edited_in_place() {
    let mut s = Session::new();
    let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Leaf", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let grid = |s: &mut Session, at: [f64; 2], cols: u32, rows: u32| {
        let h = Handle::parse_hex(&hx(s.execute("insert", &json!({ "name": "Leaf", "at": at })).unwrap())).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    (i.cols, i.rows, i.col_spacing, i.row_spacing) = (cols, rows, 5.0, 5.0);
                }
            })
            .unwrap();
        h.hex()
    };
    for (cols, rows) in [(3, 1), (1, 2)] {
        let h = grid(&mut s, [0.0, 0.0], cols, rows);
        let e = s.execute("refedit", &json!({ "handle": h })).unwrap_err().to_string();
        assert!(e.contains("columns or rows"), "{e}");
        let d = s.doc().unwrap();
        assert!(d.refedit.is_none() && d.entity(Handle::parse_hex(&h).unwrap()).unwrap().common.visible, "nothing began, nothing hidden");
    }
    // Nested: not offered, and refused through a path.
    let multi = grid(&mut s, [10.0, 0.0], 2, 2);
    let one = hx(s.execute("insert", &json!({ "name": "Leaf", "at": [50, 0] })).unwrap());
    s.execute("block", &json!({ "name": "Holder", "base": [0, 0], "handles": [multi, one], "keep": "delete" })).unwrap();
    let o = hx(s.execute("insert", &json!({ "name": "Holder", "at": [0, 0] })).unwrap());
    let levels = s.execute("refedit.levels", &json!({ "handle": o })).unwrap();
    assert_eq!(levels["levels"].as_array().unwrap().len(), 2, "Holder and the single Leaf: {levels}");
    let inner =
        s.doc().unwrap().block("Holder").unwrap().entities.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.cols > 1)).unwrap().handle;
    let e = s.execute("refedit", &json!({ "handle": o, "path": [inner.hex()] })).unwrap_err().to_string();
    assert!(e.contains("columns or rows"), "{e}");
}

/// Review of #3352: a file dated before 1970 had no stamp (its time was counted from 1970), so it
/// always looked changed and REFEDIT refused it even after a reload. The time is kept as it is.
#[test]
fn an_xref_file_dated_before_1970_can_be_edited_in_place() {
    let (mut s, dir, _, insert) = attached("pre-1970");
    let file = dir.join("site.dxf");
    let old = std::time::UNIX_EPOCH - std::time::Duration::from_secs(10 * 365 * 86_400);
    let set = std::fs::OpenOptions::new().write(true).open(&file).and_then(|f| f.set_modified(old));
    if set.is_err() || std::fs::metadata(&file).and_then(|m| m.modified()).ok() != Some(old) {
        eprintln!("skipped: this file system doesn't keep a time before 1970 ({set:?})");
        return;
    }
    s.execute("-xref", &json!({ "option": "reload", "names": "site" })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(read(&file).model.len(), 3, "the edit is written");
}

/// Review of #3352: UNDO after a saved REFCLOSE brought the edit back, with the file's stamp from
/// before the save, so it could never be saved again. The save is an undo barrier: UNDO says the
/// edit was saved to its file and leaves the drawing as saved. A discarded edit still comes back.
#[test]
fn undo_after_a_saved_xref_edit_does_not_bring_the_edit_back() {
    let (mut s, dir, _, insert) = attached("undo-saved");
    let file = dir.join("site.dxf");
    s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().refedit.is_some(), "a discarded edit comes back with UNDO");

    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = std::fs::read(&file).unwrap();
    let e = s.execute("undo", &json!({})).unwrap_err().to_string();
    assert!(e.contains("saved to") && e.contains("site.dxf"), "{e}");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "the edit doesn't come back");
    assert_eq!(d.block("site").unwrap().entities.len(), 3, "the host shows the xref as saved");
    assert_eq!(std::fs::read(&file).unwrap(), saved, "the file is as saved");
    // The xref can be edited and saved again.
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 30], [110, 30]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(read(&file).model.len(), 4);
}

/// UNDO End makes one step of a group, but not across a REFCLOSE Save: U takes back what the group
/// did after the save and stops there. A discarded edit wrote nothing, so the group stays one step,
/// also when the xref's file changed and is reloaded after the edit.
#[test]
fn a_closed_undo_group_does_not_reach_past_a_saved_xref_edit() {
    for (save, reload) in [(true, false), (false, false), (false, true)] {
        let (mut s, dir, _, insert) = attached("undo-group-refclose");
        let file = dir.join("site.dxf");
        let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let host = s.doc().unwrap().model.len();
        run(&mut s, "undo", json!({ "mode": "begin" }));
        run(&mut s, "line", json!({ "points": [[0, 50], [10, 50]] }));
        run(&mut s, "refedit", json!({ "handle": insert }));
        run(&mut s, "line", json!({ "points": [[100, 20], [110, 20]] }));
        run(&mut s, "refclose", json!({ "option": if save { "save" } else { "discard" } }));
        if reload {
            let mut other = read(&file);
            line(&mut other, "0", (0.0, 90.0), (5.0, 90.0));
            self::save(&other, &file);
            run(&mut s, "-xref", json!({ "option": "reload", "names": "site" }));
        }
        run(&mut s, "line", json!({ "points": [[0, 60], [10, 60]] }));
        run(&mut s, "line", json!({ "points": [[0, 70], [10, 70]] }));
        run(&mut s, "undo", json!({ "mode": "end" }));
        let whole = s.doc().unwrap().model.len();

        s.undo().unwrap();
        if !save {
            assert_eq!(s.doc().unwrap().model.len(), host, "the whole group in one step (reload: {reload})");
            continue;
        }
        assert_eq!(s.doc().unwrap().model.len(), whole - 2, "both lines drawn after the save, in one step");
        let err = s.undo().unwrap_err().to_string();
        assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
        let d = s.doc().unwrap();
        assert!(d.refedit.is_none() && d.model.len() == whole - 2);
        assert_eq!(d.block("site").unwrap().entities.len(), read(&file).model.len(), "the drawing shows the xref as saved");
        s.redo().unwrap();
        assert_eq!(s.doc().unwrap().model.len(), whole);
    }
}

#[test]
fn discarding_an_xref_edit_removes_new_objects_and_keeps_added_ones() {
    let (mut s, dir, _, insert) = attached("discard-new");
    let file = dir.join("site.dxf");
    let original = std::fs::read(&file).unwrap();
    let host = hx(s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = s.doc().unwrap().model.len();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let drawn = hx(s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap());
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(Handle::parse_hex(&drawn).unwrap()).is_none());
    assert!(d.entity(Handle::parse_hex(&host).unwrap()).is_some());
    assert_eq!(d.model.len(), before);
    assert_eq!(std::fs::read(&file).unwrap(), original, "nothing is written");
}

#[test]
fn an_xref_is_not_renamed_while_it_is_edited_in_place() {
    let rename = |s: &mut Session, name: &str| s.execute("rename", &json!({ "table": "block", "from": name, "to": "Plan" }));
    for (nested, names) in [(None, &["site"][..]), (Some("site|Tree"), &["site", "site|Tree"])] {
        let (mut s, _dir, _, insert) = attached("rename");
        s.execute("refedit", &json!({ "handle": insert, "nested": nested })).unwrap();
        for name in names {
            let err = rename(&mut s, name).unwrap_err().to_string();
            assert!(err.contains("REFCLOSE"), "{name}: {err}");
        }
        s.execute("refclose", &json!({ "save": true })).unwrap();
        rename(&mut s, "site").unwrap();
    }
}

/// While an xref is edited in place, -XREF can't show another file in it, unload it, load it again,
/// bind or detach it: Save wrote what the xref showed then over the file being edited. The edit goes
/// on as it was, and Save writes it.
#[test]
fn an_xref_is_not_changed_while_it_is_edited_in_place() {
    let (mut s, dir, wall, insert) = attached("xref-while-edited");
    let (site_file, other_file) = (dir.join("site.dxf"), dir.join("other.dxf"));
    let mut other = Drawing::new_metric();
    line(&mut other, "0", (1.0, 1.0), (2.0, 2.0));
    save(&other, &other_file);
    s.execute("xattach", &json!({ "path": "other.dxf", "at": [0, 100] })).unwrap();
    let before = [&site_file, &other_file].map(|f| std::fs::read(f).unwrap());

    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("move", &json!({ "handles": [find_line(&s, &working(&r))], "from": [0, 0], "to": [0, 7] })).unwrap();
    for option in ["path", "unload", "reload", "bind", "detach"] {
        let err = s.execute("-xref", &json!({ "option": option, "names": "*", "path": "other.dxf" })).unwrap_err().to_string();
        assert!(err.contains("site") && err.contains("REFCLOSE"), "{option}: {err}");
    }
    assert_eq!([&site_file, &other_file].map(|f| std::fs::read(f).unwrap()), before);
    // Another xref can still be reloaded.
    s.execute("-xref", &json!({ "option": "reload", "names": "other" })).unwrap();

    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = read(&site_file);
    assert_eq!(saved.model.len(), 2);
    assert!(matches!(&saved.entity(wall).unwrap().kind, EntityKind::Line(l) if l.a.y == 7.0), "the moved wall is saved");
    assert_eq!(std::fs::read(&other_file).unwrap(), before[1]);
}

/// The Block Editor doesn't open a block of an xref that is being edited in place.
#[test]
fn a_block_of_an_xref_edited_in_place_does_not_open_in_the_block_editor() {
    let (mut s, _dir, _, insert) = attached("bedit-while-edited");
    s.execute("refedit", &json!({ "handle": insert, "nested": "site|Tree" })).unwrap();
    let err = s.execute("bedit", &json!({ "name": "site|Tree" })).unwrap_err().to_string();
    assert!(err.contains("REFCLOSE"), "{err}");
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    s.execute("bedit", &json!({ "name": "site|Tree" })).unwrap();
}

/// Only the block being edited is refused, not another block of the xref whose name differs by case.
#[test]
fn a_block_that_differs_by_case_from_the_one_edited_in_place_opens_in_the_block_editor() {
    hooks();
    let dir = folder("bedit-case");
    let mut d = Drawing::new_metric();
    for name in ["TAG", "tag"] {
        let mut b = Block::new(name);
        b.entities.push(Entity::new(d.new_handle(), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
        d.blocks.insert(name.into(), Arc::new(b));
    }
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Insert(insert("tag", Vec3::ZERO))));
    save(&d, &dir.join("site.dxf"));

    let (mut s, host) = host_with(&dir, "site.dxf", "site");
    s.execute("refedit", &json!({ "handle": host, "nested": "site|tag" })).unwrap();
    let err = s.execute("bedit", &json!({ "name": "site|tag" })).unwrap_err().to_string();
    assert!(err.contains("REFCLOSE"), "{err}");
    s.execute("bedit", &json!({ "name": "site|TAG" })).unwrap();
}

/// A symbol of the xref keeps its name while the xref is edited in place: Save wrote the new name
/// into the file, also on objects the edit left alone. The host's own symbols can be renamed.
#[test]
fn symbols_of_an_xref_are_not_renamed_while_it_is_edited_in_place() {
    let (mut s, dir, wall, insert) = attached("rename-symbols");
    let file = dir.join("site.dxf");
    let mut d = read(&file);
    let lt = cadcraft_doc::Linetype { name: "Fence".into(), ..d.linetype("Continuous").unwrap().clone() };
    d.linetypes.push(lt);
    let style = cadcraft_doc::TextStyle { name: "Notes".into(), ..d.text_style("Standard").unwrap().clone() };
    d.text_styles.push(style);
    let dim = cadcraft_doc::DimStyle { name: "Plan".into(), ..d.dim_style("Standard").unwrap().clone() };
    d.dim_styles.push(dim);
    save(&d, &file);
    s.execute("-xref", &json!({ "option": "reload", "names": "site" })).unwrap();
    s.execute("layer.new", &json!({ "name": "Host" })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();

    let renames = [
        ("rename", json!({ "table": "layer", "from": "site|Walls", "to": "New" })),
        ("layer.set", json!({ "name": "site|Walls", "newName": "New" })),
        ("rename", json!({ "table": "linetype", "from": "site|Fence", "to": "New" })),
        ("rename", json!({ "table": "style", "from": "site|Notes", "to": "New" })),
        ("style.rename", json!({ "from": "site|Notes", "to": "New" })),
        ("rename", json!({ "table": "dimstyle", "from": "site|Plan", "to": "New" })),
        ("dimstyle.rename", json!({ "from": "site|Plan", "to": "New" })),
        ("rename", json!({ "table": "block", "from": "site|Tree", "to": "New" })),
    ];
    for (id, p) in &renames {
        let err = s.execute(id, p).unwrap_err().to_string();
        assert!(err.contains("REFCLOSE"), "{id} {p}: {err}");
    }
    s.execute("rename", &json!({ "table": "layer", "from": "Host", "to": "Host2" })).unwrap();

    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = read(&file);
    assert!(saved.layer("New").is_none() && saved.entity(wall).unwrap().common.layer == "Walls");
}

/// The symbols of an attached xref keep their names without an edit in place too: the objects of the
/// xref would name the new one, and REFCLOSE Save write it into the file. The xref itself can be
/// renamed, and so can a symbol once it is bound.
#[test]
fn symbols_of_an_attached_xref_are_not_renamed() {
    let (mut s, dir, _, insert) = attached("rename-attached");
    let file = dir.join("site.dxf");
    let mut d = read(&file);
    let lt = cadcraft_doc::Linetype { name: "Fence".into(), ..d.linetype("Continuous").unwrap().clone() };
    d.linetypes.push(lt);
    let style = cadcraft_doc::TextStyle { name: "Notes".into(), ..d.text_style("Standard").unwrap().clone() };
    d.text_styles.push(style);
    let dim = cadcraft_doc::DimStyle { name: "Plan".into(), ..d.dim_style("Standard").unwrap().clone() };
    d.dim_styles.push(dim);
    save(&d, &file);
    s.execute("-xref", &json!({ "option": "reload", "names": "site" })).unwrap();
    let renames = [
        ("rename", json!({ "table": "linetype", "from": "site|Fence", "to": "New" })),
        ("rename", json!({ "table": "linetype", "from": "SITE|fence", "to": "New" })),
        ("rename", json!({ "table": "layer", "from": "site|Walls", "to": "New" })),
        ("layer.set", json!({ "name": "site|Walls", "newName": "New" })),
        ("rename", json!({ "table": "style", "from": "site|Notes", "to": "New" })),
        ("style.rename", json!({ "from": "site|Notes", "to": "New" })),
        ("rename", json!({ "table": "dimstyle", "from": "site|Plan", "to": "New" })),
        ("dimstyle.rename", json!({ "from": "site|Plan", "to": "New" })),
        ("rename", json!({ "table": "block", "from": "site|Tree", "to": "New" })),
    ];
    for (id, p) in &renames {
        let err = s.execute(id, p).unwrap_err().to_string();
        assert!(err.contains("belongs to xref \"site\"") && !err.contains("REFCLOSE"), "{id} {p}: {err}");
    }
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = read(&file);
    assert!(saved.linetype("Fence").is_some() && saved.linetype("New").is_none());

    s.execute("xbind", &json!({ "type": "linetype", "names": ["site|Fence"] })).unwrap();
    s.execute("rename", &json!({ "table": "linetype", "from": "site$0$Fence", "to": "New" })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "site", "to": "Plot" })).unwrap();
}

/// Renaming an xref renames its symbols with it, so they stay its own: what names them follows,
/// they are still not renamed, the file keeps its names, and Detach takes them.
#[test]
fn renaming_an_xref_renames_its_symbols() {
    let (mut s, dir, _, insert) = attached("rename-xref-symbols");
    s.execute("layer.set", &json!({ "name": "site|Walls", "color": 1 })).unwrap();
    s.execute("layer.current", &json!({ "name": "site|Walls" })).unwrap();
    let drawn = hx(s.execute("line", &json!({ "points": [[0, 0], [10, 10]] })).unwrap());
    s.execute("layerstate.save", &json!({ "name": "Plan" })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "site", "to": "Plot" })).unwrap();

    let named_alike = |d: &Drawing, prefix: &str| {
        let layers = d.layers.iter().chain(d.layer_states.iter().flat_map(|st| st.layers.iter())).map(|l| &l.name);
        layers.chain(d.blocks.keys()).filter(|n| n.starts_with(prefix)).count()
    };
    let d = s.doc().unwrap();
    assert_eq!(named_alike(d, "site|"), 0);
    assert!(d.block("Plot|Tree").is_some());
    assert_eq!(d.entity(Handle::parse_hex(&drawn).unwrap()).unwrap().common.layer, "Plot|Walls");
    assert_eq!(d.header.str("CLAYER", "0"), "Plot|Walls");
    let err = s.execute("rename", &json!({ "table": "layer", "from": "Plot|Walls", "to": "New" })).unwrap_err().to_string();
    assert!(err.contains("belongs to xref \"Plot\""), "{err}");

    // A save of the file after an edit writes its own names, before and after a reload.
    for reload in [false, true] {
        if reload {
            s.execute("-xref", &json!({ "option": "reload", "names": "Plot" })).unwrap();
        }
        s.execute("refedit", &json!({ "handle": insert })).unwrap();
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
        let saved = read(&dir.join("site.dxf"));
        assert!(saved.layer("Walls").is_some() && saved.block("Tree").is_some(), "{reload}");
        assert!(saved.layers.iter().all(|l| !l.name.contains('|')), "{reload}");
    }
    let d = s.doc().unwrap();
    assert_eq!((named_alike(d, "site|"), d.layer("Plot|Walls").unwrap().color), (0, cadcraft_color::Color::Index(1)));

    s.execute("-xref", &json!({ "option": "detach", "names": "Plot" })).unwrap();
    assert!(s.doc().unwrap().layers.iter().all(|l| !l.name.contains('|')));
}

#[test]
fn renaming_an_xref_preserves_kept_table_data() {
    use cadcraft_engine::doc::{CellStyle, KeptTable, MText, RawTag, Table, TableCell, TableStyle, TextStyle};

    let (mut s, _, _, _) = attached("rename-xref-kept-table");
    let d = s.doc_mut().unwrap();
    d.text_styles.push(TextStyle { name: "site|Notes".into(), ..TextStyle::default() });
    let style = TableStyle {
        name: "Schedule".into(),
        cell_styles: vec![CellStyle { text_style: "site|Notes".into(), ..CellStyle::default() }],
        ..TableStyle::default()
    };
    d.table_styles.push(style.clone());
    let model = Table {
        col_widths: vec![4.0],
        row_heights: vec![2.0],
        cells: vec![vec![TableCell { text: "Schedule".into(), ..Default::default() }]],
        style: style.name.clone(),
        ..Table::default()
    };
    let mut display = Entity::new(
        Handle(0),
        EntityKind::MText(MText {
            insert: Vec3::ZERO,
            height: 1.0,
            width: 3.0,
            attach: 4,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "Schedule".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    );
    display.common.layer = "site|Walls".into();
    let kept = KeptTable {
        layer: "site|Walls".into(),
        model: model.clone(),
        style: Some(style),
        block: vec![display],
        groups: [
            (90, "22"),
            (91, "1"),
            (92, "1"),
            (171, "1"),
            (170, "4"),
            (102, "{APP"),
            (7, "site|literal"),
            (102, "}"),
            (7, "sItE|Notes"),
            (301, "site|Notes"),
        ]
        .into_iter()
        .map(|(code, value)| RawTag { code, value: value.into() })
        .collect(),
        modern: true,
        rows_in_xdict: false,
    };
    let standard = d.table_styles.by_name("Standard").unwrap().clone();
    let mut add = |kept: KeptTable, layer: &str| {
        let h = d.new_handle();
        let mut table = kept.model.clone();
        table.kept = Some(Arc::new(kept));
        let mut e = Entity::new(h, EntityKind::Table(table));
        e.common.layer = layer.into();
        d.model.push(e);
        h
    };
    let intact = add(kept.clone(), "site|Walls");
    let kept = KeptTable { model: Table { style: standard.name.clone(), ..model }, style: Some(standard), ..kept };
    let display_only = add(KeptTable { layer: "0".into(), ..kept.clone() }, "0");
    let mut groups_only = KeptTable { layer: "0".into(), ..kept.clone() };
    groups_only.block[0].common.layer = "0".into();
    let groups_only = add(groups_only, "0");
    // The table had been moved away from this layer since it was read. Renaming its current
    // layer to the saved name must not let it use that display block again.
    let stale = add(KeptTable { layer: "Plot|Walls".into(), ..kept }, "site|Walls");
    let assert_groups = |d: &Drawing, style| {
        let bytes = cadcraft_io::write(d, "host.dxf").unwrap();
        let tags = craft_dxf::parse_ascii(std::str::from_utf8(&bytes).unwrap()).unwrap();
        let tables = craft_dxf::records(&tags);
        let values = |code| {
            tables
                .iter()
                .filter(|(kind, _)| *kind == "ACAD_TABLE")
                .flat_map(|(_, tags)| tags.iter().filter(move |g| g.code == code).map(|g| g.str()))
                .collect::<Vec<_>>()
        };
        assert_eq!(values(170), ["4"; 3], "the valid tables keep their original alignment");
        assert_eq!(values(7), ["site|literal", style].repeat(3), "the saved cell style follows the rename and application data stays literal");
        assert_eq!(values(301).iter().filter(|s| s.as_str() == "site|Notes").count(), 3, "cell values are literal text");
    };
    assert_groups(d, "sItE|Notes");

    s.execute("rename", &json!({ "table": "block", "from": "site", "to": "Plot" })).unwrap();
    let d = s.doc().unwrap();
    for (h, eligible) in [(intact, true), (display_only, true), (groups_only, true), (stale, false)] {
        let e = d.entity(h).unwrap();
        let EntityKind::Table(t) = &e.kind else { panic!("expected a table") };
        let kept = t.kept_for(&e.common.layer, d.table_styles.by_name(&t.style));
        assert_eq!(kept.is_some(), eligible);
        if let Some(k) = kept {
            if h == intact {
                assert_eq!(k.style.as_ref().unwrap().cell_styles[0].text_style, "Plot|Notes");
            }
            assert_eq!(k.block[0].common.layer, if h == groups_only { "0" } else { "Plot|Walls" });
            assert!(matches!(&k.block[0].kind, EntityKind::MText(m) if m.width == 3.0));
        }
    }
    assert_groups(d, "Plot|Notes");
}

#[test]
fn renaming_an_xref_preserves_imported_annotation_data() {
    use cadcraft_engine::doc::{MLeaderStyle, TextStyle};
    use craft_dxf::Tag;

    let (mut s, _, _, _) = attached("rename-xref-kept-annotations");
    let d = s.doc_mut().unwrap();
    d.text_styles.push(TextStyle { name: "site|Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "site|Callout".into(), text_style: "site|Notes".into(), ..MLeaderStyle::default() });
    for value in ["Keep extents", "Edit extents"] {
        s.execute("mtext", &json!({ "at": [0, 0], "text": value, "style": "site|Notes" })).unwrap();
    }
    let text = hx(s.execute("text", &json!({ "at": [0, 0], "text": "Aligned", "justify": "Align", "style": "site|Notes" })).unwrap());
    let leader = hx(s.execute("mleader", &json!({ "points": [[0, 0], [10, 10]], "text": "Callout" })).unwrap());
    let d = s.doc_mut().unwrap();
    d.model.modify(Handle::parse_hex(&text).unwrap(), |e| {
        let EntityKind::Text(t) = &mut e.kind else { panic!("expected text") };
        t.align_pt = Some(Vec3::new(12.0, 0.0, 0.0));
    });
    d.model.modify(Handle::parse_hex(&leader).unwrap(), |e| {
        let EntityKind::MLeader(m) = &mut e.kind else { panic!("expected a multileader") };
        m.style = "site|Callout".into();
        m.text.as_mut().unwrap().style = "site|Notes".into();
    });
    let save_tags = |d: &Drawing| {
        let opts = cadcraft_io::SaveOptions { version: Some(Version::R2018), binary: false };
        craft_dxf::parse_ascii(&String::from_utf8(cadcraft_io::write_with(d, "host.dxf", &opts).unwrap()).unwrap()).unwrap()
    };
    // Give the imported file measurements and a multileader attachment absent from its model.
    let tags = save_tags(d);
    let starts: Vec<_> = tags.iter().enumerate().filter_map(|(i, t)| (t.code == 0).then_some(i)).chain([tags.len()]).collect();
    let mut source = Vec::new();
    for range in starts.windows(2) {
        let start = source.len();
        source.extend_from_slice(&tags[range[0]..range[1]]);
        let record = &mut source[start..];
        match record[0].str().as_str() {
            "MTEXT" => source.extend([Tag::f(46, 13.0), Tag::f(42, 16.0)]),
            "TEXT" => {
                *record.iter_mut().find(|t| t.code == 40).unwrap() = Tag::f(40, 9.0);
            }
            "MULTILEADER" => {
                for t in record.iter_mut().filter(|t| t.code == 174) {
                    *t = Tag::i(174, 6);
                }
            }
            _ => {}
        }
    }
    *s.doc_mut().unwrap() = cadcraft_io::read_dxf(craft_dxf::write_ascii(&source).as_bytes()).unwrap();
    let d = s.doc_mut().unwrap();
    let edited = d.model.iter().find(|e| matches!(&e.kind, EntityKind::MText(t) if t.contents == "Edit extents")).unwrap().handle;
    d.model.modify(edited, |e| {
        let EntityKind::MText(t) = &mut e.kind else { panic!("expected multiline text") };
        t.width += 10.0;
    });
    let check = |d: &Drawing, style: &str| {
        let tags = save_tags(d);
        let records = craft_dxf::records(&tags);
        let values = |record: &[Tag], code| record.iter().filter(|t| t.code == code).map(Tag::str).collect::<Vec<_>>();
        let numbers = |record: &[Tag], code| record.iter().filter(|t| t.code == code).map(Tag::f64).collect::<Vec<_>>();
        let mtext: Vec<_> = records.iter().filter(|(kind, _)| *kind == "MTEXT").collect();
        assert_eq!(mtext.len(), 2);
        for (_, record) in mtext {
            assert_eq!(values(record, 7), [style]);
            let keep = values(record, 1) == ["Keep extents"];
            assert_eq!(numbers(record, 46), if keep { &[13.0][..] } else { &[][..] });
            assert_eq!(numbers(record, 42), if keep { &[16.0][..] } else { &[][..] });
        }
        let (_, text) = records.iter().find(|(kind, _)| *kind == "TEXT").unwrap();
        assert_eq!(values(text, 7), [style]);
        assert_eq!(numbers(text, 40), [9.0], "the imported aligned height still applies");
        let (_, leader) = records.iter().find(|(kind, _)| *kind == "MULTILEADER").unwrap();
        let attachments = values(leader, 174);
        assert!(!attachments.is_empty() && attachments.iter().all(|v| v == "6"), "the multileader keeps its imported groups: {attachments:?}");
    };
    check(d, "site|Notes");
    for (from, to) in [("site", "Plot"), ("Plot", "PLOT")] {
        s.execute("rename", &json!({ "table": "block", "from": from, "to": to })).unwrap();
        check(s.doc().unwrap(), &format!("{to}|Notes"));
    }
}

#[test]
fn renaming_an_xref_updates_layer_names_in_xdata() {
    use cadcraft_engine::doc::{RawTag, foreign::ForeignExtra};

    let (mut s, _, _, _) = attached("rename-xref-xdata");
    let h = hx(s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap());
    let groups = json!([[1003, "site|Walls"], [1000, "site|Walls"], [1003, "0"]]);
    s.execute("properties.set", &json!({ "handles": [h], "xdata": { "APP": groups } })).unwrap();
    let d = s.doc_mut().unwrap();
    let mut block = Block::new("Host");
    let mut line = d.entity(Handle::parse_hex(&h).unwrap()).unwrap().as_ref().clone();
    line.handle = d.new_handle();
    block.entities.push(line);
    d.blocks.insert("Host".into(), Arc::new(block));
    let key = ("LAYER".to_string(), "0".to_string());
    Arc::make_mut(&mut d.foreign).records.insert(
        key.clone(),
        ForeignExtra {
            xdata: [(1001, "APP"), (1003, "site|Walls"), (1000, "site|Walls"), (1003, "0")]
                .into_iter()
                .map(|(code, value)| RawTag { code, value: value.into() })
                .collect(),
            ..ForeignExtra::default()
        },
    );

    s.execute("rename", &json!({ "table": "block", "from": "site", "to": "Plot" })).unwrap();
    let d = s.doc().unwrap();
    let line = d.entity(Handle::parse_hex(&h).unwrap()).unwrap();
    assert_eq!(line.common.layer, "0");
    let check = |xdata: &[RawTag]| {
        let groups: Vec<_> = xdata.iter().map(|g| (g.code, g.value.as_str())).collect();
        assert_eq!(groups, [(1001, "APP"), (1003, "Plot|Walls"), (1000, "site|Walls"), (1003, "0")]);
    };
    check(&line.common.xdata);
    check(&d.block("Host").unwrap().entities.iter().next().unwrap().common.xdata);
    check(&d.foreign.records[&key].xdata);
}

/// An xref is not renamed during any REFEDIT, which keeps objects under the old names, nor when one
/// of its symbols' new names is taken. A refused rename changes nothing.
#[test]
fn an_xref_rename_that_cannot_move_its_symbols_is_refused() {
    let (mut s, dir, _, _) = attached("rename-xref-refused");
    let mut other = Drawing::new_metric();
    line(&mut other, "0", (1.0, 1.0), (2.0, 2.0));
    save(&other, &dir.join("other.dxf"));
    let second = hx(s.execute("xattach", &json!({ "path": "other.dxf", "at": [0, 100] })).unwrap());
    let rename = |s: &mut Session| s.execute("rename", &json!({ "table": "block", "from": "site", "to": "Plot" }));

    s.execute("refedit", &json!({ "handle": second })).unwrap();
    let err = rename(&mut s).unwrap_err().to_string();
    assert!(err.contains("REFCLOSE"), "{err}");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();

    s.doc_mut().unwrap().layers.push(Layer { name: "Plot|Walls".into(), ..Layer::default() });
    let err = rename(&mut s).unwrap_err().to_string();
    assert!(err.contains("Plot|Walls") && err.contains("already exists"), "{err}");
    let d = s.doc().unwrap();
    assert!(d.block("site").is_some() && d.layer("site|Walls").is_some() && d.block("site|Tree").is_some());
}

/// While a block of an xref is edited in place, the xref itself is not redefined as a block of the
/// drawing, by BLOCK, by INSERT of a file or by LISP.
#[test]
fn an_xref_is_not_redefined_while_a_block_of_it_is_edited_in_place() {
    let (mut s, dir, _, insert) = attached("redefine-xref");
    let other = dir.join("other.dxf");
    save(&read(&dir.join("site.dxf")), &other);
    s.execute("refedit", &json!({ "handle": insert, "nested": "site|Tree" })).unwrap();
    let circle = hx(s.execute("circle", &json!({ "center": [105, 0], "radius": 3 })).unwrap());
    for (id, p) in [
        ("block", json!({ "name": "site", "base": [0, 0], "handles": [circle] })),
        ("insert", json!({ "name": "site", "file": other.to_str().unwrap(), "at": [0, 0] })),
    ] {
        let err = s.execute(id, &p).unwrap_err().to_string();
        assert!(err.contains("REFCLOSE"), "{id}: {err}");
    }
    s.lisp_eval(
        r#"(entmake '((0 . "BLOCK") (2 . "site") (70 . 0) (10 0.0 0.0 0.0))) (entmake '((0 . "LINE") (10 0.0 0.0 0.0) (11 1.0 1.0 0.0))) (entmake '((0 . "ENDBLK")))"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();
    assert!(s.doc().unwrap().block("site").unwrap().xref_path.is_some(), "still the xref");
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(read(&dir.join("site.dxf")).block("Tree").unwrap().entities.len(), 2);
}

/// Whatever changed what the xref shows during the edit, Save doesn't write it over the file: it is
/// refused and the edit stays open. A change to the edited block itself, such as another order of
/// its objects (BATTMAN), is saved.
#[test]
fn an_xref_that_shows_something_else_is_not_written_over_its_file() {
    for (case, nested) in
        [("unloaded", None), ("unloaded", Some("site|Tree")), ("other", None), ("other", Some("site|Tree")), ("bound", None), ("reordered", None)]
    {
        let (mut s, dir, wall, insert) = attached("xref-shows-other");
        let file = dir.join("site.dxf");
        let before = std::fs::read(&file).unwrap();
        let original: Vec<Handle> = read(&file).model.iter().map(|e| e.handle).collect();
        s.execute("refedit", &json!({ "handle": insert, "nested": nested })).unwrap();
        s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
        let d = s.doc_mut().unwrap();
        let new = d.new_handle();
        let edited = |d: &mut Drawing, f: &dyn Fn(&mut Block)| f(Arc::make_mut(d.blocks.get_mut(nested.unwrap_or("site")).unwrap()));
        match case {
            "unloaded" => {
                edited(d, &|b| b.entities = Default::default());
                Arc::make_mut(d.blocks.get_mut("site").unwrap()).xref_status = cadcraft_doc::XrefStatus::Unloaded;
            }
            "bound" => edited(d, &|b| b.xref_path = None),
            "other" => edited(d, &|b| {
                b.entities = Default::default();
                b.entities.push(Entity::new(new, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 9.0 })));
            }),
            _ => edited(d, &|b| {
                let mut objects: Vec<Entity> = b.entities.iter().map(|e| (**e).clone()).collect();
                objects.reverse();
                b.entities = Default::default();
                objects.into_iter().for_each(|e| b.entities.push(e));
            }),
        }
        let saved = s.execute("refclose", &json!({ "option": "save" }));
        if case == "reordered" {
            saved.unwrap();
            let d = read(&file);
            assert!(d.model.len() == 3 && d.entity(wall).is_some());
            // The reordered objects are saved in their new order, then the new line; none moved.
            let handles: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
            assert_eq!(handles[..2], [original[1], original[0]], "saved in the order of the edited block");
            let ends = |h: Handle| match &d.entity(h).unwrap().kind {
                EntityKind::Line(l) => (l.a, l.b),
                other => panic!("not a line: {other:?}"),
            };
            assert_eq!(ends(wall), (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)));
            assert_eq!(ends(handles[2]), (Vec3::new(0.0, 20.0, 0.0), Vec3::new(10.0, 20.0, 0.0)));
            continue;
        }
        let err = saved.unwrap_err().to_string();
        assert!(err.contains("site.dxf") && err.contains("not overwritten"), "{case} {nested:?}: {err}");
        assert!(s.doc().unwrap().refedit.is_some(), "the edit stays open");
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
}

/// Direct `Session::undo` while a LISP routine that started before REFEDIT, saved the xref via
/// REFCLOSE Save, and paused inside a command must refuse at the barrier before aborting the
/// routine and folding its history back to before REFEDIT.
#[test]
fn undo_while_lisp_routine_paused_after_refclose_save_refuses_without_aborting_routine() {
    let (mut s, dir, _, insert) = attached("undo-lisp-refclose");
    let file = dir.join("site.dxf");
    s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    s.lisp_eval(
        r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" "") (command "REFCLOSE" "Save") (command "COPY" "L" "" pause)"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();
    assert!(s.running.is_some(), "COPY waits inside the paused LISP routine: {}", s.prompt_text());
    assert!(s.lisp_running(), "routine stays active while paused");
    assert_eq!(read(&file).model.len(), 3, "REFCLOSE Save wrote the xref");

    let err = s.undo().unwrap_err().to_string();
    assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    assert!(s.running.is_some(), "refused undo must leave COPY waiting");
    assert!(s.lisp_running(), "refused undo must not abort the paused LISP routine");
    assert_eq!(s.doc().unwrap().block("site").unwrap().entities.len(), 3, "saved xref edit stays intact");
}

/// CodeRabbit Major #1: cancelling a paused pre-REFEDIT LISP routine that already ran REFCLOSE
/// Save via `Session::redo` must keep the REFCLOSE Save barrier on the drawing's undo stack so a
/// later `Session::undo` cannot roll back past the saved xref.
#[test]
fn redo_then_undo_after_lisp_refclose_save_keeps_barrier() {
    let (mut s, dir, _, insert) = attached("redo-undo-lisp-refclose");
    let file = dir.join("site.dxf");
    s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    s.lisp_eval(
        r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" "") (command "REFCLOSE" "Save") (command "COPY" "L" "" pause)"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();
    assert!(s.running.is_some() && s.lisp_running(), "{}", s.prompt_text());
    assert_eq!(read(&file).model.len(), 3, "REFCLOSE Save wrote the xref");

    assert!(s.redo().unwrap().is_none(), "no redo entry exists after REFCLOSE Save");
    assert!(s.running.is_none() && !s.lisp_running(), "redo cancelled the paused routine");

    let err = s.undo().unwrap_err().to_string();
    assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "undo must not reopen the saved REFEDIT");
    assert_eq!(d.block("site").unwrap().entities.len(), 3, "saved xref edit stays intact");
}

/// CodeRabbit Major #2: when `Session::undo` cancels a paused pre-REFEDIT LISP routine whose
/// `*error*` handler runs `REFCLOSE Save`, `lisp_end` must preserve the barrier snapshot so the
/// undo call hits the barrier instead of rolling back past the saved xref.
#[test]
fn undo_when_lisp_error_handler_runs_refclose_save_keeps_barrier() {
    let (mut s, dir, _, insert) = attached("undo-lisp-error-refclose");
    let file = dir.join("site.dxf");
    s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    s.lisp_eval(r#"(defun *error* (msg) (command "REFCLOSE" "Save"))"#, false, true, Vec::new()).unwrap();
    s.lisp_eval(r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" pause)"#, false, false, Vec::new()).unwrap();
    assert!(s.running.is_some() && s.lisp_running(), "{}", s.prompt_text());
    assert!(s.doc().unwrap().refedit.is_some(), "REFEDIT is active before undo");

    let err = s.undo().unwrap_err().to_string();
    assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    assert_eq!(read(&file).model.len(), 3, "*error* saved the xref");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "undo must not reopen the saved REFEDIT");
    assert_eq!(d.block("site").unwrap().entities.len(), 3, "saved xref edit stays intact");
}

/// Under UNDO Control One, a later command inside the same LISP routine evicts the REFCLOSE Save
/// snapshot from `steps.undo`. Both the cancel precheck (`lisp_cancel_undo_barrier`) and
/// `lisp_end` must still keep that barrier so UNDO cannot roll back past the saved xref.
#[test]
fn undo_control_one_keeps_lisp_refclose_save_barrier_after_later_edit() {
    let (mut s, dir, _, insert) = attached("undo-ctl-one-lisp-refclose");
    let file = dir.join("site.dxf");
    s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    s.execute("undo", &json!({ "mode": "control", "control": "one" })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    s.lisp_eval(
        r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" "") (command "REFCLOSE" "Save") (command "LINE" "0,60" "10,60" "") (command "COPY" "L" "" pause)"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();
    assert!(s.running.is_some() && s.lisp_running(), "{}", s.prompt_text());
    assert_eq!(read(&file).model.len(), 3, "REFCLOSE Save wrote the xref");

    // Precheck before cancelling the paused routine must refuse at the evicted barrier.
    let err = s.undo().unwrap_err().to_string();
    assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    assert!(s.running.is_some() && s.lisp_running(), "refused undo must keep the paused routine alive");

    // After cancelling the paused routine, `lisp_end` must keep the evicted barrier on `st.undo`.
    assert!(s.redo().unwrap().is_none(), "no redo entry exists after REFCLOSE Save");
    assert!(s.running.is_none() && !s.lisp_running());

    let err = s.undo().unwrap_err().to_string();
    assert!(err.contains("saved to") && err.contains("site.dxf"), "{err}");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "undo must not reopen the saved REFEDIT");
    assert_eq!(d.block("site").unwrap().entities.len(), 3, "saved xref edit stays intact");
}

/// Under UNDO Control One, an edit after REFCLOSE Save inside a LISP routine evicts the save
/// snapshot into `steps.barrier`. U inside the routine must undo that edit and then refuse at the
/// evicted barrier instead of rolling back past the saved xref.
#[test]
fn u_inside_lisp_routine_after_control_one_refclose_save_stops_at_evicted_barrier() {
    let (mut s, dir, _, insert) = attached("u-ctl-one-lisp-refclose");
    let file = dir.join("site.dxf");
    let host_line = s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    let host = Handle::parse_hex(host_line["handles"][0].as_str().unwrap()).unwrap();
    s.execute("undo", &json!({ "mode": "control", "control": "one" })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    let host_before = s.doc().unwrap().model.len();
    s.lisp_eval(
        r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" "") (command "REFCLOSE" "Save") (command "LINE" "0,60" "10,60" "") (command "U") (command "U")"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();
    assert!(!s.lisp_running(), "the routine finished: {}", s.prompt_text());
    assert_eq!(read(&file).model.len(), 3, "REFCLOSE Save wrote the xref");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "U must not reopen the saved REFEDIT");
    assert_eq!(d.block("site").unwrap().entities.len(), 3, "U must stop at the saved xref edit");
    assert_eq!(d.model.len(), host_before, "the first U removed the post-save host LINE");
    assert!(!d.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.y - 60.0).abs() < 1e-9)), "the post-save host LINE is gone");
    let EntityKind::Line(kept) = &d.entity(host).expect("the pre-REFEDIT host LINE remains").kind else { panic!("expected the host LINE") };
    assert!((kept.a.y - 50.0).abs() < 1e-9, "the pre-REFEDIT host LINE remains");
}

/// A second REFCLOSE Save under UNDO Control One also keeps its barrier when the following edit
/// evicts it: two U commands inside the routine undo the edit and then stop at the saved xref.
#[test]
fn u_inside_lisp_routine_after_two_control_one_refclose_saves_stops_at_evicted_barrier() {
    let (mut s, dir, _, insert) = attached("u-ctl-one-two-lisp-refcloses");
    let file = dir.join("site.dxf");
    let host_line = s.execute("line", &json!({ "points": [[0, 50], [10, 50]] })).unwrap();
    let host = Handle::parse_hex(host_line["handles"][0].as_str().unwrap()).unwrap();
    s.execute("undo", &json!({ "mode": "control", "control": "one" })).unwrap();
    let ins_h = Handle::parse_hex(&insert).unwrap();
    s.set_selection(vec![ins_h]);
    let host_before = s.doc().unwrap().model.len();
    let code = format!(
        r#"(command "REFEDIT" "OK") (command "LINE" "100,20" "110,20" "") (command "REFCLOSE" "Save") (sssetfirst nil (ssadd (handent "{insert}"))) (command "REFEDIT" "OK") (command "LINE" "120,30" "130,30" "") (command "REFCLOSE" "Save") (command "LINE" "0,60" "10,60" "") (command "U") (command "U")"#
    );
    s.lisp_eval(&code, false, false, Vec::new()).unwrap();
    assert!(!s.lisp_running(), "the routine finished: {}", s.prompt_text());
    assert_eq!(read(&file).model.len(), 4, "both REFCLOSE Saves wrote the xref");
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none(), "U must not reopen the saved REFEDIT");
    assert_eq!(d.block("site").unwrap().entities.len(), 4, "U must stop at the last saved xref edit");
    assert_eq!(d.model.len(), host_before, "the first U removed the post-save host LINE");
    assert!(!d.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if (l.a.y - 60.0).abs() < 1e-9)), "the post-save host LINE is gone");
    let EntityKind::Line(kept) = &d.entity(host).expect("the pre-REFEDIT host LINE remains").kind else { panic!("expected the host LINE") };
    assert!((kept.a.y - 50.0).abs() < 1e-9, "the pre-REFEDIT host LINE remains");
}

/// The linetypes the dimensions and multilines of `es` name inside themselves.
fn linetypes_named_inside<'a>(es: impl Iterator<Item = &'a Entity>) -> Vec<String> {
    es.flat_map(|e| match &e.kind {
        EntityKind::Dimension(d) => d.overrides.values().filter_map(|v| v.as_str().map(String::from)).collect(),
        EntityKind::MLine(m) => m.def.elements.iter().map(|e| e.linetype.clone()).collect(),
        _ => Vec::new(),
    })
    .collect()
}

/// The linetypes an xref's objects and dimension styles name inside themselves are the xref's own:
/// renaming the host's linetype of that name leaves them, so a save keeps what the file had, and
/// a bind gives them the bound name.
#[test]
fn linetypes_named_inside_xref_objects_are_the_xrefs() {
    hooks();
    let dir = folder("inner-linetypes");
    let mut x = Session::new();
    x.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
    x.execute("mlstyle", &json!({ "name": "WALL", "elements": [{ "offset": 0, "linetype": "DASHED" }] })).unwrap();
    x.execute("mline", &json!({ "points": [[0, 0], [50, 0]], "style": "WALL" })).unwrap();
    let dim = x.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] })).unwrap()["handle"].clone();
    x.execute("dimoverride", &json!({ "handles": [dim], "DIMLTYPE": "DASHED" })).unwrap();
    x.doc_mut().unwrap().dim_styles[0].ext_linetype1 = "DASHED".into();
    let file = dir.join("site.dxf");
    save(x.doc().unwrap(), &file);
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
    let insert = s.execute("xattach", &json!({ "path": "site.dxf", "at": [100, 0] })).unwrap()["handle"].clone();

    s.execute("rename", &json!({ "table": "linetype", "from": "DASHED", "to": "TIRETS" })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&file);
    assert_eq!(linetypes_named_inside(back.model.iter().map(|e| &**e)), ["DASHED"; 2], "the file keeps its own names");
    assert!(back.linetype("TIRETS").is_none());

    s.execute("-xref", &json!({ "option": "bind", "names": "site" })).unwrap();
    let d = s.doc().unwrap();
    let inside = linetypes_named_inside(d.block("site").unwrap().entities.iter().map(|e| &**e));
    let styles = d.dim_styles.iter().map(|t| t.ext_linetype1.clone()).filter(|l| l.contains("DASHED"));
    let names: Vec<String> = inside.into_iter().chain(styles).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    for n in names {
        assert!(n != "DASHED" && d.linetype(&n).is_some(), "\"{n}\" is a linetype the bind brought");
    }
}

/// A multiline and a layer naming a linetype their file doesn't define (another program's DXF can)
/// don't stop XBIND or XREF Bind. The bound ones are Continuous, as they were drawn: neither a
/// linetype of the host nor one of another xref attached under the same name changes them.
#[test]
fn a_linetype_the_xrefs_file_lacks_is_bound_as_continuous() {
    hooks();
    let dir = folder("bind-undefined-linetype");
    let mut x = Session::new();
    x.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
    x.execute("layer.new", &json!({ "name": "Fence" })).unwrap();
    x.execute("layer.set", &json!({ "name": "Fence", "linetype": "DASHED" })).unwrap();
    x.execute("mlstyle", &json!({ "name": "WALL", "elements": [{ "offset": 0, "linetype": "DASHED" }] })).unwrap();
    x.execute("mline", &json!({ "points": [[0, 0], [50, 0]], "style": "WALL" })).unwrap();
    let mline = x.doc().unwrap().model.iter().last().unwrap().handle.hex();
    x.execute("-block", &json!({ "name": "WALL", "base": [0, 0], "handles": [mline] })).unwrap();
    // The table record (group 2) goes by another name; what names DASHED (group 6) keeps naming it.
    let file = dir.join("site.dxf");
    let dxf = String::from_utf8(cadcraft_io::write(x.doc().unwrap(), &file).unwrap()).unwrap().replace("\r\n", "\n");
    std::fs::write(&file, dxf.replace("  2\nDASHED\n", "  2\nOTHER\n")).unwrap();
    // Another drawing of the same name, which has the linetype.
    std::fs::create_dir_all(dir.join("other")).unwrap();
    std::fs::write(dir.join("other/site.dxf"), &dxf).unwrap();
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);

    for option in ["xbind", "bind", "insert"] {
        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        let d = s.doc().unwrap();
        let inside = linetypes_named_inside(d.block("site|WALL").unwrap().entities.iter().map(|e| &**e));
        assert_eq!(inside, ["site|DASHED"], "{option}: what the xref shows");
        assert!(d.linetype("site|DASHED").is_none() && d.layer("site|Fence").unwrap().linetype == "site|DASHED", "{option}");
        if option == "xbind" {
            s.execute("xbind", &json!({ "type": "block", "names": ["site|WALL"] })).unwrap();
            s.execute("xbind", &json!({ "type": "layer", "names": ["site|Fence"] })).unwrap();
            s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        } else {
            s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": option == "insert" })).unwrap();
            // The bound block is called "site" too; the name is needed for the other drawing.
            s.execute("rename", &json!({ "table": "block", "from": "site", "to": "bound" })).unwrap();
        }
        s.execute("xattach", &json!({ "path": "other/site.dxf", "at": [0, 0] })).unwrap();
        let d = s.doc().unwrap();
        assert!(d.linetype("site|DASHED").is_some(), "{option}: the other drawing has it");
        let block = d.blocks.values().find(|b| b.name.contains("WALL") && !b.name.contains('|')).expect("the bound block");
        assert_eq!(linetypes_named_inside(block.entities.iter().map(|e| &**e)), ["Continuous"], "{option}");
        let layer = d.layers.iter().find(|l| l.name.contains("Fence") && !l.name.contains('|')).expect("the bound layer");
        assert_eq!(layer.linetype, "Continuous", "{option}");
    }
}

/// Bind applies the missing-linetype fallback to transferred records and their saved copies.
#[test]
fn bind_preserves_undefined_linetype_references_in_host_settings() {
    hooks();
    let dir = folder("bind-host-linetype");
    let (mut xref, _) = site();
    let missing = "site|Fence";
    xref.layer_mut("Walls").unwrap().linetype = "Fence".into();
    let style = cadcraft_doc::DimStyle { name: "Plan".into(), ..xref.dim_style("Standard").unwrap().clone() };
    xref.dim_styles.push(style.clone());
    std::fs::create_dir(dir.join("missing")).unwrap();
    save(&xref, &dir.join("missing/site.dxf"));
    let linetype = cadcraft_doc::Linetype { name: "Fence".into(), ..xref.linetype("Continuous").unwrap().clone() };
    xref.linetypes.push(linetype);
    save(&xref, &dir.join("site.dxf"));
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);

    for insert in [false, true] {
        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        s.execute("layer.new", &json!({ "name": "Walls", "linetype": missing })).unwrap();
        s.doc_mut().unwrap().dim_styles.push(cadcraft_doc::DimStyle { dim_linetype: missing.into(), ..style.clone() });
        s.execute("layerstate.save", &json!({ "name": "Plan" })).unwrap();
        s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        s.execute("xattach", &json!({ "path": "missing/site.dxf", "at": [0, 0] })).unwrap();
        let d = s.doc_mut().unwrap();
        assert!(d.linetype(missing).is_none());
        assert_eq!(d.layer("site|Walls").unwrap().linetype, missing);
        // Model the unresolved linetype of an imported style directly because DXF stores a handle.
        d.dim_styles.by_name_mut("site|Plan").unwrap().dim_linetype = missing.into();
        s.execute("point", &json!({ "at": [5, 5] })).unwrap();
        let point = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("layiso", &json!({ "handles": [point] })).unwrap();
        s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();

        let d = s.doc().unwrap();
        assert_eq!(d.layer("Walls").unwrap().linetype, missing);
        assert_eq!(d.dim_style("Plan").unwrap().dim_linetype, missing);
        for key in ["CADCRAFT_LAYERP", "CADCRAFT_LAYISO"] {
            let layers: Vec<Layer> = serde_json::from_str(&d.header.str(key, "")).unwrap();
            assert_eq!(layers.iter().find(|l| l.name == "Walls").unwrap().linetype, missing);
            if !insert {
                assert_eq!(layers.iter().find(|l| l.name == "site$0$Walls").unwrap().linetype, "Continuous");
            }
        }
        if !insert {
            assert_eq!(d.layer("site$0$Walls").unwrap().linetype, "Continuous");
            assert_eq!(d.dim_style("site$0$Plan").unwrap().dim_linetype, "Continuous");
        }
        // Restoring keeps a layer's linetype when the drawing lacks the saved one, so the saved
        // state is read directly: bind left it as it was.
        let state = d.layer_states.iter().find(|st| st.name == "Plan").unwrap();
        assert_eq!(state.layers.iter().find(|l| l.name == "Walls").unwrap().linetype, missing);
    }
}

/// A dimension style saved from an xref's dimension during REFEDIT goes into the xref's file with
/// its linetypes: the file's own under their own names, and the host's brought along.
#[test]
fn a_style_saved_during_refedit_keeps_its_linetypes_in_the_xref() {
    hooks();
    let dir = folder("saveas-linetypes");
    let mut x = Session::new();
    x.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
    x.doc_mut().unwrap().dim_styles.iter_mut().for_each(|t| t.dim_linetype = "DASHED".into());
    x.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] })).unwrap();
    let file = dir.join("site.dxf");
    save(x.doc().unwrap(), &file);
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    s.execute("linetype", &json!({ "load": "HIDDEN" })).unwrap();
    let insert = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let copy = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    s.execute("dimoverride", &json!({ "handles": [copy.hex()], "DIMLTEX1": "HIDDEN" })).unwrap();
    s.execute("dimstyle.saveas", &json!({ "handles": [copy.hex()], "name": "NEW" })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&file);
    let new = back.dim_style("NEW").expect("the new style is in the file");
    assert_eq!([&new.dim_linetype, &new.ext_linetype1], ["DASHED", "HIDDEN"]);
    assert!(back.linetype("HIDDEN").is_some(), "the host's linetype came along");
}

/// A style saved during REFEDIT that names a linetype of this drawing which the xref's file defines
/// with other dashes is written too, and the file keeps its own linetype of that name.
#[test]
fn a_style_naming_a_linetype_the_file_defines_differently_is_saved() {
    hooks();
    let dir = folder("saveas-linetype-clash");
    let mut x = Session::new();
    x.doc_mut().unwrap().linetypes.push(cadcraft_engine::doc::Linetype::simple("HIDDEN", "its own", &[0.3, -0.7]));
    x.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] })).unwrap();
    let file = dir.join("site.dxf");
    save(x.doc().unwrap(), &file);
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    s.execute("linetype", &json!({ "load": "HIDDEN" })).unwrap();
    let insert = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let copy = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    s.execute("dimoverride", &json!({ "handles": [copy.hex()], "DIMLTEX1": "HIDDEN" })).unwrap();
    s.execute("dimstyle.saveas", &json!({ "handles": [copy.hex()], "name": "NEW" })).unwrap();
    let kept = read(&file).linetype("HIDDEN").expect("the file's own linetype").pattern.clone();
    assert_ne!(s.doc().unwrap().linetype("HIDDEN").expect("the host's linetype").pattern, kept, "the two differ");
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&file);
    assert_eq!(back.linetype("HIDDEN").expect("still in the file").pattern, kept, "the file keeps its own dashes");
    assert_eq!(back.dim_style("NEW").expect("the new style is in the file").ext_linetype1, "HIDDEN");
    assert!(s.doc().unwrap().refedit.is_none(), "the edit is closed");
}

/// A drawing file `name` with a square outline, its associative hatch and a line apart from them.
fn hatched_file(dir: &Path, name: &str) -> PathBuf {
    let mut src = Session::new();
    // So the handles in the file are not those the host gives the same objects.
    for _ in 0..7 {
        let h = hx(src.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
        src.execute("erase", &json!({ "handles": [h] })).unwrap();
    }
    let outline = hx(src.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap());
    src.execute("hatch", &json!({ "handles": [outline], "pattern": "SOLID", "associative": true })).unwrap();
    src.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap();
    let file = dir.join(name);
    src.execute("saveas", &json!({ "path": file.to_string_lossy() })).unwrap();
    file
}

/// Each hatch of `d`'s model: whether it is associative, its lowest Y, and that of its boundary objects.
fn hatches(d: &Drawing) -> Vec<(bool, f64, Vec<f64>)> {
    let low = |e: &Entity| cadcraft_engine::doc::extent_bounds(d, e).min.y;
    let one = |e: &Arc<Entity>| match &e.kind {
        EntityKind::Hatch(h) => {
            let sources = h.loops.iter().flat_map(|l| &l.sources).map(|s| low(d.entity(*s).expect("a boundary object of the file"))).collect();
            Some((h.associative, low(e), sources))
        }
        _ => None,
    };
    d.model.iter().filter_map(one).collect()
}

/// Review of #5117: a hatch of the xref keeps its link to its boundary in the file, whether the
/// edit leaves both alone or moves the boundary.
#[test]
fn a_hatch_of_the_xref_stays_tied_to_its_boundary_in_the_file() {
    hooks();
    let dir = folder("hatch-kept");
    let file = hatched_file(&dir, "fill.dxf");
    assert_eq!(hatches(&read(&file)), [(true, 0.0, vec![0.0])]);
    let (mut s, insert) = host_with(&dir, "fill.dxf", "fill");
    let blk = s.doc().unwrap().block("fill").unwrap();
    let apart = blk.entities.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle.hex();
    let r = s.execute("refedit", &json!({ "handle": insert, "objects": [apart] })).unwrap();
    s.execute("move", &json!({ "handles": working(&r), "delta": [0, 5] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(hatches(&read(&file)), [(true, 0.0, vec![0.0])], "the edit left the hatch alone");

    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let d = s.doc().unwrap();
    let outline =
        working(&r).into_iter().find(|h| matches!(d.entity(Handle::parse_hex(h).unwrap()).unwrap().kind, EntityKind::LwPolyline(_))).unwrap();
    s.execute("move", &json!({ "handles": [outline], "delta": [0, 5] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(hatches(&read(&file)), [(true, 5.0, vec![5.0])], "the hatch follows its boundary");
}

/// Review of #5117: a hatch drawn during the edit names its boundary by the handle it has in the
/// file, not by the one it has in the host.
#[test]
fn a_hatch_drawn_in_an_xref_edit_is_tied_to_its_boundary_in_the_file() {
    hooks();
    let dir = folder("hatch-drawn");
    let file = hatched_file(&dir, "fill.dxf");
    let (mut s, insert) = host_with(&dir, "fill.dxf", "fill");
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let outline = hx(s.execute("rectang", &json!({ "p1": [100, 40], "p2": [110, 50] })).unwrap());
    s.execute("hatch", &json!({ "handles": [outline], "pattern": "SOLID", "associative": true })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(hatches(&read(&file)), [(true, 0.0, vec![0.0]), (true, 40.0, vec![40.0])]);
}

/// Review of #5117: a dimension drawn during the edit on an object of the host alone is written
/// without its associations, and the save says so.
#[test]
fn a_dimension_on_the_host_drawn_in_an_xref_edit_is_reported() {
    let (mut s, _dir, _, insert) = attached("assoc-host");
    s.execute("line", &json!({ "points": [[200, 0], [210, 0]] })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [200, 0], "p2": [210, 0], "at": [205, 5] })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(out["notSaved"]["dimension associations"], 1, "{out}");
}

/// A drawing file `x.dxf` whose hatch was made without the block parts on its layer "Hidden", and
/// a line apart from it. `nested`: the hatch and its boundary are in the block SUB.
fn file_with_a_hidden_layer(dir: &Path, nested: bool) -> PathBuf {
    let mut x = Session::new();
    let outer = hx(x.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let inner = hx(x.execute("rectang", &json!({ "p1": [5, 5], "p2": [15, 15] })).unwrap());
    x.execute("layer.new", &json!({ "name": "Hidden" })).unwrap();
    x.execute("properties.set", &json!({ "handles": [inner], "layer": "Hidden" })).unwrap();
    x.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [outer, inner] })).unwrap();
    let part = x.doc().unwrap().model.iter().next().unwrap().handle.hex();
    x.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = x.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let view = r["viewports"].get(0).unwrap_or(&r["handle"]).clone();
    x.execute("vplayer", &json!({ "handles": [view], "freeze": ["Hidden"] })).unwrap();
    x.execute("mspace", &json!({ "handle": view })).unwrap();
    let hatch = hx(x.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap());
    x.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    if nested {
        x.execute("block", &json!({ "name": "SUB", "base": [0, 0], "handles": [part, hatch] })).unwrap();
    }
    x.execute("line", &json!({ "points": [[50, 0], [60, 0]] })).unwrap();
    let file = dir.join("x.dxf");
    save(x.doc().unwrap(), &file);
    file
}

/// Whether the one hatch of `store` is associative, and the layers it was traced without.
fn traced_without(store: &cadcraft_engine::doc::EntityStore) -> (bool, Vec<String>) {
    let (h, e) = store.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((h, e)) } else { None }).expect("the hatch");
    (h.associative, e.common.xdata.iter().filter(|t| t.code == 1000).map(|t| t.value.clone()).collect())
}

/// A hatch of an attached xref names layers of its own file. Merging or renaming the host's layer
/// of the same name leaves it alone, so saving an edit in place doesn't write the host's name there.
#[test]
fn a_host_layer_change_leaves_the_hatches_of_the_xref_alone() {
    hooks();
    let kept = (true, vec!["Hidden".to_string()]);
    let changes = [("laymrg", json!({ "from": "Hidden", "to": "Other" })), ("layer.set", json!({ "name": "Hidden", "newName": "New" }))];
    for (command, change) in changes {
        for nested in [false, true] {
            let dir = folder(&format!("hidden-{}-{nested}", command.replace('.', "-")));
            let file = file_with_a_hidden_layer(&dir, nested);
            let (mut s, insert) = host_with(&dir, "x.dxf", "xr");
            for l in ["Hidden", "Other"] {
                s.execute("layer.new", &json!({ "name": l })).unwrap();
            }
            s.execute(command, &change).unwrap();
            let d = s.doc().unwrap();
            let shown = d.block(if nested { "xr|SUB" } else { "xr" }).unwrap();
            assert_eq!(traced_without(&shown.entities), kept, "{command}, nested {nested}");
            if nested {
                continue;
            }
            let apart = shown.entities.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle.hex();
            let r = s.execute("refedit", &json!({ "handle": insert, "objects": [apart] })).unwrap();
            s.execute("move", &json!({ "handles": working(&r), "delta": [0, 5] })).unwrap();
            s.execute("refclose", &json!({ "option": "save" })).unwrap();
            assert_eq!(traced_without(&read(&file).model), kept, "{command}: the file");
        }
    }
}

/// A hatch drawn while editing an xref in place in a viewport that freezes one of its layers keeps
/// the xref's qualified layer name. Binding the xref updates that record so moving the inner block
/// inside the bound definition still traces the outer boundary, while another attached xref stays
/// untouched.
#[test]
fn xref_bind_updates_a_hatch_drawn_while_the_xref_was_edited_in_place() {
    hooks();
    let dir = folder("bind-after-refedit-hatch");
    let mut x = Session::new();
    let outer = hx(x.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let inner = hx(x.execute("rectang", &json!({ "p1": [5, 5], "p2": [15, 15] })).unwrap());
    x.execute("layer.new", &json!({ "name": "Hidden" })).unwrap();
    x.execute("properties.set", &json!({ "handles": [inner], "layer": "Hidden" })).unwrap();
    x.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [outer, inner] })).unwrap();
    let file = dir.join("x.dxf");
    save(x.doc().unwrap(), &file);

    let (mut s, insert) = host_with(&dir, "x.dxf", "xr");
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let view = r["viewports"].get(0).unwrap_or(&r["handle"]).clone();
    s.execute("vplayer", &json!({ "handles": [view], "freeze": ["xr|Hidden"] })).unwrap();
    s.execute("mspace", &json!({ "handle": view })).unwrap();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("hatch", &json!({ "points": [[110, 10]], "pattern": "ANSI31" })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();

    // Another attached xref whose own file has a hatch naming "Hidden" stays untouched by Bind.
    let other_dir = folder("bind-after-refedit-other");
    let other_file = file_with_a_hidden_layer(&other_dir, false);
    s.execute("xattach", &json!({ "path": other_file.to_string_lossy(), "name": "other", "at": [200, 0] })).unwrap();

    s.execute("-xref", &json!({ "option": "bind", "names": "xr", "insert": false })).unwrap();
    assert_eq!(traced_without(&s.doc().unwrap().block("xr").unwrap().entities), (true, vec!["xr$0$Hidden".to_string()]));
    assert_eq!(traced_without(&s.doc().unwrap().block("other").unwrap().entities), (true, vec!["Hidden".to_string()]));

    s.execute("bedit", &json!({ "name": "xr" })).unwrap();
    let inner_ref = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle.hex();
    s.execute("move", &json!({ "handles": [inner_ref], "from": [0, 0], "to": [100, 0] })).unwrap();
    let hatch = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None })
        .expect("hatch in bound block");
    let bounds = cadcraft_engine::geom::Bounds2::from_points(hatch.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert!(hatch.associative && hatch.loops.iter().all(|l| !l.sources.is_empty()), "hatch should stay linked");
    assert_eq!((bounds.min.x.round(), bounds.width().round()), (100.0, 20.0), "hatch should keep the 20x20 outer fill");
}

/// The arrowhead a dimension of an xref names is a block of the xref's file: renaming this
/// drawing's block of that name while the xref is edited in place leaves it, so the file keeps the
/// arrowhead.
#[test]
fn a_block_renamed_during_an_xref_edit_leaves_the_xrefs_arrowheads() {
    hooks();
    let dir = folder("rename-arrowhead");
    let pin = |s: &mut Session| {
        let c = s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap()["handle"].clone();
        s.execute("-block", &json!({ "name": "PIN", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    };
    let mut x = Session::new();
    pin(&mut x);
    let dim = x.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] })).unwrap()["handle"].clone();
    x.execute("dimoverride", &json!({ "handles": [dim], "DIMBLK": "PIN" })).unwrap();
    let file = dir.join("site.dxf");
    save(x.doc().unwrap(), &file);
    let host = dir.join("host.dxf");
    save(&Drawing::new_metric(), &host);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    pin(&mut s);
    let insert = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "PIN", "to": "MARK" })).unwrap();
    assert!(s.doc().unwrap().block("MARK").is_some());
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = read(&file);
    let arrow = back.model.iter().find_map(|e| match &e.kind {
        EntityKind::Dimension(d) => d.overrides.get("arrowBlock").cloned(),
        _ => None,
    });
    assert_eq!(arrow, Some(json!("PIN")));
}

/// A dimension of this drawing added to an xref edit with REFSET names this drawing's block: it
/// follows a rename of that block, and still names it when the dimension comes back.
#[test]
fn a_block_renamed_during_an_xref_edit_is_followed_by_the_dimension_refset_added() {
    for back in ["discard", "remove"] {
        let (mut s, _dir, _, insert) = attached(&format!("rename-added-{back}"));
        let c = hx(s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap());
        s.execute("-block", &json!({ "name": "PIN", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
        let dim = hx(s.execute("dimlinear", &json!({ "p1": [200, 0], "p2": [250, 0], "at": [200, 10] })).unwrap());
        s.execute("dimoverride", &json!({ "handles": [dim], "DIMBLK": "PIN" })).unwrap();
        s.execute("refedit", &json!({ "handle": insert })).unwrap();
        s.execute("refset", &json!({ "add": [dim] })).unwrap();
        s.execute("rename", &json!({ "table": "block", "from": "PIN", "to": "MARK" })).unwrap();
        if back == "remove" {
            s.execute("refset", &json!({ "remove": [dim] })).unwrap();
        }
        s.execute("refclose", &json!({ "option": "discard" })).unwrap();
        let d = s.doc().unwrap();
        let EntityKind::Dimension(dm) = &d.entity(Handle::parse_hex(&dim).unwrap()).unwrap().kind else { panic!("a dimension") };
        assert_eq!(dm.overrides.get("arrowBlock"), Some(&json!("MARK")), "{back}");
    }
}
