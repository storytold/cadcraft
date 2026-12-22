//! Insert ▸ Drawing File... (and the Blocks palette's button of the same name): the file picked is
//! placed in the drawing as a block named after it, at the point picked on the drawing.

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use cadcraft_ui_egui::{CadApp, Services, menus};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

/// A reader that accepts any file (the same one other tests in this binary install, so whichever
/// is installed first, reading works the same).
fn install_reader() {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Ok(cadcraft_engine::doc::Drawing::new_metric()),
        write: |_, _| Ok(b"0\nSECTION\n0\nENDSEC\n0\nEOF\n".to_vec()),
        plot: None,
    });
}

fn inserts_of(app: &CadApp, name: &str) -> usize {
    let d = app.session.doc().unwrap();
    d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == name)).count()
}

/// The menu item asks for the file, then for the insertion point only: a path with spaces is one
/// answer, and the block is named after the file.
#[test]
fn a_picked_drawing_file_is_placed_where_the_drawing_is_clicked() {
    install_reader();
    let dir = TempDir::new("insert-drawing-file");
    let part = dir.file("pezzo uno.dxf", b"0\nEOF\n");
    let picked = part.clone();
    let services = Services { pick_open: Some(Box::new(move || Some(picked.clone()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);

    menus::activate(&mut app, "ui.insert.drawing");
    assert!(app.session.current_prompt().is_some_and(|p| p.accept.point), "waits for the insertion point: {:?}", app.session.log);
    app.session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(app.session.current_prompt().is_none(), "nothing more is asked: {:?}", app.session.log);
    assert_eq!(inserts_of(&app, "pezzo uno"), 1, "{:?}", app.session.log);
}

/// The automation form takes the path instead of the picker, and a file that can't be read is an
/// error, not a silent nothing.
#[test]
fn the_path_form_places_the_file_and_reports_a_missing_one() {
    install_reader();
    let dir = TempDir::new("insert-drawing-path");
    let part = dir.file("part.dxf", b"0\nEOF\n");
    let mut app = CadApp::new(Session::new(), Services::default());

    let r = app.run("ui.insert.drawing", json!({ "path": part }));
    assert_eq!(r.ok().and_then(|v| v.get("block").and_then(Value::as_str).map(str::to_string)).as_deref(), Some("part"));
    app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    assert_eq!(inserts_of(&app, "part"), 1);

    let missing = dir.path_str("missing.dxf");
    assert!(app.run("ui.insert.drawing", json!({ "path": missing })).is_err());
}
