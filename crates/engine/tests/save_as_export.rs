//! Saving to an image or PDF path exports the drawing; it isn't a save of the drawing (#327). The
//! drawing keeps its name and its unsaved changes, so closing still asks and QSAVE doesn't write
//! the image again.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use serde_json::json;

#[test]
fn saveas_to_an_image_keeps_the_drawing_unsaved_under_its_name() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let dir = std::env::temp_dir().join(format!("cadcraft-saveas-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();
    let title = s.state().unwrap().title.clone();

    for ext in ["png", "jpg", "jxl", "svg", "pdf"] {
        let out = dir.join(format!("plate.{ext}"));
        s.execute("saveas", &json!({ "path": out.to_string_lossy() })).unwrap();
        assert!(out.exists(), "{ext}: the export is written");
        let st = s.state().unwrap();
        assert!(st.is_dirty(), "{ext}: an export must not clear the unsaved changes");
        assert_eq!((st.path.as_deref(), st.title.as_str()), (None, title.as_str()), "{ext}: the drawing keeps its name");
    }
    // QSAVE with a path is the same export.
    s.execute("qsave", &json!({ "path": dir.join("again.png").to_string_lossy() })).unwrap();
    assert!(s.state().unwrap().is_dirty());
    // Still no file name: a plain QSAVE asks for one instead of exporting the image again.
    assert!(s.execute("qsave", &json!({})).is_err());

    // A drawing file is a save: name, title and saved state follow it.
    let dxf = dir.join("plate.dxf");
    s.execute("saveas", &json!({ "path": dxf.to_string_lossy() })).unwrap();
    let st = s.state().unwrap();
    assert!(!st.is_dirty());
    assert_eq!((st.path.as_deref(), st.title.as_str()), (Some(dxf.to_string_lossy().as_ref()), "plate.dxf"));
    // Exporting afterwards keeps that name, so QSAVE writes the DXF again.
    s.execute("saveas", &json!({ "path": dir.join("plate.png").to_string_lossy() })).unwrap();
    let r = s.execute("qsave", &json!({})).unwrap();
    assert_eq!(r["path"], json!(dxf.to_string_lossy()));

    // SAVEAS writes an image's page background white and takes no `background` option: one sent
    // is refused rather than silently ignored (EXPORT chooses it), and a JSON null is absent.
    let refused = dir.join("refused.svg");
    let e = s.execute("saveas", &json!({ "path": refused.to_string_lossy(), "background": "transparent" })).unwrap_err().to_string();
    assert!(e.contains("background"), "{e}");
    assert!(!refused.exists(), "a refused saveas must not create the file");
    let svg = dir.join("null-background.svg");
    s.execute("saveas", &json!({ "path": svg.to_string_lossy(), "background": null })).unwrap();
    assert!(svg.exists(), "a null background is no background: the save goes through");
    let _ = std::fs::remove_dir_all(&dir);
}

/// QSAVE (and its `save` alias) write an image's page background white too, so they refuse a
/// `background` option before writing anything: no new file, and an existing drawing is untouched.
#[test]
fn qsave_refuses_a_background_it_cannot_honour() {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let dir = std::env::temp_dir().join(format!("cadcraft-qsave-background-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    s.cmdline("circle 0,0 5").unwrap();

    for (cmd, name) in [("qsave", "qsave-refused.svg"), ("save", "save-refused.svg")] {
        let id = cadcraft_engine::cmd::resolve_alias(cmd);
        assert_eq!(id, "qsave", "`{cmd}` is QSAVE's alias");
        let out = dir.join(name);
        let e = s.execute(&id, &json!({ "path": out.to_string_lossy(), "background": "transparent" })).unwrap_err().to_string();
        assert!(e.contains("background"), "{cmd}: {e}");
        assert!(!out.exists(), "{cmd}: a refused save must not leave a file behind");
    }

    // A refused QSAVE without a path leaves the drawing's own file as it was.
    let dxf = dir.join("plan.dxf");
    s.execute("saveas", &json!({ "path": dxf.to_string_lossy() })).unwrap();
    let before = std::fs::read(&dxf).unwrap();
    assert!(s.execute("qsave", &json!({ "background": "transparent" })).is_err());
    assert_eq!(std::fs::read(&dxf).unwrap(), before, "a refused qsave must not rewrite the drawing's file");

    // A JSON null is no background: the save goes through.
    let null_out = dir.join("qsave-null.svg");
    s.execute("qsave", &json!({ "path": null_out.to_string_lossy(), "background": null })).unwrap();
    assert!(null_out.exists(), "a null background is no background: the save goes through");

    // Absent background: QSAVE writes the image at the path as before.
    let plain_out = dir.join("qsave-plain.svg");
    s.execute("qsave", &json!({ "path": plain_out.to_string_lossy() })).unwrap();
    assert!(plain_out.exists(), "an absent background saves as before");

    // document.bytes goes through the same writer and refuses a background too.
    let e = s.execute("document.bytes", &json!({ "format": "svg", "background": "transparent" })).unwrap_err().to_string();
    assert!(e.contains("background"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
