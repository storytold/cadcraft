use std::cell::RefCell;
use std::rc::Rc;

use cadcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::Services;

/// An app whose file picker answers `answer` and records every name it was offered.
fn app_with_picker(answer: Option<String>) -> (CadApp, Rc<RefCell<Vec<String>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&asked);
    let services = Services {
        pick_open: None,
        pick_save: Some(Box::new(move |name: &str| {
            log.borrow_mut().push(name.to_string());
            answer.clone()
        })),
        ..Services::default()
    };
    (CadApp::new(Session::new(), services), asked)
}

/// Save As opens the dialog, not the picker, on the default save format and version (for an opened
/// drawing too, #2199, #3213), and its choices become the `saveas` parameters.
#[test]
fn save_as_opens_the_dialog_with_the_default_format_and_version() {
    let (mut app, asked) = app_with_picker(Some("x.dxf".into()));
    app.start("ui.saveas");
    assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
    assert!(asked.borrow().is_empty(), "the picker waits for Save...");
    let st = app.saveas.clone().unwrap();
    assert_eq!((st.file_type, st.version, st.binary), (FileType::Dxf, SaveVersion::R2018, false));
    // A drawing opened as a 2000 DWG, with DWG 2004 as the default save format.
    app.ui.save_format = crate::SaveFormat::Dwg;
    app.ui.save_version = "2004".into();
    let mut d = cadcraft_doc::Drawing::new_metric();
    d.header.set_str("ACADVER", "AC1015");
    app.session.open_drawing(d, "plan.dwg", Some("/tmp/plan.dwg".into()));
    open(&mut app);
    let st = app.saveas.clone().unwrap();
    assert_eq!((st.file_type, st.version), (FileType::Dwg, SaveVersion::R2004));
    assert_eq!(st.suggested_name("plan.dwg"), "plan.dwg");
    // The version picked in the dialog is the one written, not the default.
    let st = SaveAsState { version: SaveVersion::R2000, ..st };
    assert_eq!(st.params("/tmp/plan.dwg"), json!({ "path": "/tmp/plan.dwg", "version": "2000" }));
    // With DXF as the default, the same DWG is offered as DXF in the default version.
    app.ui.save_format = crate::SaveFormat::Dxf;
    open(&mut app);
    let st = app.saveas.clone().unwrap();
    assert_eq!((st.file_type, st.version), (FileType::Dxf, SaveVersion::R2004));
    // A template from a file is offered in the default format too, as upstream's Save As does.
    app.session.open_drawing(cadcraft_doc::Drawing::new_metric(), "base.dwt", Some("/tmp/base.dwt".into()));
    open(&mut app);
    assert_eq!(app.saveas.as_ref().map(|s| s.file_type), Some(FileType::Dxf));
}

/// Choices that don't go together settle (binary is for DXF), images and templates carry no
/// version, and the chosen extension is always the one written.
#[test]
fn choices_settle_and_become_saveas_parameters() {
    let mut st = SaveAsState { drawing_uid: None, file_type: FileType::Dwg, version: SaveVersion::R2004, binary: true };
    st.settle();
    assert!(!st.binary, "binary is for DXF");
    assert_eq!(st.params("a.dwg"), json!({ "path": "a.dwg", "version": "2004" }));
    // Images and templates carry no version.
    let st = SaveAsState { drawing_uid: None, file_type: FileType::Pdf, version: SaveVersion::R2018, binary: true };
    assert_eq!(st.params("a.pdf"), json!({ "path": "a.pdf" }));
    let st = SaveAsState { file_type: FileType::Dwt, ..st };
    assert_eq!(st.params("a.dwt"), json!({ "path": "a.dwt" }));
    let st = SaveAsState { drawing_uid: None, file_type: FileType::Dxf, version: SaveVersion::R2004, binary: true };
    assert_eq!(st.params("a.dxf"), json!({ "path": "a.dxf", "version": "2004", "binary": true }));
    assert_eq!(st.suggested_name("Plan.dwg"), "Plan.dxf");
    assert_eq!(st.suggested_name(""), "Drawing.dxf");
    assert_eq!(FileType::from_ext(".DWG"), Some(FileType::Dwg));
    assert_eq!(with_extension("/tmp/plan", "dxf"), "/tmp/plan.dxf");
    assert_eq!(with_extension("/tmp/plan.DXF", "dxf"), "/tmp/plan.DXF");
    assert_eq!(with_extension("/tmp/plan.dwg", "dxf"), "/tmp/plan.dwg.dxf", "the chosen type is the type written");
    // JPEG: `.jpg` and `.jpeg` both name it, and either picked name is kept.
    assert_eq!(FileType::from_ext("jpg"), Some(FileType::Jpeg));
    assert_eq!(FileType::from_ext(".JPEG"), Some(FileType::Jpeg));
    let jpeg = SaveAsState { file_type: FileType::Jpeg, ..st.clone() };
    assert_eq!(jpeg.suggested_name("Plan.dwg"), "Plan.jpg");
    assert_eq!(jpeg.params("a.jpg"), json!({ "path": "a.jpg" }));
    assert_eq!(with_extension("/tmp/plan.jpg", "jpg"), "/tmp/plan.jpg");
    assert_eq!(with_extension("/tmp/plan.JPEG", "jpg"), "/tmp/plan.JPEG");
    assert_eq!(with_extension("/tmp/plan.png", "jpg"), "/tmp/plan.png.jpg");
    assert_eq!(with_extension("/tmp/plan.jpeg", "png"), "/tmp/plan.jpeg.png");
    assert!(SaveVersion::ALL.iter().all(|v| version_label(*v).starts_with("AutoCAD ")));
}

