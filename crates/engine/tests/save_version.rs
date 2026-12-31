//! SAVEAS at a chosen version and as binary DXF (#421): the options reach the host's writer, the
//! drawing keeps them for later saves, and bad values are errors.

use cadcraft_doc::{Drawing, HVal};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, base64_decode, base64_encode, set_io, set_write_as};
use serde_json::json;

/// The plain writer (no options).
fn plain(_: &Drawing, _: &str) -> Result<Vec<u8>, String> {
    Ok(b"plain".to_vec())
}

/// The writer with options: the bytes name the options it got.
fn with_options(_: &Drawing, _: &str, o: &SaveAs) -> Result<Vec<u8>, String> {
    Ok(format!("{}|{}", o.version.map(|v| v.year()).unwrap_or("-"), o.binary).into_bytes())
}

fn install() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: plain, plot: None });
    set_write_as(with_options);
}

fn acadver(s: &Session) -> Option<String> {
    s.state().unwrap().doc.header.get("ACADVER").and_then(HVal::as_str).map(str::to_string)
}

#[test]
fn saveas_version_and_binary_reach_the_writer_and_stay_with_the_drawing() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-version-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let read = |name: &str| String::from_utf8(std::fs::read(dir.join(name)).unwrap()).unwrap();
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    assert_eq!(acadver(&s).as_deref(), Some("AC1032"), "a new drawing is 2018");

    let r = s.execute("saveas", &json!({ "path": path("a.dxf"), "version": "2010" })).unwrap();
    assert_eq!(read("a.dxf"), "2010|false");
    assert_eq!((r["version"].clone(), r["binary"].clone()), (json!("2010"), json!(false)));
    assert_eq!(acadver(&s).as_deref(), Some("AC1024"), "the drawing is now a 2010 drawing");
    assert!(!s.state().unwrap().is_dirty());
    // QSAVE writes the drawing's own version (the plain writer reads it from the drawing).
    s.execute("qsave", &json!({})).unwrap();
    assert_eq!(read("a.dxf"), "plain");

    // Binary, version as a number; QSAVE stays binary.
    s.execute("saveas", &json!({ "path": path("b.dxf"), "version": 2004, "binary": true })).unwrap();
    assert_eq!(read("b.dxf"), "2004|true");
    s.execute("qsave", &json!({})).unwrap();
    assert_eq!(read("b.dxf"), "-|true");
    // Saving as DXF without `binary` goes back to ASCII.
    s.execute("saveas", &json!({ "path": path("c.dxf") })).unwrap();
    assert_eq!(read("c.dxf"), "plain");
    assert!(!s.state().unwrap().binary_dxf);

    // document.bytes takes the same options.
    let r = s.execute("document.bytes", &json!({ "version": "R2013" })).unwrap();
    assert_eq!(base64_decode(r["data"].as_str().unwrap()).unwrap(), b"2013|false");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_save_options_are_errors() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-version-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::new();
    let err = |s: &mut Session, p: serde_json::Value| s.execute("saveas", &p).unwrap_err().to_string();
    assert!(err(&mut s, json!({ "path": path("x.dxf"), "version": "2005" })).contains("2000, 2004, 2007, 2010, 2013, 2018"));
    assert!(err(&mut s, json!({ "path": path("x.dxf"), "version": [2018] })).contains("unknown version"));
    assert!(err(&mut s, json!({ "path": path("x.dxf"), "binary": "yes" })).contains("binary"));
    assert!(err(&mut s, json!({ "path": path("x.dwg"), "binary": true })).contains("DXF"));
    assert!(!dir.join("x.dxf").exists() && !dir.join("x.dwg").exists(), "nothing is written");
    assert_eq!(acadver(&s).as_deref(), Some("AC1032"), "a failed save leaves the version alone");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drawing opened from a binary DXF saves as binary DXF again.
#[test]
fn opening_binary_dxf_keeps_it_binary() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-version-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    let binary = b"AutoCAD Binary DXF\r\n\x1a\0\0\0EOF\0";
    s.execute("open", &json!({ "data": base64_encode(binary), "name": "bin.dxf" })).unwrap();
    assert!(s.state().unwrap().binary_dxf);
    let out = dir.join("again.dxf");
    s.execute("qsave", &json!({ "path": out.to_string_lossy() })).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"-|true");
    // An ASCII file stays ASCII.
    s.execute("open", &json!({ "data": base64_encode(b"0\nEOF\n"), "name": "text.dxf" })).unwrap();
    assert!(!s.state().unwrap().binary_dxf);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3213: EXPORT to DXF or DWG takes the same version and binary options; the drawing keeps its
