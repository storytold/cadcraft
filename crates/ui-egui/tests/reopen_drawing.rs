//! Reopening a path selects the existing drawing, preserving edits, even across Finder events. A
//! hyperlink to another drawing opens it the same way.
#![cfg(not(target_arch = "wasm32"))]

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("cadcraft-reopen-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(Vec::new()), plot: None });
        Self(root)
    }

    fn drawing(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        // Synthetic input: the test reader returns an empty drawing for any bytes.
        std::fs::write(&path, b"0\nEOF\n").unwrap();
        path
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn app() -> CadApp {
    CadApp::new(Session::empty(), Services::default())
}

fn open(app: &mut CadApp, path: &Path) {
    app.open_path(path);
}

fn settle(app: &mut CadApp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.opening.busy() {
        app.finish_opening();
        assert!(Instant::now() < deadline, "background OPEN did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn reopening_dwg_and_dxf_preserves_edits_view_and_recent_files() {
    let files = Files::new();
    for name in ["检查井 成果.dwg", "管网 检测.dxf"] {
        let path = files.drawing(name);
        let mut app = app();
        open(&mut app, &path);
        settle(&mut app);
        app.run("circle", json!({"center": [1, 2], "radius": 3})).unwrap();
        let before = app.session.state().unwrap().clone();
        app.run("new", json!({})).unwrap();
        let count = app.session.docs.len();
        app.ui.start_tab = true;
        open(&mut app, &path);
        assert!(!app.opening.busy(), "an existing drawing must not be re-read");
        let after = app.session.state().unwrap();
        assert_eq!(after.uid, before.uid);
        assert_eq!(after.doc, before.doc);
        assert_eq!(after.view(), before.view());
        assert_eq!(after.undo.len(), before.undo.len());
        assert!(after.is_dirty());
        assert_eq!(app.session.docs.len(), count);
        assert!(!app.ui.start_tab);
        assert_eq!(app.ui.recent_files.first().map(String::as_str), path.to_str());
    }
}

#[test]
fn reopening_a_deleted_file_keeps_the_unsaved_drawing() {
    let files = Files::new();
    let path = files.drawing("deleted.dxf");
    let mut app = app();
    open(&mut app, &path);
    settle(&mut app);
    app.run("circle", json!({"center": [1, 2], "radius": 3})).unwrap();
    let uid = app.session.state().unwrap().uid;
    std::fs::remove_file(&path).unwrap();
    app.run("new", json!({})).unwrap();
    open(&mut app, &path);
    assert!(!app.opening.busy());
    assert_eq!(app.session.state().unwrap().uid, uid);
    assert!(app.session.state().unwrap().is_dirty());
}

#[test]
fn repeated_requests_while_loading_add_one_tab_per_file() {
    let files = Files::new();
    let first = files.drawing("first.dxf");
    let second = files.drawing("second.dwg");
    let mut app = app();
    open(&mut app, &first);
    open(&mut app, &first);
    open(&mut app, &second);
    open(&mut app, &first);
    settle(&mut app);
    assert_eq!(app.session.docs.len(), 2);
    assert!(app.session.docs.iter().any(|d| d.path.as_deref() == first.to_str()));
    assert!(app.session.docs.iter().any(|d| d.path.as_deref() == second.to_str()));
}

#[cfg(unix)]
#[test]
fn symlinks_share_both_pending_reads_and_existing_dirty_tabs() {
    let files = Files::new();
    let path = files.drawing("drawing.dxf");
    let alias = files.0.join("alias.dxf");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    let mut app = app();
    open(&mut app, &path);
    open(&mut app, &alias);
    settle(&mut app);
    assert_eq!(app.session.docs.len(), 1);
    app.run("circle", json!({"center": [1, 2], "radius": 3})).unwrap();
    let uid = app.session.state().unwrap().uid;
    app.run("new", json!({})).unwrap();
    open(&mut app, &alias);
    assert!(!app.opening.busy());
    assert_eq!(app.session.docs.len(), 2);
    assert_eq!(app.session.state().unwrap().uid, uid);
    assert!(app.session.state().unwrap().is_dirty());
}

#[test]
fn a_read_finishing_after_the_path_is_opened_keeps_existing_edits() {
    let files = Files::new();
    let path = files.drawing("pending.dxf");
    let mut app = app();
    open(&mut app, &path);
    // Simulate another OPEN/Save As assigning this path before the UI polls the background read.
    app.run("new", json!({})).unwrap();
    app.session.state_mut().unwrap().path = path.to_str().map(str::to_string);
    app.run("circle", json!({"center": [1, 2], "radius": 3})).unwrap();
    let uid = app.session.state().unwrap().uid;
    settle(&mut app);
    assert_eq!(app.session.docs.len(), 1);
    assert_eq!(app.session.state().unwrap().uid, uid);
    assert!(app.session.state().unwrap().is_dirty());
    assert_eq!(app.session.doc().unwrap().entity_count(), 1);
}

/// The place a link names is shown in the drawing it leads to, once that is read: not in the one
/// the link is in, and not later on when the file was not there.
#[test]
fn a_link_to_a_drawing_shows_its_place_there() {
    use egui_kittest::kittest::Queryable;
    let files = Files::new();
    let plan = files.drawing("plan.dxf");
    let mut app = app();
    open(&mut app, &plan);
    settle(&mut app);
    app.ui.start_tab = false;
    let [h, h2] = [("site.dxf", "Layout1"), ("other.dxf", "Layout2")].map(|(url, place)| {
        let h = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        app.run("hyperlink", json!({ "handles": [h], "url": url, "location": place })).unwrap();
        h
    });
    let mut w = egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(|ui, app: &mut CadApp| app.ui(ui), app);
    // Agrees to open the link; the drawing is being read then.
    let agree = |w: &mut egui_kittest::Harness<'_, CadApp>, h: &serde_json::Value| {
        w.state_mut().session.active = 0;
        w.state_mut().run("select", json!({ "handles": [h] })).unwrap();
        cadcraft_ui_egui::menus::activate(w.state_mut(), "hyperlink.open");
        w.run_steps(3);
        w.get_by_label("Open").click();
        w.run_steps(3);
    };
    let follow = |w: &mut egui_kittest::Harness<'_, CadApp>| {
        agree(w, &h);
        settle(w.state_mut());
    };
    let site = files.0.join("site.dxf");
    follow(&mut w);
    assert_eq!(w.state().session.docs.len(), 1, "there is no such file yet");
    files.drawing("site.dxf");
    open(w.state_mut(), &site);
    settle(w.state_mut());
    assert_eq!((w.state().session.docs.len(), w.state().session.space().layout()), (2, None));
    // Open already: shown as it is, and its place.
    follow(&mut w);
    assert_eq!((w.state().session.docs.len(), w.state().session.space().layout()), (2, Some("Layout1")));
    w.state_mut().run("close", json!({})).unwrap();
    assert_eq!(w.state().session.docs.len(), 1);
    follow(&mut w);
    assert_eq!((w.state().session.docs.len(), w.state().session.space().layout()), (2, Some("Layout1")));
    w.state_mut().session.active = 0;
    assert_eq!(w.state().session.space().layout(), None, "the drawing the link is in stays as it was");

    // Given up, the link asks for nothing later on.
    let plain =
        |w: &egui_kittest::Harness<'_, CadApp>| w.state().session.docs.iter().map(|d| d.space.layout().map(str::to_string)).collect::<Vec<_>>();
    w.state_mut().session.active = 1;
    w.state_mut().run("close", json!({})).unwrap();
    agree(&mut w, &h);
    assert!(w.state_mut().cancel_opening());
    open(w.state_mut(), &site);
    settle(w.state_mut());
    assert_eq!(plain(&w), [None, None]);
    w.state_mut().run("close", json!({})).unwrap();
    // Opened by other means while a read of it still runs: the place is shown there, not lost with the read.
    open(w.state_mut(), &site);
    w.state_mut().run("new", json!({})).unwrap();
    w.state_mut().session.state_mut().unwrap().path = site.to_str().map(str::to_string);
    agree(&mut w, &h);
    w.state_mut().cancel_opening();
    assert_eq!(plain(&w), [None, Some("Layout1".to_string())]);
    w.state_mut().run("close", json!({})).unwrap();
    // Two links one after the other: each drawing shows its own place, also when both are ready in
    // one pass. A read can be late, so that is tried until it happens.
    files.drawing("other.dxf");
    let at_once = (1..=10).any(|i| {
        agree(&mut w, &h);
        agree(&mut w, &h2);
        std::thread::sleep(Duration::from_millis(20 * i * i));
        let before = w.state().session.docs.len();
        w.state_mut().finish_opening();
        let at_once = w.state().session.docs.len() == before + 2;
        settle(w.state_mut());
        // Reads that end in two passes can come in either order.
        for (name, layout) in [("site.dxf", "Layout1"), ("other.dxf", "Layout2")] {
            let shown = w.state().session.docs.iter().find(|d| d.path.as_ref().is_some_and(|p| p.ends_with(name)));
            assert_eq!(shown.and_then(|d| d.space.layout()), Some(layout), "{name}");
        }
        assert_eq!(plain(&w).len(), 3);
        for _ in 0..2 {
            w.state_mut().session.active = 1;
            w.state_mut().run("close", json!({})).unwrap();
        }
        at_once
    });
    assert!(at_once, "the two reads never ended in one pass");
}