/// The picker confirms replacing the file it returns, not the one with the extension added: when
/// that one already exists, Save As refuses (the dialog stays, the reason is on the command line)
/// and leaves it untouched; the picked file itself, or a new name, saves.
#[test]
fn an_existing_file_the_picker_did_not_confirm_is_not_replaced() {
    let dir = std::env::temp_dir().join(format!("cadcraft-saveas-dest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let picked = dir.join("plan.dwg").to_string_lossy().to_string();
    let other = dir.join("plan.dwg.pdf");
    std::fs::write(&other, b"keep").unwrap();
    assert!(destination(&picked, "pdf").is_err_and(|e| e.contains("already exists")));
    assert_eq!(destination(&picked, "dwg").as_deref(), Ok(picked.as_str()), "the picked file was confirmed");
    assert_eq!(destination(&picked, "dxf"), Ok(format!("{picked}.dxf")), "a new file");
    let (mut app, _) = app_with_picker(Some(picked.clone()));
    app.start("ui.saveas");
    app.saveas = Some(SaveAsState {
        drawing_uid: app.session.state().ok().map(|s| s.uid),
        file_type: FileType::Pdf,
        version: SaveVersion::R2018,
        binary: false,
    });
    assert_eq!(save(&mut app), Some(false));
    assert_eq!(std::fs::read(&other).unwrap(), b"keep");
    assert!(app.session.log.last().is_some_and(|l| l.contains("already exists")), "{:?}", app.session.log.last());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Save… offers the picker a name with the chosen extension and keeps the dialog when it is
/// cancelled; without a picker the command line says how to save.
#[test]
fn save_asks_the_picker_with_the_chosen_type_and_keeps_the_dialog_when_cancelled() {
    let (mut app, asked) = app_with_picker(None);
    open(&mut app);
    if let Some(st) = app.saveas.as_mut() {
        st.file_type = FileType::Svg;
    }
    assert_eq!(save(&mut app), Some(false));
    assert_eq!(*asked.borrow(), vec!["Drawing1.svg".to_string()]);
    // Without a picker the command line says how to save.
    let mut app = CadApp::new(Session::new(), Services::default());
    assert_eq!(save(&mut app), None);
    assert!(app.session.log.iter().any(|l| l.contains("no file dialog")));
}

/// QSAVE of a drawing with no file skips the dialog: the close prompt's Save must finish at once.
#[test]
fn qsave_of_an_untitled_drawing_goes_straight_to_the_picker() {
    let (mut app, asked) = app_with_picker(None);
    app.start("qsave");
    assert_eq!(*asked.borrow(), vec!["Drawing1.dxf".to_string()]);
    assert!(app.ui.dialog.is_none());
}

#[test]
fn save_as_choices_are_not_applied_to_another_drawing() {
    let (mut app, asked) = app_with_picker(None);
    open(&mut app);
    app.session.open_drawing(cadcraft_doc::Drawing::new_metric(), "other.dxf", None);
    assert_eq!(save(&mut app), Some(false));
    assert!(asked.borrow().is_empty(), "do not bind the picker to the other drawing");
    let ctx = egui::Context::default();
    let mut visible = true;
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| dialog(&mut app, &ctx, &mut visible));
    output.textures_delta.clear();
    assert!(!visible);
    assert!(app.saveas.is_none());
}

/// The dialog draws for every file type and keeps the choice across frames.
#[test]
fn the_dialog_renders_its_choices() {
    let (mut app, _) = app_with_picker(None);
    for ft in FileType::ALL {
        open(&mut app);
        if let Some(st) = app.saveas.as_mut() {
            st.file_type = ft;
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
        for _ in 0..2 {
            let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
            output.textures_delta.clear();
        }
        assert_eq!(app.ui.dialog.as_deref(), Some("saveas"), "{ft:?}");
        assert_eq!(app.saveas.as_ref().map(|s| s.file_type), Some(ft));
    }
}
