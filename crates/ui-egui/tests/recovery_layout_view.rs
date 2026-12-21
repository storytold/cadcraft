//! A drawing saved on a layout tab, opened by OPEN and by Drawing Recovery, seen through the native
//! first frame: the tab the file marks current is shown, the layout's sheet view read from the file
//! is kept on that frame, not replaced by a fit of the extents, and a layout with no sheet view is
//! fitted on it, when the canvas size is known. Each test runs one frame as a native launch does
//! (`before_input`, `logic`, then the UI pass that paints the canvas) on a headless context.
//! SAVEFILEPATH and the file reader (`set_io`, which keeps the first hooks it is given) are
//! process-wide, so this has its own test binary and one reader for all of its tests.

#[path = "support/temp_dir.rs"]
mod temp_dir;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Layout, Line, Space, Viewport};
use cadcraft_engine::geom::Vec3;
use cadcraft_ui_egui::{CadApp, Services};
use std::time::{Duration, Instant};
use temp_dir::TempDir;

/// The sheet view a drawing saved on layout B holds: the centre and height typed into its viewport.
const SHEET_CENTER: (f64, f64) = (30.0, 20.0);
const SHEET_HEIGHT: f64 = 60.0;
/// The ends of a visible line on layout A, which a drawing with no sheet view fits on its first frame.
const LINE: [(f64, f64); 2] = [(10.0, 10.0), (40.0, 25.0)];

/// The reader for every test here. A file whose bytes start with "sheet" is saved on layout B, its
/// current layout, with a sheet viewport on it; any other file is saved on layout A, which has no
/// sheet view and holds the visible line.
fn read(bytes: &[u8], _name: &str) -> Result<Drawing, String> {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1), Layout::new("B", 2)].into();
    d.header.set_i64("TILEMODE", 0);
    if bytes.starts_with(b"sheet") {
        d.active_layout = Some("B".into());
        let center = Vec3::new(SHEET_CENTER.0, SHEET_CENTER.1, 0.0);
        let vp = Viewport { center, width: 90.0, height: SHEET_HEIGHT, id: 1, ..Viewport::default() };
        d.add(&Space::Paper("B".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    } else {
        let [a, b] = LINE;
        let line = Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Line(line)).unwrap();
    }
    Ok(d)
}

fn install_io() {
    set_io(IoHooks { read, write: |_, _| Ok(b"0\nEOF\n".to_vec()), plot: None });
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    ctx
}

/// One frame as a native launch paints it: the frame's root values, the logic pass, then the UI.
fn first_frame(app: &mut CadApp, ctx: &egui::Context) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(0.0),
        ..Default::default()
    };
    app.before_input(ctx);
    app.logic(ctx);
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear(); // no renderer here
}

/// Wait for a drawing read in the background (as the desktop build reads OPEN's file).
fn settle(app: &mut CadApp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.opening.busy() {
        app.finish_opening();
        assert!(Instant::now() < deadline, "background OPEN did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The shown view's centre and height.
fn shown_view(app: &CadApp) -> ((f64, f64), f64) {
    let v = app.session.state().unwrap().view();
    ((v.center.x, v.center.y), v.height)
}

/// After the first frame: the canvas was drawn and took its first-frame fit, and the shown tab is
/// layout B with the sheet view the file holds.
fn assert_sheet_view_on_first_frame(app: &CadApp) {
    assert!(app.canvas.rect.is_some(), "the canvas was drawn on the first frame");
    assert!(!app.canvas.zoom_pending, "the first frame did not fit over the sheet view");
    assert_eq!(app.session.state().unwrap().space, Space::Paper("B".into()));
    let ((x, y), height) = shown_view(app);
    assert!((x - SHEET_CENTER.0).abs() < 1e-6 && (y - SHEET_CENTER.1).abs() < 1e-6 && (height - SHEET_HEIGHT).abs() < 1e-6, "{x} {y} {height}");
}

/// After the first frame: the canvas was drawn and fitted the visible line on layout A, so both
/// ends of the line lie inside the view at the canvas's aspect.
fn assert_line_fitted_on_first_frame(app: &CadApp) {
    let rect = app.canvas.rect.expect("the canvas was drawn on the first frame");
    assert!(!app.canvas.zoom_pending, "the first frame fitted the layout");
    assert_eq!(app.session.state().unwrap().space, Space::Paper("A".into()));
    let ((cx, cy), height) = shown_view(app);
    let half_h = height / 2.0;
    let half_w = half_h * f64::from(rect.width()) / f64::from(rect.height());
    for (x, y) in LINE {
        assert!((x - cx).abs() <= half_w && (y - cy).abs() <= half_h, "({x}, {y}) is outside the view {cx} {cy} {height}");
    }
}

#[test]
fn opening_a_drawing_saved_on_a_layout_shows_its_sheet_view_on_the_first_frame() {
    install_io();
    let dir = TempDir::new("layout-first-frame-open");
    let path = dir.file("Sheet.dxf", b"sheet\nEOF\n");
    let mut app = CadApp::new(Session::empty(), Services::default());
    // The desktop path: the drawing is read on a worker, then finished on a frame.
    app.open_path(std::path::Path::new(&path));
    settle(&mut app);
    let ctx = context();
    first_frame(&mut app, &ctx);
    assert_sheet_view_on_first_frame(&app);
}

#[test]
fn recovering_a_layout_drawing_keeps_a_read_sheet_view_and_fits_a_derived_one() {
    install_io();
    let dir = std::env::temp_dir().join(format!("cadcraft-recovery-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Sheet.dxf_1-a_3.sv$"), b"sheet\nEOF\n").unwrap();
    std::fs::write(dir.join("Plain.dxf_1-a_4.sv$"), b"plain\nEOF\n").unwrap();

    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(&dir);
    assert_eq!(app.recovery.items.len(), 2);
    let ctx = context();
    for (name, sheet) in [("Sheet.dxf", true), ("Plain.dxf", false)] {
        let i = app.recovery.items.iter().position(|r| r.drawing == name).unwrap();
        app.recover_item(i).unwrap();
        assert_eq!(app.canvas.zoom_pending, !sheet, "{name}");
        // A fresh witness for this frame: the canvas is drawn on it.
        app.canvas.rect = None;
        first_frame(&mut app, &ctx);
        if sheet {
            assert_sheet_view_on_first_frame(&app);
        } else {
            assert_line_fitted_on_first_frame(&app);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