/// own version and name, and other formats refuse a version.
#[test]
fn export_takes_the_version_and_binary_options() {
    install();
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    let data = |r: &serde_json::Value| String::from_utf8(base64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();

    let r = s.execute("export", &json!({ "format": "dxf", "version": "2000" })).unwrap();
    assert_eq!(data(&r), "2000|false");
    assert_eq!(r["version"], json!("2000"));
    assert_eq!(acadver(&s).as_deref(), Some("AC1032"), "an export leaves the drawing's version alone");
    let r = s.execute("export", &json!({ "format": "dwg", "version": 2004 })).unwrap();
    assert_eq!(data(&r), "2004|false");
    let r = s.execute("export", &json!({ "format": "dxf", "binary": true })).unwrap();
    assert_eq!(data(&r), "-|true");
    // Without options: the plain writer, at the drawing's own version.
    let r = s.execute("export", &json!({ "format": "dxf" })).unwrap();
    assert_eq!(data(&r), "plain");
    assert!(r.get("version").is_none());

    let err = |s: &mut Session, p: serde_json::Value| s.execute("export", &p).unwrap_err().to_string();
    assert!(err(&mut s, json!({ "format": "svg", "version": "2000" })).contains("DXF and DWG"));
    assert!(err(&mut s, json!({ "format": "dwg", "binary": true })).contains("DXF"));
    assert!(err(&mut s, json!({ "format": "dxf", "version": "2005" })).contains("unknown version"));
    assert!(s.state().unwrap().path.is_none(), "the drawing keeps its name");
}

/// #4584: a down-version save counts the attribute lock-position flags it drops in notSaved and
/// warns of them; 2007 and later keep them.
#[test]
fn down_version_save_reports_the_attribute_lock_position_it_drops() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-lockpos-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "PN", "default": "AB-1", "at": [0, 0], "height": 1})).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "attribs": {"PN": "AB-1"}})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].modes.lock_position = true;
            }
        })
        .unwrap();

    let r = s.execute("saveas", &json!({"path": path("old.dxf"), "version": 2000})).unwrap();
    assert_eq!(r["notSaved"]["attribute lock position"], 1, "{r}");
    assert!(s.log.iter().any(|l| l.contains("lock-position flag")), "{:?}", s.log);
    let r = s.execute("saveas", &json!({"path": path("new.dxf"), "version": 2018})).unwrap();
    assert!(r.get("notSaved").is_none(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #4584 review: the count skips xref contents (their flags stay in the referenced file), and
/// the interactive loss_on_save does not ask about the lock flag at all.
#[test]
fn lock_position_count_skips_xrefs_and_the_dialog_does_not_ask() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-lockpos-xref-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "PN", "default": "AB-1", "at": [0, 0], "height": 1})).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "attribs": {"PN": "AB-1"}})).unwrap();
    // Lock the reference's attribute and the definition inside the block.
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].modes.lock_position = true;
            }
        })
        .unwrap();
    {
        let d = s.doc_mut().unwrap();
        let b = std::sync::Arc::make_mut(d.blocks.get_mut("B").unwrap());
        let dh = b.entities.iter().next().unwrap().handle;
        b.entities.modify(dh, |e| {
            if let cadcraft_doc::EntityKind::AttDef(a) = &mut e.kind {
                a.modes.lock_position = true;
            }
        });
        // The block is an xref: its definition stays in the referenced file.
        b.xref_path = Some("B.dxf".into());
    }
    let r = s.execute("saveas", &json!({"path": path("host.dxf"), "version": 2000})).unwrap();
    assert_eq!(r["notSaved"]["attribute lock position"], 1, "only the host's reference counts: {r}");
    // The interactive question does not ask about the lock flag.
    let loss = cadcraft_engine::cmd::file::loss_on_save(&s, &path("host.dxf"));
    assert!(!loss.contains_key("attribute lock position"), "{loss:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #5528: a "|" block is an xref's only when the drawing has that xref, so the attributes of one
/// without it are saved and their lost flags counted.
#[test]
fn lock_position_count_takes_in_a_pipe_block_whose_xref_is_gone() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-lockpos-orphan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "PN", "default": "AB-1", "at": [0, 0], "height": 1})).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "keep": "delete"})).unwrap();
    {
        let d = s.doc_mut().unwrap();
        let mut b = d.blocks.remove("B").unwrap();
        let block = std::sync::Arc::make_mut(&mut b);
        block.name = "GONE|B".into();
        let dh = block.entities.iter().next().unwrap().handle;
        block.entities.modify(dh, |e| {
            if let cadcraft_doc::EntityKind::AttDef(a) = &mut e.kind {
                a.modes.lock_position = true;
            }
        });
        d.blocks.insert("GONE|B".into(), b);
    }
    let path = dir.join("old.dxf").to_string_lossy().to_string();
    let r = s.execute("saveas", &json!({"path": path, "version": 2000})).unwrap();
    assert_eq!(r["notSaved"]["attribute lock position"], 1, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn soft_insulation_saves_warn_about_the_external_shape_even_when_unused() {
    install();
    let dir = std::env::temp_dir().join(format!("cadcraft-save-insulation-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::new();
    let warns = |r: &serde_json::Value| {
        r["warnings"].as_array().is_some_and(|notes| {
            notes.iter().any(|note| note.as_str().is_some_and(|note| note.contains(cadcraft_doc::library::SOFT_INSULATION_SHAPE_FILE)))
        })
    };
    assert!(!warns(&s.execute("document.bytes", &json!({"format":"dxf"})).unwrap()));
    s.execute("linetype", &json!({"load":"*"})).unwrap();
    for (cmd, params) in [
        ("saveas", json!({"path":path("insulation.dxf")})),
        ("qsave", json!({})),
        ("saveas", json!({"path":path("binary.dxf"), "binary":true, "version":2018})),
        ("document.bytes", json!({"format":"dxf","version":2018})),
        ("document.bytes", json!({"format":"dwg"})),
    ] {
        let r = s.execute(cmd, &params).unwrap();
        assert!(warns(&r), "{cmd}: {r}");
    }
    assert!(!warns(&s.execute("document.bytes", &json!({"format":"svg"})).unwrap()));
    assert!(!dir.join(cadcraft_doc::library::SOFT_INSULATION_SHAPE_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}
