//! Saving over a file that would lose content asks first, and only when a user saves. These run
//! in their own test binary because the engine's I/O hooks are set once per process, and the
//! library's unit tests register a writer that always fails.

use std::path::{Path, PathBuf};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_dwg_compat_lost, set_io};
use cadcraft_engine::doc::foreign::Foreign;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, RawTag, Space, Unknown};
use serde_json::json;

use cadcraft_ui_egui::save_loss::{Choice, Pending};
use cadcraft_ui_egui::{CadApp, Services, menus};

const ORIGINAL: &[u8] = b"original";

fn unknown(kind: &str) -> EntityKind {
    EntityKind::Unknown(Unknown { dxf_type: kind.into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() })
}

/// A drawing with objects of `types`, which DWG can't keep, opened from a DWG file on disk.
fn opened(tag: &str, types: &[&str]) -> (CadApp, PathBuf) {
    set_io(IoHooks { read: |_, _| Err("no reader in this test".into()), write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
    let dir = std::env::temp_dir().join(format!("cadcraft-loss-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Plan.dwg");
    std::fs::write(&path, ORIGINAL).unwrap();
    let mut d = Drawing::new_metric();
    for t in types {
        d.add(&Space::Model, Common::default(), unknown(t)).unwrap();
    }
    let mut s = Session::empty();
    s.open_drawing(d, "Plan.dwg", Some(path.to_string_lossy().into_owned()));
    (CadApp::new(s, Services::default()), path)
}

fn cleanup(path: &Path) {
    if let Some(d) = path.parent() {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_users_save_asks_before_the_file_changes_and_cancel_leaves_it() {
    let (mut app, path) = opened("cancel", &["3DSOLID", "MLINE", "MLINE"]);
    menus::activate(&mut app, "qsave");
    let pending = app.save_loss.clone().expect("the save waits for an answer");
    assert_eq!(pending.summary(), "1 3DSOLID, 2 MLINE");
    assert!(app.shows_modal());
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL, "nothing is written before the answer");

    app.answer_save_loss(Choice::Cancel);
    assert!(app.save_loss.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

#[test]
fn save_anyway_saves_and_the_same_loss_is_not_asked_again() {
    let (mut app, path) = opened("anyway", &["MLINE"]);
    menus::activate(&mut app, "qsave");
    app.answer_save_loss(Choice::SaveAnyway);
    assert!(app.save_loss.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), ORIGINAL);

    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_none(), "already agreed to");

    // A new kind of loss is a new question.
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    menus::activate(&mut app, "qsave");
    assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some("1 3DSOLID, 1 MLINE"));
    cleanup(&path);
}

/// A script can save the drawing elsewhere, or change what the save loses, while the question is
/// up: Save Anyway then asks about that instead of writing what nobody agreed to (#4933).
#[test]
fn save_anyway_asks_again_when_the_save_is_no_longer_what_it_said() {
    let (mut app, path) = opened("recheck", &["MLINE"]);
    menus::activate(&mut app, "qsave");
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some("1 3DSOLID, 1 MLINE"));
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);

    let other = path.with_file_name("Other.dwg").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": other })).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert_eq!(app.save_loss.as_ref().map(Pending::path), Some(other.as_str()));

    // The file it moved to keeps everything: nothing to ask, but the answer did not name it.
    let dxf = path.with_file_name("Other.dxf").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": dxf })).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert!(app.save_loss.is_none());
    assert!(app.session.state().unwrap().is_dirty(), "not saved");
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

/// Another version can lose as many objects of the same type, but not the same ones: 2018 has no
/// place for a solid's SAT text, 2010 none for the data store (#4933).
#[test]
fn save_anyway_asks_again_when_only_the_version_changed() {
    let (mut app, path) = opened("version", &[]);
    let dxf = path.with_file_name("Plan.dxf").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": dxf })).unwrap();
    let d = app.session.doc_mut().unwrap();
    d.header.set_str("ACADVER", "AC1032");
    let sat = Unknown { dxf_type: "3DSOLID".into(), tags: vec![RawTag { code: 1, value: "400 1 1 0".into() }], graphics: Vec::new() };
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(sat)).unwrap();
    let stored = d.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    let record = [(0, "ACDSRECORD".to_string()), (320, stored.hex()), (2, "ASM_Data".into()), (310, "00".into())];
    let data_store = record.into_iter().map(|(code, value)| RawTag { code, value }).collect();
    d.foreign = std::sync::Arc::new(Foreign { data_store, ..Foreign::default() });

    menus::activate(&mut app, "qsave");
    let asked = app.save_loss.clone().expect("2018 loses the SAT solid");
    app.session.doc_mut().unwrap().header.set_str("ACADVER", "AC1024");
    app.answer_save_loss(Choice::SaveAnyway);
    let again = app.save_loss.clone().expect("2010 loses the other one");
    assert_eq!(asked.summary(), again.summary());
    cleanup(&path);
}

#[test]
fn a_save_that_loses_nothing_does_not_ask() {
    let (mut app, path) = opened("clean", &[]);
    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

/// Programmatic calls never open dialogs: the loss is in the result instead.
#[test]
fn programmatic_saves_never_ask() {
    let (mut app, path) = opened("json", &["MLINE"]);
    let r = app.run("qsave", json!({})).unwrap();
    assert!(app.save_loss.is_none());
    assert_eq!(r["notSaved"], json!({ "MLINE": 1 }));
    cleanup(&path);
}

/// Save As from a DWG warning suggests DXF, which the warning says keeps the objects. The user's
/// default format stays what File ▸ Save As suggests.
#[test]
fn save_as_from_the_dwg_warning_suggests_dxf_and_leaves_the_default() {
    let (mut app, path) = opened("suggest", &["MLINE"]);
    let suggested = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = suggested.clone();
    app.services.pick_save = Some(Box::new(move |name: &str| {
        seen.lock().unwrap().push(name.to_string());
        None
    }));
    app.run("ui.saveformat", json!({ "format": "dwg" })).unwrap();
    menus::activate(&mut app, "qsave");
    app.answer_save_loss(Choice::SaveAs);
    assert_eq!(app.saveas.as_ref().unwrap().file_type, cadcraft_ui_egui::saveas::FileType::Dxf);
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(false));
    app.run("ui.saveas", json!(null)).unwrap();
    assert_eq!(app.saveas.as_ref().unwrap().file_type, cadcraft_ui_egui::saveas::FileType::Dwg);
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(false));
    assert_eq!(suggested.lock().unwrap().as_slice(), ["Plan.dxf", "Plan.dwg"]);
    assert_eq!(app.ui.save_format, cadcraft_ui_egui::SaveFormat::Dwg);
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL, "cancelling the dialog writes nothing");
    cleanup(&path);
}

