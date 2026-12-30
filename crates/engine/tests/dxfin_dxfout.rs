//! DXFIN and DXFOUT, AutoCAD's names for bringing a DXF in and writing one out (#2455): DXFOUT
//! always writes DXF, DXFIN imports a file's objects as IMPORT does, and typed (at the command
//! line, in a script or from LISP) both ask for the file name, as AutoCAD does with FILEDIA 0.

use std::path::{Path, PathBuf};
use std::sync::Arc;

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

    // DXFIN opens the DXF as a drawing; the one that was current stays as it was, unsaved.
    let mut t = drawing();
    t.execute("circle", &json!({"center": [20, 0], "radius": 1})).unwrap();
    let before = t.state().unwrap().doc.clone();
    t.execute("dxfin", &json!({"path": out.to_string_lossy()})).unwrap();
    assert_eq!((t.docs.len(), t.active, count(&t)), (2, 1, 2));
    assert_eq!(t.docs[1].title, "plan.dxf");
    assert!(Arc::ptr_eq(&t.docs[0].doc, &before), "the old drawing is untouched");
    assert!(!Arc::ptr_eq(&t.docs[0].doc, &t.docs[0].saved), "and still unsaved");
    // Nothing to open: no file, a missing one, or one that is not a DXF or is damaged.
    assert!(t.execute("dxfin", &json!({})).is_err(), "a file is required");
    let notes = dir.join("notes.dxf");
    std::fs::write(&notes, "These are meeting notes, not a drawing.\n").unwrap();
    let damaged = dir.join("damaged.dxf");
    std::fs::write(&damaged, b"AutoCAD Binary DXF\r\n\x1a\x00\xff").unwrap();
    for bad in [dir.join("missing.dxf"), notes, damaged] {
        let e = t.execute("dxfin", &json!({"path": bad.to_string_lossy()})).unwrap_err().to_string();
        assert!(!e.trim().is_empty(), "the refusal says why");
    }
    for extra in [json!({"at": [1, 1]}), json!({"scale": 2})] {
        let mut p = extra;
        p["path"] = json!(out.to_string_lossy());
        let e = t.execute("dxfin", &p).unwrap_err().to_string();
        assert!(e.contains("IMPORT"), "{e}");
    }
    assert_eq!(t.docs.len(), 2, "a refused DXFIN opens nothing");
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
    assert_eq!((t.docs.len(), t.docs[1].title.as_str()), (2, "site plan.dxf"));

    // Enter at DXFIN's prompt opens nothing.
    t.cmdline("DXFIN").unwrap();
    t.cmdline("").unwrap();
    assert!(t.running.is_none());
    assert_eq!(t.docs.len(), 2);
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
        let original = std::fs::metadata(&target).unwrap().permissions();
        let mut locked = original.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&target, locked).unwrap();
        let r = s.execute(cmd, &json!({"path": target.to_string_lossy()}));
        outcome.push((r.is_ok(), std::fs::read_to_string(&target).unwrap() == "keep"));
        std::fs::set_permissions(&target, original).unwrap();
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

/// A script goes on after DXFIN, in the drawing it opened.
#[test]
fn a_script_goes_on_in_the_drawing_dxfin_opened() {
    install_io();
    let dir = folder("script");
    let out = dir.join("part.dxf");
    drawing().execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    let mut t = drawing();
    t.script(&format!("DXFIN {}\nLINE 0,0 1,1 \n", out.display())).unwrap();
    assert_eq!((t.docs.len(), t.active), (2, 1));
    assert_eq!((t.docs[0].doc.model.iter().count(), count(&t)), (2, 3));
    let _ = std::fs::remove_dir_all(&dir);
}

