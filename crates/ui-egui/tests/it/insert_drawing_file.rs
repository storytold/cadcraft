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

/// Review of #4532: a file whose name is already a block here places that block, and says so in
/// the status bar and the answer; such a file that isn't there is an error.
#[test]
fn a_file_named_like_a_block_here_says_the_blocks_definition_is_placed() {
    install_reader();
    let dir = TempDir::new("insert-drawing-existing");
    let part = dir.file("part.dxf", b"0\nEOF\n");
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("ui.insert.drawing", json!({ "path": part })).unwrap();
    app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();

    let r = app.run("ui.insert.drawing", json!({ "path": part })).unwrap();
    assert_eq!(r["existing"], json!(true), "{r}");
    let shown = app.status.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(shown.contains("already a block"), "{shown}");
    let _ = app.session.input(Input::Cancel);

    let gone = dir.path_str("elsewhere/part.dxf");
    assert!(app.run("ui.insert.drawing", json!({ "path": gone })).is_err(), "a missing file of that name");
}

/// Review of #4532: from the menu, a file that can't be inserted leaves the reason in the status
/// bar (a UI command's error is not shown anywhere else).
#[test]
fn a_failure_from_the_menu_stays_in_the_status_bar() {
    install_reader();
    let dir = TempDir::new("insert-drawing-menu-error");
    let missing = dir.path_str("missing.dxf");
    let services = Services { pick_open: Some(Box::new(move || Some(missing.clone()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);
    menus::activate(&mut app, "ui.insert.drawing");
    assert!(app.status.as_ref().is_some_and(|(s, _)| !s.is_empty()), "the reason is shown");
    assert!(app.session.current_prompt().is_none(), "nothing is placed");
}

/// Review of #4532: a command started while an asynchronous file dialog was open is left running,
/// and the file is not inserted.
#[test]
fn a_command_started_during_the_file_dialog_is_left_running() {
    use std::{cell::RefCell, rc::Rc};
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    install_reader();
    let dir = TempDir::new("insert-drawing-deferred");
    let part = dir.file("part.dxf", b"0\nEOF\n");
    let answer: Rc<RefCell<Option<Done>>> = Rc::default();
    let slot = answer.clone();
    let services = Services {
        pick_open: Some(Box::new(|| None)),
        start_pick: Some(Box::new(move |_, done| *slot.borrow_mut() = Some(done))),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    menus::activate(&mut app, "ui.insert.drawing");
    app.session.start("line").unwrap();
    answer.borrow_mut().take().expect("the dialog was asked for")(Some(part.clone()));
    app.logic(&egui::Context::default());
    assert_eq!(app.session.active_command_id(), Some("line"), "{:?}", app.session.log);
    assert_eq!(inserts_of(&app, "part"), 0);
    assert!(app.session.doc().unwrap().block("part").is_none(), "nothing was imported");
}

/// Review of #4532: with parameters no dialog opens, and a file name a block can't have is
/// placed under one it can.
#[test]
fn parameters_never_open_the_dialog_and_odd_names_are_made_block_names() {
    install_reader();
    let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let o = opened.clone();
    let services = Services {
        pick_open: Some(Box::new(move || {
            o.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            None
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    assert!(app.run("ui.insert.drawing", json!({})).is_err());
    assert!(app.run("ui.insert.drawing", json!({ "path": 3 })).is_err());
    assert_eq!(opened.load(std::sync::atomic::Ordering::Relaxed), 0);

    let dir = TempDir::new("insert-drawing-names");
    let odd = dir.file("plan, v2=b.dxf", b"0\nEOF\n");
    let r = app.run("ui.insert.drawing", json!({ "path": odd })).unwrap();
    let name = r["block"].as_str().unwrap().to_string();
    app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    assert!(!name.contains([',', '=']) && inserts_of(&app, &name) == 1, "{name}: {:?}", app.session.log);
}

/// How many times the file dialog opened, and an app whose dialog answers `path` at once.
fn app_picking(path: String) -> (std::sync::Arc<std::sync::atomic::AtomicUsize>, CadApp) {
    let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let o = opened.clone();
    let services = Services {
        pick_open: Some(Box::new(move || {
            o.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(path.clone())
        })),
        ..Services::default()
    };
    (opened, CadApp::new(Session::new(), services))
}

/// Enter (or a right-click) after a placement asks for a file again; it used to ask for the name
/// of a block to type.
#[test]
fn repeating_the_placement_asks_for_a_file_again() {
    install_reader();
    let dir = TempDir::new("insert-drawing-repeat");
    let (opened, mut app) = app_picking(dir.file("part.dxf", b"0\nEOF\n"));
    menus::activate(&mut app, "ui.insert.drawing");
    app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    app.cmdline("");
    assert_eq!(opened.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert!(app.session.current_prompt().is_some_and(|p| p.accept.point), "{:?}", app.session.log);
    app.session.input(Input::Cancel).unwrap();
    // A plain INSERT still asks for its block's name.
    app.session.start("insert").unwrap();
    app.session.input(Input::Cancel).unwrap();
    app.cmdline("");
    assert_eq!(opened.load(std::sync::atomic::Ordering::Relaxed), 2);
}

/// Insert ▸ DWG Reference...: a picked file that can't be attached ends the command with the
/// reason in the status bar, and does not leave it asking for a file name to type.
#[test]
fn a_picked_reference_that_fails_says_why_and_ends() {
    install_reader();
    let dir = TempDir::new("insert-drawing-xattach");
    let (_, mut app) = app_picking(dir.path_str("missing.dwg"));
    menus::activate(&mut app, "xattach");
    assert!(app.session.current_prompt().is_none(), "{:?}", app.session.log);
    assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("missing.dwg")), "{:?}", app.status);
}

/// A drawing kept at survey coordinates, far from its base point, lands where the drawing is
/// clicked, not that far away from it.
#[test]
fn a_drawing_far_from_its_base_point_lands_at_the_click() {
    use cadcraft_engine::doc::Space;
    use cadcraft_engine::geom::Vec2 as P;
    let mut app = CadApp::new(Session::new(), Services::default());
    for (name, at) in [("far", 1_500_000.0), ("near", 0.0)] {
        app.session.execute("line", &json!({ "points": [[at, at], [at + 100.0, at + 50.0]] })).unwrap();
        let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        app.session.execute("block", &json!({ "name": name, "base": [0, 0], "handles": handles, "keep": "delete" })).unwrap();
        let dir = TempDir::new("insert-drawing-far");
        let file = dir.file(&format!("{name}.dxf"), b"0\nEOF\n");
        let r = app.run("ui.insert.drawing", json!({ "path": file })).unwrap();
        assert_eq!(r["byCorner"], json!(name == "far"), "{r}");
        app.session.input(Input::Point(P::new(10.0, 20.0))).unwrap();
        let b = app.session.doc().unwrap().extents(&Space::Model);
        assert!((b.min.x - 10.0).abs() < 1e-3 && (b.min.y - 20.0).abs() < 1e-3 && b.max.x < 200.0, "{name}: {b:?}");
        let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        app.session.execute("erase", &json!({ "handles": handles })).unwrap();
    }
}

/// Insert ▸ DWG Reference... asks for a file with the dialog only, a DWG as a DXF: never for its
/// name, not even when Enter repeats the command.
#[test]
fn a_picked_reference_never_asks_for_the_file_name() {
    install_reader();
    let dir = TempDir::new("insert-drawing-xattach-repeat");
    for name in ["site.dwg", "site2.dxf"] {
        let (opened, mut app) = app_picking(dir.file(name, b"0\nEOF\n"));
        menus::activate(&mut app, "xattach");
        app.session.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
        for _ in 0..8 {
            if !app.session.prompting() {
                break;
            }
            app.cmdline("");
        }
        assert_eq!(inserts_of(&app, name.split('.').next().unwrap()), 1, "{name}: {:?}", app.session.log);
        app.cmdline("");
        assert_eq!(opened.load(std::sync::atomic::Ordering::Relaxed), 2, "the dialog opens again");
        assert!(!app.session.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point), "{:?}", app.session.current_prompt());
    }
}
