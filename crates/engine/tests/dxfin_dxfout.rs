//! DXFIN and DXFOUT, AutoCAD's names for bringing a DXF in and writing one out (#2455): DXFOUT
//! always writes DXF, DXFIN imports a file's objects as IMPORT does, and typed (at the command
//! line, in a script or from LISP) both ask for the file name, as AutoCAD does with FILEDIA 0.

use std::path::{Path, PathBuf};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use serde_json::json;

fn install_io() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
}

/// A fresh folder with a space in its name, as typed paths often have.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft dxf {name} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A drawing with a circle and a line.
fn drawing() -> Session {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

fn is_dxf(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.contains("SECTION") && text.contains("ENTITIES") && text.trim_end().ends_with("EOF")
}

#[test]
fn dxfout_always_writes_dxf_and_dxfin_brings_its_objects_in() {
    install_io();
    let dir = folder("json");
    let mut s = drawing();
    let out = dir.join("plan.dxf");
    let r = s.execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    assert_eq!((r["format"].as_str(), r["path"].as_str()), (Some("dxf"), Some(out.to_string_lossy().as_ref())));
    assert!(is_dxf(&std::fs::read(&out).unwrap()), "the file is DXF");
    // A name without .dxf gets it, as AutoCAD adds it: a DXF is never written as plan.svg
    // (EXPORT would write SVG there) or under no extension.
    for name in ["plan.svg", "plan"] {
        let r = s.execute("dxfout", &json!({"path": dir.join(name).to_string_lossy()})).unwrap();
        let written = dir.join(format!("{name}.dxf"));
        assert_eq!(r["path"].as_str(), Some(written.to_string_lossy().as_ref()));
        assert!(is_dxf(&std::fs::read(&written).unwrap()), "{name}");
        assert!(!dir.join(name).exists(), "{name}: nothing written under the name as typed");
    }
    // Without a path it returns the DXF, and a `format` can't make it something else.
    let r = s.execute("dxfout", &json!({"format": "svg"})).unwrap();
    assert_eq!(r["format"], "dxf");
    assert!(r["data"].as_str().is_some_and(|d| !d.is_empty()));
    assert!(s.execute("dxfout", &json!({"path": null})).unwrap()["data"].is_string(), "a null path is no path");
    // A `path` that isn't a string is refused, never answered with base64 and nothing written.
    for cmd in ["dxfout", "export", "dxfin", "import"] {
        let e = s.execute(cmd, &json!({"path": 42, "format": "dxf"})).unwrap_err().to_string();
        assert!(e.contains("`path` must be a string"), "{cmd}: {e}");
    }

    // DXFIN brings the objects into the current drawing, as IMPORT does.
    let mut t = drawing();
    let r = t.execute("dxfin", &json!({"path": out.to_string_lossy(), "at": [100, 0]})).unwrap();
    assert_eq!(r["imported"], 2);
    assert_eq!(count(&t), 4);
    assert!(t.execute("dxfin", &json!({})).is_err(), "a file is required");
    assert!(t.execute("dxfin", &json!({"path": dir.join("missing.dxf").to_string_lossy()})).is_err());
    // A file named .dxf that holds something else is refused with a reason.
    let notes = dir.join("notes.dxf");
    std::fs::write(&notes, "These are meeting notes, not a drawing.\n").unwrap();
    let e = t.execute("dxfin", &json!({"path": notes.to_string_lossy()})).unwrap_err().to_string();
    assert!(!e.trim().is_empty(), "the refusal says why");
    assert_eq!(count(&t), 4, "a refused DXFIN adds nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn typed_dxfout_and_dxfin_ask_for_the_file_name() {
    install_io();
    let dir = folder("typed");
    let mut s = drawing();
    s.cmdline("DXFOUT").unwrap();
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Enter file name");
    assert_eq!(p.default.as_deref(), Some("Drawing1.dxf"), "the drawing's name as .dxf");
    // The whole line is the name, spaces and all; quotes around it are dropped.
    let out = dir.join("site plan.dxf");
    s.cmdline(&format!("\"{}\"", out.display())).unwrap();
    assert!(s.running.is_none());
    assert!(is_dxf(&std::fs::read(&out).unwrap()));
    assert!(s.log.iter().any(|l| l.contains("Exported to")), "{:?}", s.log);

    let mut t = drawing();
    t.cmdline("DXFIN").unwrap();
    assert_eq!(t.current_prompt().unwrap().message, "Enter name of file to import");
    t.cmdline(&out.display().to_string()).unwrap();
    assert!(t.running.is_none());
    assert_eq!(count(&t), 4);
    assert!(t.log.iter().any(|l| l.contains("2 objects imported from site plan.dxf")), "{:?}", t.log);

    // Enter at DXFIN's prompt brings nothing in.
    t.cmdline("DXFIN").unwrap();
    t.cmdline("").unwrap();
    assert!(t.running.is_none());
    assert_eq!(count(&t), 4);

    // A script line takes the rest of the line as the name.
    t.script(&format!("DXFIN {}\n", out.display())).unwrap();
    assert_eq!(count(&t), 6);
    // And so does LISP's `command`.
    let lisp = format!("(command \"DXFIN\" \"{}\")", out.display().to_string().replace('\\', "/"));
    t.cmdline(&lisp).unwrap();
    assert_eq!(count(&t), 8);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The default name keeps the drawing's folder, so Enter writes next to the drawing.
#[test]
fn dxfout_by_default_writes_next_to_the_drawing() {
    install_io();
    let dir = folder("default");
    let mut s = drawing();
    // The drawing is saved as DWG first, by this test's own process.
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = dir.join("bracket.dwg");
    s.execute("saveas", &json!({"path": dwg.to_string_lossy()})).unwrap();
    s.cmdline("DXFOUT").unwrap();
    let expected = dir.join("bracket.dxf");
    assert_eq!(s.current_prompt().unwrap().default.map(PathBuf::from), Some(expected.clone()));
    s.cmdline("").unwrap();
    assert!(is_dxf(&std::fs::read(&expected).unwrap()));
    assert!(Path::new(&dwg).exists(), "the drawing's own file is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drawing with a block `K` of one line, placed twice (BLOCK leaves one, INSERT adds one).
fn with_block() -> (Session, serde_json::Value) {
    let mut s = drawing();
    let line = s.execute("line", &json!({"points": [[0, 5], [3, 5]]})).unwrap();
    s.execute("block", &json!({"name": "K", "base": [0, 0], "handles": line["handles"]})).unwrap();
    let insert = s.execute("insert", &json!({"name": "K", "at": [20, 0]})).unwrap();
    (s, insert["handle"].clone())
}

/// What a command answers, without the message and the file's bytes, and the drawing in the bytes.
fn written(s: &mut Session, cmd: &str) -> (String, Vec<String>) {
    match s.execute(cmd, &json!({"format": "dxf"})) {
        Ok(r) => {
            let data = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
            let d = cadcraft_io::read(&data, "out.dxf").unwrap();
            let mut kinds: Vec<String> = d.model.iter().map(|e| format!("{:?}", e.kind)).collect();
            kinds.extend(d.blocks.keys().cloned());
            (String::new(), kinds)
        }
        Err(e) => (e.to_string().replace(cmd, "?"), Vec::new()),
    }
}

/// DXFOUT is EXPORT with the format fixed: in the Block Editor and with a block open in place,
/// both write the same drawing.
#[test]
fn dxfout_writes_what_export_writes_in_the_block_editor_and_under_refedit() {
    install_io();
    let (mut s, _) = with_block();
    s.execute("bedit", &json!({"name": "K"})).unwrap();
    s.execute("circle", &json!({"center": [1, 1], "radius": 1})).unwrap();
    let export = written(&mut s, "export");
    assert!(!export.1.is_empty(), "EXPORT writes there: {export:?}");
    assert_eq!(written(&mut s, "dxfout"), export, "Block Editor");

    let (mut s, insert) = with_block();
    s.execute("refedit", &json!({"handle": insert})).unwrap();
    let export = written(&mut s, "export");
    assert_eq!(written(&mut s, "dxfout"), export, "REFEDIT");
}

/// What happens to a read-only target is the same for both commands.
#[test]
fn dxfout_treats_a_read_only_target_as_export_does() {
    install_io();
    let dir = folder("locked");
    let mut s = drawing();
    let target = dir.join("locked.dxf");
    let mut outcome = Vec::new();
    for cmd in ["export", "dxfout"] {
        std::fs::write(&target, "keep").unwrap();
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&target, perms.clone()).unwrap();
        let r = s.execute(cmd, &json!({"path": target.to_string_lossy()}));
        outcome.push((r.is_ok(), std::fs::read_to_string(&target).unwrap() == "keep"));
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&target, perms).unwrap();
    }
    assert_eq!(outcome[0], outcome[1], "(succeeded, kept the file)");
    let _ = std::fs::remove_dir_all(&dir);
}

/// DXFOUT takes EXPORT's `version` and `binary`, and refuses what applies to SVG only.
#[test]
fn dxfout_takes_version_and_binary() {
    install_io();
    cadcraft_engine::cmd::file::set_write_as(|d, name, o| {
        let opts = cadcraft_io::SaveOptions { version: o.version, binary: o.binary };
        cadcraft_io::write_with(d, name, &opts).map_err(|e| e.to_string())
    });
    let mut s = drawing();
    let r = s.execute("dxfout", &json!({"version": 2000})).unwrap();
    assert_eq!((r["format"].as_str(), r["version"].as_str()), (Some("dxf"), Some("2000")));
    let data = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&data).contains("AC1015"));
    let r = s.execute("dxfout", &json!({"binary": true})).unwrap();
    let data = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    assert!(data.starts_with(b"AutoCAD Binary DXF"));
    assert!(s.execute("dxfout", &json!({"background": "transparent"})).is_err(), "SVG only");
}

/// IMPORT reads a PDF page and an SVG; DXFIN is for a DXF and says so.
#[test]
fn dxfin_refuses_a_pdf_and_an_svg() {
    install_io();
    let mut s = drawing();
    let pdf = cadcraft_engine::cmd::file::base64_encode(b"%PDF-1.7\n");
    let e = s.execute("dxfin", &json!({"data": pdf, "name": "plan.pdf"})).unwrap_err().to_string();
    assert!(e.contains("not a DXF"), "{e}");
    let svg = cadcraft_engine::cmd::file::base64_encode(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    let e = s.execute("dxfin", &json!({"data": svg, "name": "plan.svg"})).unwrap_err().to_string();
    assert!(e.contains("not a DXF"), "{e}");
    assert_eq!(count(&s), 2);
}

/// With no file system (the web), a typed `dxfout {}` keeps the file's bytes out of the history.
#[test]
fn a_typed_dxfout_keeps_the_file_out_of_the_history_where_there_is_no_file_system() {
    install_io();
    let mut s = drawing();
    s.no_file_system = true;
    s.cmdline("dxfout {}").unwrap();
    let history = s.log.join("\n");
    assert!(history.contains("The file is not shown here") && !history.contains("\"data\""), "{history}");
}

/// Typed DXFOUT asks before it replaces a file, as -WBLOCK does: No, the default, keeps the bytes.
#[test]
fn typed_dxfout_asks_before_it_replaces_a_file() {
    install_io();
    let dir = folder("replace");
    let mut s = drawing();
    let out = dir.join("plan.dxf");
    // A new name writes at once.
    s.cmdline("DXFOUT").unwrap();
    s.cmdline(&out.display().to_string()).unwrap();
    assert!(s.running.is_none());
    assert!(is_dxf(&std::fs::read(&out).unwrap()));

    // The name without .dxf is the same file, and so is asked about.
    std::fs::write(&out, b"mine").unwrap();
    s.cmdline("DXFOUT").unwrap();
    s.cmdline(&dir.join("plan").display().to_string()).unwrap();
    let p = s.current_prompt().unwrap();
    assert!(p.message.ends_with("plan.dxf already exists, do you want to replace it?"), "{}", p.message);
    assert_eq!(p.default.as_deref(), Some("N"));
    // Anything else asks again.
    s.cmdline("maybe").unwrap();
    assert!(s.running.is_some());
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(std::fs::read(&out).unwrap(), b"mine");

    s.cmdline("DXFOUT").unwrap();
    s.cmdline(&out.display().to_string()).unwrap();
    s.cmdline("Y").unwrap();
    assert!(s.running.is_none());
    assert!(is_dxf(&std::fs::read(&out).unwrap()));

    // Enter on the default name, with the drawing's .dxf there.
    // Saved as DXF: a DWG would need a DWG worker.
    let next = dir.join("house.dxf");
    s.execute("saveas", &json!({"path": next.display().to_string()})).unwrap();
    std::fs::write(&next, b"mine").unwrap();
    s.cmdline("DXFOUT").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(std::fs::read(&next).unwrap(), b"mine");
    s.cmdline("DXFOUT").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("Yes").unwrap();
    assert!(is_dxf(&std::fs::read(&next).unwrap()));

    // A JSON call replaces, as EXPORT's does.
    std::fs::write(&next, b"mine").unwrap();
    s.execute("dxfout", &json!({"path": next.display().to_string()})).unwrap();
    assert!(is_dxf(&std::fs::read(&next).unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
}
