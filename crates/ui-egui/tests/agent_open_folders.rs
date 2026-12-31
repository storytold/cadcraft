//! An agent's OPEN in the window is read on a worker thread and added in a later frame. Both keep
//! to the agent folders that were in force when it was asked for; the user's own OPEN has no such
//! limit, nor has a file the person picks in the Open dialog.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Line, XrefStatus};
use cadcraft_engine::file_access::{AutomationRoots, confine, current};
use cadcraft_ui_egui::{CadApp, Services, menus};

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// Test drawings: one line, and where the file's text names a path, an xref `site` to it. A file
/// named `gone.dxf` reads only under agent folders, as if deleted before the user's own read.
fn read(bytes: &[u8], name: &str) -> Result<Drawing, String> {
    if name.ends_with("gone.dxf") && current().is_none() {
        return Err(format!("open: {name}: the file is gone"));
    }
    let mut d = Drawing::new_metric();
    d.model.push(Entity::new(Handle(0x60), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(50.0, 20.0, 0.0) })));
    let path = String::from_utf8_lossy(bytes).into_owned();
    if !path.is_empty() {
        d.blocks.insert("site".into(), Arc::new(Block { xref_path: Some(path), ..Block::new("site") }));
    }
    Ok(d)
}

/// A folder `agent` an agent may read, and beside it a drawing it may not.
fn folders(test: &str) -> (TempDir, Arc<AutomationRoots>, String) {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let dir = TempDir::new(&format!("agent-open-{test}"));
    let agent = Path::new(&dir.path_str("agent")).to_path_buf();
    std::fs::create_dir_all(&agent).unwrap();
    let roots = AutomationRoots::new(Some(&agent), None).unwrap().unwrap();
    let outside = dir.file("outside.dxf", "");
    (dir, roots, outside)
}

/// Wait for the drawings being read in the background, as later frames do: no folders in force.
fn settle(app: &mut CadApp) {
    let t = Instant::now();
    while app.opening.busy() && t.elapsed() < Duration::from_secs(10) {
        app.finish_opening();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.opening.busy());
}

fn site(app: &CadApp) -> Option<XrefStatus> {
    app.session.doc().ok()?.block("site").map(|b| b.xref_status)
}

#[test]
fn an_agents_open_reads_nothing_outside_its_folders() {
    let (dir, roots, outside) = folders("file");
    let mut app = CadApp::new(Session::new(), Services::default());
    let before = app.session.docs.len();
    // Neither is it told whether a file is there: a missing one stays in the recent files too.
    let missing = dir.path_str("missing.dxf");
    app.ui.recent_files = vec![missing.clone()];
    for path in [&outside, &missing] {
        confine(Some(&roots), || app.open_path(Path::new(path)));
        assert!(!app.opening.busy(), "{path} is refused before it is read");
    }
    settle(&mut app);
    assert_eq!(app.ui.recent_files, [missing]);
    assert_eq!(app.session.docs.len(), before, "the drawing did not open");
    assert!(app.session.log.iter().any(|l| l.contains("automation path rejected")), "and the refusal is said: {:?}", app.session.log);

    // The user opens the same file.
    app.open_path(Path::new(&outside));
    settle(&mut app);
    assert!(app.session.state().unwrap().path.as_deref().is_some_and(|p| p.ends_with("outside.dxf")));
}

#[test]
fn the_xrefs_of_an_agents_open_keep_to_its_folders() {
    let (dir, roots, outside) = folders("xref");
    let near = dir.file("agent/near.dxf", "");
    let (host, own) = (dir.file("agent/host.dxf", &outside), dir.file("agent/own.dxf", &near));
    let open = |path: &str, roots: Option<&Arc<AutomationRoots>>| {
        let mut app = CadApp::new(Session::new(), Services::default());
        confine(roots, || app.open_path(Path::new(path)));
        settle(&mut app);
        assert!(app.session.state().unwrap().path.as_deref().is_some_and(|p| p.ends_with(".dxf")), "{path} opened: {:?}", app.session.log);
        site(&app)
    };
    let left = open(&host, Some(&roots));
    assert!(left.is_some_and(|s| s != XrefStatus::Loaded), "the xref outside is not read: {left:?}");
    assert_eq!(open(&own, Some(&roots)), Some(XrefStatus::Loaded), "one inside is");
    assert_eq!(open(&host, None), Some(XrefStatus::Loaded), "and the user's own open reads both");
}

/// The user opens a drawing an agent's open is still reading, and the user's read of its own fails
/// after the agent's opened it: the drawing stays open and the user is told.
#[test]
fn a_failed_read_of_the_users_is_reported_after_an_agents_opened_the_drawing() {
    let (dir, roots, _) = folders("gone");
    let gone = dir.file("agent/gone.dxf", "");
    let mut app = CadApp::new(Session::new(), Services::default());
    confine(Some(&roots), || app.open_path(Path::new(&gone)));
    app.open_path(Path::new(&gone));
    // Both are done by the first look, which takes the agent's first.
    std::thread::sleep(Duration::from_millis(200));
    settle(&mut app);
    assert!(app.session.state().unwrap().path.as_deref().is_some_and(|p| p.ends_with("gone.dxf")), "the agent's open stays: {:?}", app.session.log);
    assert!(app.opening.has_failures(), "the user is told: {:?}", app.session.log);
    assert!(app.session.log.iter().any(|l| l.contains("the file is gone")));
}

/// An agent may ask for the Open dialog, but the person at the window answers it: a dialog that
/// blocks does so inside the agent's request, and the file is the person's choice.
#[test]
fn a_file_the_person_picks_opens_from_any_folder() {
    let (_dir, roots, outside) = folders("pick");
    let services = Services { pick_open: Some(Box::new(move || Some(outside.clone()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);
    confine(Some(&roots), || menus::activate(&mut app, "ui.open"));
    settle(&mut app);
    assert!(app.session.state().unwrap().path.as_deref().is_some_and(|p| p.ends_with("outside.dxf")), "{:?}", app.session.log);
}