/// DXFIN in a routine leaves the session as `open` of the same file does. A file DXFIN can't open
/// leaves the routine running in its drawing.
#[test]
fn dxfin_in_a_routine_opens_the_drawing_as_open_does() {
    install_io();
    let dir = folder("lisp");
    let out = dir.join("part.dxf");
    drawing().execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    let slash = |p: &Path| p.display().to_string().replace('\\', "/");
    let state = |t: &Session| {
        let first = t.docs[0].doc.model.iter().count();
        (t.docs.len(), t.active, first, count(t), t.lisp_running(), t.running.is_some())
    };
    let mut opened = drawing();
    opened.execute("open", &json!({"path": out.to_string_lossy()})).unwrap();
    let mut t = drawing();
    t.cmdline(&format!(r#"(command "DXFIN" "{}")"#, slash(&out))).unwrap();
    assert_eq!(state(&t), state(&opened), "{:?}", t.log);
    assert_eq!(state(&t), (2, 1, 2, 2, false, false));

    let line = r#"(command "LINE" "0,0" "1,1" "")"#;
    let mut t = drawing();
    t.cmdline(&format!(r#"(progn (command "DXFIN" "{}") {line})"#, slash(&dir.join("missing.dxf")))).unwrap();
    assert_eq!((t.docs.len(), count(&t)), (1, 3), "{:?}", t.log);
    assert!(t.running.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// How a routine or a script brings a DXF's objects into the current drawing.
#[test]
fn insert_brings_a_dxfs_objects_in_from_lisp_and_import_from_a_script() {
    install_io();
    let dir = folder("bring");
    let out = dir.join("part.dxf");
    drawing().execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    let path = out.display().to_string().replace('\\', "/");
    let mut t = drawing();
    t.cmdline(&format!(r#"(command "-INSERT" "*{path}" "0,0" 1 0)"#)).unwrap();
    assert_eq!((t.docs.len(), count(&t)), (1, 4), "{:?}", t.log);
    t.script(&format!("import {{\"path\": \"{path}\"}}\n")).unwrap();
    assert_eq!((t.docs.len(), count(&t)), (1, 6), "{:?}", t.log);
    let _ = std::fs::remove_dir_all(&dir);
}

/// In the Block Editor and with a block open in place, DXFIN does what OPEN does.
#[test]
fn dxfin_does_what_open_does_in_the_block_editor_and_under_refedit() {
    install_io();
    let dir = folder("editors");
    let out = dir.join("part.dxf");
    drawing().execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    for editor in ["bedit", "refedit"] {
        let outcome = ["open", "dxfin"].map(|cmd| {
            let (mut s, insert) = with_block();
            let params = if editor == "bedit" { json!({"name": "K"}) } else { json!({"handle": insert}) };
            s.execute(editor, &params).unwrap();
            let r = s.execute(cmd, &json!({"path": out.to_string_lossy()}));
            let kept = (s.docs[0].block_editor().map(str::to_string), s.docs[0].doc.refedit.is_some());
            assert!(kept.0.is_some() || kept.1, "{cmd}: the editor stays open");
            (r.is_ok(), s.docs.len(), s.active, kept)
        });
        assert_eq!(outcome[0], outcome[1], "{editor}: (succeeded, drawings, current, editor kept)");
    }
    let _ = std::fs::remove_dir_all(&dir);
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
    let dwg = cadcraft_engine::cmd::file::base64_encode(b"AC1032\0\0\0");
    let e = s.execute("dxfin", &json!({"data": dwg, "name": "plan.dwg"})).unwrap_err().to_string();
    assert!(e.contains("not a DXF") && e.contains("OPEN"), "{e}");
    assert_eq!((s.docs.len(), count(&s)), (1, 2));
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

/// A name with spaces typed on the line that starts the command is one name, quoted or not, for
/// DXFOUT and DXFIN alike: the rest of the line, not its first word.
#[test]
fn a_name_with_spaces_typed_on_one_line_is_the_whole_name() {
    install_io();
    let dir = folder("spaces");
    let out = dir.join("site plan.dxf");
    let mut s = drawing();
    s.cmdline(&format!("DXFOUT \"{}\"", out.display())).unwrap();
    assert!(s.running.is_none());
    assert!(is_dxf(&std::fs::read(&out).unwrap()), "written under the whole name");
    assert!(!dir.join("site.dxf").exists(), "not under its first word");
    let second = dir.join("second plan.dxf");
    s.cmdline(&format!("DXFOUT {}", second.display())).unwrap();
    assert!(s.running.is_none());
    assert!(is_dxf(&std::fs::read(&second).unwrap()), "unquoted, the rest of the line");

    let mut t = drawing();
    t.cmdline(&format!("DXFIN \"{}\"", out.display())).unwrap();
    assert_eq!((t.docs.len(), t.docs[1].title.as_str()), (2, "site plan.dxf"));
    t.cmdline(&format!("DXFIN {}", second.display())).unwrap();
    assert!(t.running.is_none());
    assert_eq!((t.docs.len(), t.docs[2].title.as_str()), (3, "second plan.dxf"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// DXFOUT writes the name it checked: a folder or an empty name is refused, and an existing
/// hidden destination is left alone unless the replacement is confirmed.
#[test]
fn dxfout_writes_the_name_it_checked_and_refuses_a_folder_or_an_empty_name() {
    install_io();
    let dir = folder("names");
    let plans = dir.join("plans");
    std::fs::create_dir_all(&plans).unwrap();
    let mut s = drawing();
    s.cmdline(&format!("DXFOUT {}/", plans.display())).unwrap();
    assert!(s.running.is_none());
    assert_eq!(std::fs::read_dir(&plans).unwrap().count(), 0, "nothing written in the folder");
    assert!(s.execute("dxfout", &json!({"path": ""})).is_err(), "an empty name is refused");

    let hidden = dir.join(".site.dxf");
    std::fs::write(&hidden, "keep").unwrap();
    s.cmdline(&format!("DXFOUT {}", dir.join(".site").display())).unwrap();
    assert!(s.current_prompt().is_some_and(|p| p.message.contains(".site.dxf already exists")), "{:?}", s.log);
    s.cmdline("No").unwrap();
    assert!(s.running.is_none());
    assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A DXFOUT that must not replace (a new name, typed or from a dialog that appended .dxf) refuses
/// a file made after the check; a confirmed replacement and an explicit JSON export still replace.
#[test]
fn dxfout_does_not_replace_a_file_it_did_not_ask_about() {
    install_io();
    let dir = folder("noreplace");
    let out = dir.join("plan.dxf");
    std::fs::write(&out, "made after the check").unwrap();
    let mut s = drawing();
    let e = s.execute("dxfout", &json!({"path": out.to_string_lossy(), "replace": false})).unwrap_err().to_string();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "made after the check");
    assert!(s.execute("dxfout", &json!({"path": out.to_string_lossy(), "replace": "no"})).is_err(), "replace is true or false");
    s.execute("dxfout", &json!({"path": out.to_string_lossy()})).unwrap();
    assert!(is_dxf(&std::fs::read(&out).unwrap()), "an explicit JSON export replaces");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A DXFOUT that fails ends its command, so the next line of a script or of a LISP routine is a
/// command, not another file name.
#[test]
fn a_failed_dxfout_ends_its_command_so_the_next_line_runs() {
    install_io();
    let dir = folder("failed");
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "a file, not a folder").unwrap();
    let mut s = drawing();
    let before = count(&s);
    let target = blocker.join("sub").join("out.dxf");
    s.script(&format!("DXFOUT {}\nLINE 0,0 1,1 \n", target.display())).unwrap();
    assert!(s.running.is_none());
    assert_eq!(count(&s), before + 1, "the LINE after the failed DXFOUT ran: {:?}", s.log);

    let slash = |p: &Path| p.display().to_string().replace('\\', "/");
    s.cmdline(&format!(r#"(progn (command "DXFOUT" "{}") (command "LINE" "0,0" "2,2" ""))"#, slash(&target))).unwrap();
    assert_eq!(count(&s), before + 2, "the LISP LINE ran: {:?}", s.log);
    assert!(s.running.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// DXFIN's background read takes only a DXF, from the bytes it decodes: a blank start is no
/// reason to refuse one, and a LISP file is refused by its name, whatever it holds.
#[test]
fn dxfins_background_read_takes_only_a_dxf() {
    install_io();
    let dir = folder("reader");
    let dxf = dir.join("part.dxf");
    drawing().execute("dxfout", &json!({"path": dxf.to_string_lossy()})).unwrap();
    let read = |p: &Path| cadcraft_engine::cmd::file::read_dxf_file_with(p, &cadcraft_engine::doc::read_control::ReadControl::new());
    // The refusal, or nothing when the file is read.
    let refusal = |p: &Path| read(p).err().unwrap_or_default();
    assert!(read(&dxf).is_ok());

    let mut padded = vec![b' '; 4096];
    padded.extend(std::fs::read(&dxf).unwrap());
    let padded_path = dir.join("padded.dxf");
    std::fs::write(&padded_path, &padded).unwrap();
    assert!(read(&padded_path).is_ok(), "4096 blank bytes before the group codes");

    let lisp = dir.join("tools.lsp");
    std::fs::write(&lisp, "0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
    let e = refusal(&lisp);
    assert!(e.contains("LISP"), "{e}");
    let e = drawing().execute("dxfin", &json!({"path": lisp.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("LISP"), "{e}");

    let dwg = dir.join("plan.dwg");
    std::fs::write(&dwg, b"AC1032\0\0\0").unwrap();
    assert!(refusal(&dwg).contains("not a DXF"));
    let pdf = dir.join("plan.dxf");
    std::fs::write(&pdf, b"%PDF-1.7 not a dxf").unwrap();
    assert!(refusal(&pdf).contains("not a DXF"), "a PDF named .dxf");
    assert!(read(&dir.join("missing.dxf")).is_err(), "a file that can't be read is an error");
    let _ = std::fs::remove_dir_all(&dir);
}
