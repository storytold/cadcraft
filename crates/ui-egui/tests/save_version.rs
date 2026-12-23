//! The default save version (#421): File > Default Save Format > Version …, kept in the
//! preferences, applied by the Save dialog to every drawing, an opened one too (#3213).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, set_io, set_write_as};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::{Value, json};

fn picked() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cadcraft-ui-save-version-{}.dxf", std::process::id()))
}

/// A writer that records the version and binary flag it was asked for instead of a drawing.
fn with_options(_: &Drawing, _: &str, o: &SaveAs) -> Result<Vec<u8>, String> {
    Ok(format!("{}|{}", o.version.map(|v| v.year()).unwrap_or("-"), o.binary).into_bytes())
}

/// The default save version is offered to every drawing by the Save As dialog (#3213), written by
/// its Save… and by an untitled QSAVE (in the default format), and kept in the preferences.
#[test]
fn default_save_version_applies_to_new_drawings_and_persists() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"plain".to_vec()), plot: None });
    set_write_as(with_options);
    let services = Services { pick_save: Some(Box::new(|_: &str| Some(picked().to_string_lossy().to_string()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);
    assert_eq!(app.run("ui.saveversion", json!({})).ok(), Some(json!({ "saveVersion": "2018" })), "2018 by default");
    assert!(app.run("ui.saveversion", json!({ "version": "2005" })).is_err());
    assert_eq!(app.run("ui.saveversion", json!({ "version": 2010 })).ok(), Some(json!({ "saveVersion": "2010" })));

    // The Save As dialog offers an untitled drawing's default version, and its Save... runs the
    // picker and saves in it …
    app.run("ui.saveas", Value::Null).unwrap();
    assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(true));
    assert_eq!(std::fs::read(picked()).unwrap(), b"2010|false");
    // … and a drawing that has a file too: the dialog starts from the version picked since
    // (#3213) …
    app.run("ui.saveversion", json!({ "version": 2000 })).unwrap();
    let said = app.session.log.last().cloned().unwrap_or_default();
    assert!(said.starts_with("Save As and Export will write DXF and DWG files as version"), "{said}");
    app.run("ui.saveas", Value::Null).unwrap();
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(true));
    assert_eq!(std::fs::read(picked()).unwrap(), b"2000|false");
    // … while Save keeps the file's version.
    app.run("qsave", json!({})).unwrap();
    assert_eq!(std::fs::read(picked()).unwrap(), b"plain");
    let _ = std::fs::remove_file(picked());

    // QSAVE of an untitled drawing (the picker alone), DXF being the default format: a name
    // typed with `.dwg` is saved as DWG, as the picker's file type says …
    let untitled_save = |name: String| {
        let picked = std::env::temp_dir().join(name);
        let answer = picked.to_string_lossy().to_string();
        let services = Services { pick_save: Some(Box::new(move |_: &str| Some(answer.clone()))), ..Services::default() };
        let mut untitled = CadApp::new(Session::new(), services);
        untitled.start("qsave");
        picked
    };
    let dwg = untitled_save(format!("cadcraft-ui-save-version-{}.dwg", std::process::id()));
    assert!(dwg.exists(), "saved as {dwg:?}");
    assert!(!dwg.with_extension("dwg.dxf").exists(), "not renamed to DXF");
    let _ = std::fs::remove_file(&dwg);
    // … while a name with another extension gets the default format's.
    let other = untitled_save(format!("cadcraft-ui-save-version-{}.v2", std::process::id()));
    let written = other.with_extension("v2.dxf");
    assert!(written.exists() && !other.exists(), "saved as {written:?}");
    let _ = std::fs::remove_file(&written);

    // Menu items, preferences (bad values ignored) and resetting the palettes.
    app.start("ui.saveversion.2004");
    assert_eq!(app.ui.save_version, "2004");
    let mut b = CadApp::new(Session::empty(), Services::default());
    b.load_prefs(&app.prefs_json());
    assert_eq!(b.ui.save_version, "2004");
    b.load_prefs(r#"{"saveVersion": "R14"}"#);
    assert_eq!(b.ui.save_version, "2004");
    b.start("ui.resetpalettes");
    assert_eq!(b.ui.save_version, "2004");
}

/// The default save format (#2199) is what Save As suggests for an opened DWG or DXF too, as
/// AutoCAD's Options > Open and Save > "Save as" does; Save keeps the opened file.
#[test]
fn default_save_format_applies_to_opened_drawings() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"plain".to_vec()), plot: None });
    set_write_as(with_options);
    let dir = std::env::temp_dir().join(format!("cadcraft-ui-save-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let suggested = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (seen, to) = (suggested.clone(), dir.clone());
    let pick = move |name: &str| {
        seen.lock().unwrap().push(name.to_string());
        Some(to.join(name).to_string_lossy().to_string())
    };
    let mut app = CadApp::new(Session::empty(), Services { pick_save: Some(Box::new(pick)), ..Services::default() });
    for (opened, format, expected) in
        [("Plan.dwg", "dxf", "Plan.dxf"), ("Plan.DXF", "dwg", "Plan.dwg"), ("Plan.dxf", "dxf", "Plan.dxf"), ("Sheet.dwt", "dwg", "Sheet.dwg")]
    {
        let file = dir.join(opened);
        std::fs::write(&file, b"0\nEOF\n").unwrap();
        app.run("open", json!({ "path": file.to_string_lossy() })).unwrap();
        app.run("ui.saveformat", json!({ "format": format })).unwrap();
        // the picker's path decides the format, so the echo promises only the suggestion
        let echo = format!("Save As will suggest {}", format.to_ascii_uppercase());
        assert_eq!(app.session.log.last(), Some(&echo), "{opened} with {format}");
        // Save As opens its dialog on the default format; Save there opens the picker.
        app.run("ui.saveas", Value::Null).unwrap();
        assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(true), "{opened} with {format}");
        assert_eq!(suggested.lock().unwrap().last().map(String::as_str), Some(expected), "{opened} with {format}");
        let path = app.session.state().unwrap().path.clone().unwrap_or_default();
        assert!(path.ends_with(expected), "{opened}: saved as {path}");
        assert!(dir.join(expected).exists());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_deferred_qsave_keeps_the_format_the_picker_requested() {
    use std::{cell::RefCell, rc::Rc};
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"plain".to_vec()), plot: None });
    set_write_as(with_options);
    let answer: Rc<RefCell<Option<Done>>> = Rc::default();
    let slot = answer.clone();
    let services = Services {
        pick_save: Some(Box::new(|_| None)),
        start_pick: Some(Box::new(move |pick, done| {
            assert_eq!(pick, cadcraft_ui_egui::Pick::Save("Drawing1.dxf".into()));
            *slot.borrow_mut() = Some(done);
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    app.start("qsave");
    app.run("ui.saveformat", json!({ "format": "dwg" })).unwrap();
    // Answered with no extension, so the format decides it: the one asked for when the picker
    // opened (DXF), not the default changed while it was open (DWG).
    let named = std::env::temp_dir().join(format!("cadcraft-deferred-format-{}", std::process::id()));
    let path = named.with_extension("dxf");
    let wrong = named.with_extension("dwg");
    std::fs::write(&wrong, b"keep").unwrap();
    answer.borrow_mut().take().unwrap()(Some(named.to_string_lossy().into_owned()));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    assert_eq!(app.session.state().unwrap().path.as_deref(), path.to_str());
    assert_eq!(std::fs::read(&wrong).unwrap(), b"keep");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(wrong).unwrap();
}

/// While BEDIT is open the dialog starts from the default save version: neither the drawing's
/// version nor one a SAVEAS just wrote replaces it (#3213).
#[test]
fn save_as_in_the_block_editor_starts_from_the_default_version() {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"plain".to_vec()), plot: None });
    set_write_as(with_options);
    let mut app = CadApp::new(Session::new(), Services::default());
    let mut drawing = cadcraft_doc::Drawing::new_metric();
    drawing.header.set_str("ACADVER", "AC1015");
    app.session.open_drawing(drawing, "plan.dxf", Some("plan.dxf".into()));
    app.run("bedit", json!({ "name": "Door", "create": true })).unwrap();
    app.run("ui.saveversion", json!({ "version": 2004 })).unwrap();
    assert_eq!(cadcraft_ui_egui::saveas::SaveAsState::for_app(&app).version, cadcraft_ui_egui::SaveVersion::R2004);
    let dir = std::env::temp_dir().join(format!("cadcraft-saveas-bedit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    app.run("saveas", json!({ "path": dir.join("saved.dxf"), "version": 2018 })).unwrap();
    assert!(app.session.state().unwrap().block_editor().is_some());
    cadcraft_ui_egui::saveas::open(&mut app);
    assert_eq!(app.saveas.as_ref().unwrap().version, cadcraft_ui_egui::SaveVersion::R2004);
    std::fs::remove_dir_all(dir).unwrap();
}