/// Once a save lost nothing the file has it all again, as after an undo. The user can make that save
/// under the same name too, and a script can.
#[test]
fn a_loss_agreed_to_is_asked_again_after_a_save_without_one() {
    let user = |app: &mut CadApp, _: &str| menus::activate(app, "qsave");
    let script = |app: &mut CadApp, _: &str| _ = app.session.execute("qsave", &json!({})).unwrap();
    let save_as = |app: &mut CadApp, path: &str| _ = app.session.execute("saveas", &json!({ "path": path })).unwrap();
    for (n, save) in [user, script, save_as as fn(&mut CadApp, &str)].into_iter().enumerate() {
        let (mut app, path) = opened(&format!("undone-{n}"), &[]);
        let add = |app: &mut CadApp| app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), unknown("MLINE")).unwrap();
        let h = add(&mut app);
        menus::activate(&mut app, "qsave");
        app.answer_save_loss(Choice::SaveAnyway);
        app.session.doc_mut().unwrap().remove_entity(h).unwrap();
        save(&mut app, &path.to_string_lossy());
        assert!(app.save_loss.is_none());
        add(&mut app);
        menus::activate(&mut app, "qsave");
        assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some("1 MLINE"), "{n}");
        cleanup(&path);
    }
}

/// A save that was not made leaves the file as it was, and the answer too.
#[test]
fn a_loss_agreed_to_is_not_asked_again_after_a_save_that_was_not_made() {
    use cadcraft_ui_egui::save_changed;
    let (mut app, path) = opened("unmade", &["MLINE"]);
    let changed = |bytes: &[u8]| std::fs::write(&path, bytes).unwrap();
    app.session.state_mut().unwrap().disk = Some(cadcraft_engine::disk_stamp::DiskStamp::of(ORIGINAL));
    changed(b"another program");
    menus::activate(&mut app, "qsave");
    app.answer_save_loss(Choice::SaveAnyway);
    assert!(app.save_changed.is_some());
    app.answer_save_changed(save_changed::Choice::Cancel);
    changed(ORIGINAL);
    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

/// DXF doesn't keep what is in the cells of a table either, so the question doesn't lead there.
#[test]
fn save_as_from_a_warning_about_a_table_keeps_the_default_format() {
    use cadcraft_ui_egui::saveas::FileType;
    set_dwg_compat_lost(|d, _| d.layers.by_name("TABLE").map(|_| ("table block".to_string(), 1)).into_iter().collect());
    for (types, summary, suggested) in [(&[][..], "1 table block", FileType::Dwg), (&["MLINE"][..], "1 MLINE, 1 table block", FileType::Dxf)] {
        let (mut app, path) = opened("table", types);
        app.run("layer.new", json!({ "name": "TABLE" })).unwrap();
        app.run("ui.saveformat", json!({ "format": "dwg" })).unwrap();
        menus::activate(&mut app, "qsave");
        assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some(summary));
        app.answer_save_loss(Choice::SaveAs);
        assert_eq!(app.saveas.as_ref().unwrap().file_type, suggested);
        cleanup(&path);
    }
}

/// Type names come from the file: however many, however long, the warning stays readable.
#[test]
fn a_hostile_list_of_types_is_capped() {
    let long = "X".repeat(5000);
    let many: Vec<String> = (0..50).map(|i| format!("{long}{i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (mut app, path) = opened("hostile", &refs);
    menus::activate(&mut app, "qsave");
    let s = app.save_loss.as_ref().unwrap().summary();
    assert!(s.chars().count() < 500, "{}", s.len());
    assert!(s.ends_with("42 more types"), "{s}");
    cleanup(&path);
}
