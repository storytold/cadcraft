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
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Layer, Layout, Line, Space, Viewport};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::json;
use std::time::{Duration, Instant};
use temp_dir::TempDir;

/// The sheet view a drawing saved on layout B holds: the centre and height typed into its viewport.
const SHEET_CENTER: (f64, f64) = (30.0, 20.0);
const SHEET_HEIGHT: f64 = 60.0;
/// The ends of a visible line on layout A, which a drawing with no sheet view fits on its first frame.
const LINE: [(f64, f64); 2] = [(10.0, 10.0), (40.0, 25.0)];

/// A line far from the visible one, and one no view can hold.
const FAR: (f64, f64) = (1e5, 1e5);
const TOO_WIDE: f64 = 1e308;

/// The reader for every test here. A file whose bytes start with "sheet" is saved on layout B, its
/// current layout, with a sheet viewport on it; any other file is saved on layout A, which has no
/// sheet view and holds the visible line. "far" adds a line `FAR` away on a turned-off layer of A,
/// "wide" a Model line no view holds (so OPEN's Model fit is refused), and "widemodel" is that
/// drawing saved on Model (`$TILEMODE` 1).
fn read(bytes: &[u8], _name: &str) -> Result<Drawing, String> {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("A", 1), Layout::new("B", 2)].into();
    d.header.set_i64("TILEMODE", i64::from(bytes.starts_with(b"widemodel") || bytes == b"model"));
    if bytes == b"model" || bytes == b"sheet-model" {
        d.header.set_saved_view(Vec2::new(1.0, 2.0), 10.0);
        let line = Line { a: Vec3::new(1000.0, 20.0, 0.0), b: Vec3::new(1900.0, 80.0, 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
    }
    d.layers.push(Layer { name: "Off".into(), on: false, ..Default::default() });
    if bytes.starts_with(b"wide") {
        let span = Line { a: Vec3::new(-TOO_WIDE, 0.0, 0.0), b: Vec3::new(TOO_WIDE, 0.0, 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(span)).unwrap();
    }
    if bytes.starts_with(b"sheet") {
        d.active_layout = Some("B".into());
        let center = Vec3::new(SHEET_CENTER.0, SHEET_CENTER.1, 0.0);
        let vp = Viewport { center, width: 90.0, height: SHEET_HEIGHT, id: 1, ..Viewport::default() };
        d.add(&Space::Paper("B".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    } else {
        let [a, b] = LINE;
        let line = Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Line(line)).unwrap();
        if bytes.starts_with(b"far") {
            let far = Line { a: Vec3::new(FAR.0, FAR.1, 0.0), b: Vec3::new(FAR.0 + 1.0, FAR.1, 0.0) };
            d.add(&Space::Paper("A".into()), Common { layer: "Off".into(), ..Common::default() }, EntityKind::Line(far)).unwrap();
        }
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

fn zoom_on_open() -> CadApp {
    install_io();
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.run("options", json!({"ZOOMONOPEN": 1})).unwrap();
    // Much wider than the first real frame: a provisional fit cuts off the ends.
    app.session.viewport_px = (2000.0, 200.0);
    app
}

fn assert_model_fitted(app: &CadApp) {
    assert_eq!(app.session.state().unwrap().space, Space::Model);
    let ((x, y), height) = shown_view(app);
    let (w, h) = app.session.viewport_px;
    assert!((x - 1450.0).abs() < 1e-6 && (y - 50.0).abs() < 1e-6, "{x} {y}");
    assert!((900.0..1100.0).contains(&(height * w / h)), "{height} on {w} by {h}");
}

#[test]
fn zoom_on_open_waits_for_model_and_fits_it_only_once() {
    let mut app = zoom_on_open();
    let ctx = context();
    // The sample's first paint is also pending when the sheet opens.
    app.run("ui.sample", json!({})).unwrap();
    app.open_bytes("sheet.dxf", b"sheet-model");
    first_frame(&mut app, &ctx);
    assert_sheet_view_on_first_frame(&app);
    app.run("layout.set", json!({"name":"Model"})).unwrap();
    first_frame(&mut app, &ctx);
    assert_model_fitted(&app);
    app.run("zoom", json!({"mode":"in"})).unwrap();
    let zoomed = shown_view(&app);
    app.run("layout.set", json!({"name":"B"})).unwrap();
    first_frame(&mut app, &ctx);
    assert_sheet_view_on_first_frame(&app);
    app.run("layout.set", json!({"name":"Model"})).unwrap();
    first_frame(&mut app, &ctx);
    assert_eq!(shown_view(&app), zoomed);
}

#[test]
fn zoom_on_open_does_not_consume_a_different_drawings_fit() {
    let mut app = zoom_on_open();
    let ctx = context();
    app.session.new_drawing(true);
    let other = shown_view(&app);
    app.open_bytes("model.dxf", b"model");
    app.run("document.prev", json!({})).unwrap();
    first_frame(&mut app, &ctx);
    assert_eq!(shown_view(&app), other);
    app.run("document.next", json!({})).unwrap();
    first_frame(&mut app, &ctx);
    assert_model_fitted(&app);
}

#[test]
fn a_zoom_before_the_first_frame_wins_over_the_opening_fit() {
    let mut app = zoom_on_open();
    app.open_bytes("model.dxf", b"model");
    app.run("zoom", json!({"mode":"in"})).unwrap();
    let chosen = shown_view(&app);
    first_frame(&mut app, &context());
    assert_eq!(shown_view(&app), chosen);
}

#[test]
fn control_opens_fit_the_model_on_the_real_canvas() {
    let dir = TempDir::new("control-open-first-frame");
    let path = dir.file("model.dxf", b"model");
    for (method, params) in [("app.open", json!({"path": path})), ("engine.execute", json!({"command":"open", "params":{"path": path}}))] {
        let mut app = zoom_on_open();
        let ctx = context();
        app.ui.start_tab = true;
        let (req, _reply) = ControlRequest::new(method, params);
        let Outcome::Done(r) = handle(&mut app, &ctx, &req) else { panic!("expected a reply") };
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["result"]["saved_view"], false, "{r}");
        first_frame(&mut app, &ctx);
        assert!(app.canvas.rect.is_some());
        assert_model_fitted(&app);
    }
}

#[test]
fn control_opens_keep_saved_sheet_views_and_fit_provisional_ones_on_the_real_canvas() {
    install_io();
    let dir = TempDir::new("control-open-layout");
    for (name, saved) in [("sheet", true), ("plain", false)] {
        let path = dir.file(&format!("{name}.dxf"), name.as_bytes());
        let mut app = CadApp::new(Session::empty(), Services::default());
        app.session.viewport_px = (2000.0, 200.0);
        let ctx = context();
        let (req, _reply) = ControlRequest::new("app.open", json!({"path": path}));
        let Outcome::Done(r) = handle(&mut app, &ctx, &req) else { panic!("expected a reply") };
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["result"]["saved_view"], saved, "{r}");
        first_frame(&mut app, &ctx);
        if saved {
            assert_sheet_view_on_first_frame(&app);
        } else {
            assert_line_fitted_on_first_frame(&app);
        }
    }
}

/// After the first frame: the canvas was drawn and took its first-frame fit, and the shown tab is
/// layout B with the sheet view the file holds.
fn assert_sheet_view_on_first_frame(app: &CadApp) {
    assert!(app.canvas.rect.is_some(), "the canvas was drawn on the first frame");
    assert!(!app.session.state().unwrap().first_frame_fit_pending(), "the first frame did not fit over the sheet view");
    assert_eq!(app.session.state().unwrap().space, Space::Paper("B".into()));
    let ((x, y), height) = shown_view(app);
    assert!((x - SHEET_CENTER.0).abs() < 1e-6 && (y - SHEET_CENTER.1).abs() < 1e-6 && (height - SHEET_HEIGHT).abs() < 1e-6, "{x} {y} {height}");
}

/// After the first frame: the canvas was drawn and fitted the visible line on layout A, so both
/// ends of the line lie inside the view at the canvas's aspect.
fn assert_line_fitted_on_first_frame(app: &CadApp) {
    let rect = app.canvas.rect.expect("the canvas was drawn on the first frame");
    assert!(!app.session.state().unwrap().first_frame_fit_pending(), "the first frame fitted the layout");
    assert_eq!(app.session.state().unwrap().space, Space::Paper("A".into()));
    let ((cx, cy), height) = shown_view(app);
    let half_h = height / 2.0;
    let half_w = half_h * f64::from(rect.width()) / f64::from(rect.height());
    for (x, y) in LINE {
        assert!((x - cx).abs() <= half_w && (y - cy).abs() <= half_h, "({x}, {y}) is outside the view {cx} {cy} {height}");
    }
    // The visible line, not anything turned off: the view stays near it.
    assert!(height < 1000.0, "the fit is stretched by what is not visible: {height}");
}

/// The drawings saved on layout A with no sheet view, and how the first frame treats each: all fit
/// the visible line, though "far" has geometry on a turned-off layer and "wide" a Model fit OPEN
/// refused. "widemodel" is saved on Model: its refused fit is not tried again (#3812).
const SHEETLESS: [(&str, bool); 3] = [("Far.dxf", true), ("Wide.dxf", true), ("WideModel.dxf", false)];

fn assert_first_frame_of(app: &CadApp, fits_layout: bool) {
    if fits_layout {
        assert_line_fitted_on_first_frame(app);
    } else {
        assert_eq!(app.session.state().unwrap().space, Space::Model);
        assert!(!app.session.state().unwrap().first_frame_fit_pending(), "the refused Model fit is not tried again");
    }
}

#[test]
fn opening_a_layout_drawing_with_no_sheet_view_fits_its_visible_content_on_the_first_frame() {
    install_io();
    let dir = TempDir::new("layout-first-frame-open-sheetless");
    let ctx = context();
    for (name, fits_layout) in [("Plain.dxf", true)].into_iter().chain(SHEETLESS) {
        let path = dir.file(name, name.trim_end_matches(".dxf").to_lowercase().as_bytes());
        let mut app = CadApp::new(Session::empty(), Services::default());
        app.open_path(std::path::Path::new(&path));
        settle(&mut app);
        assert_eq!(app.session.state().unwrap().first_frame_fit_pending(), fits_layout, "{name}");
        first_frame(&mut app, &ctx);
        assert_first_frame_of(&app, fits_layout);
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
    for (n, (name, _)) in SHEETLESS.iter().enumerate() {
        let body = name.trim_end_matches(".dxf").to_lowercase();
        std::fs::write(dir.join(format!("{name}_1-a_{}.sv$", 5 + n)), format!("{body}\nEOF\n")).unwrap();
    }

    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(&dir);
    assert_eq!(app.recovery.items.len(), 5);
    let ctx = context();
    for (name, sheet) in [("Sheet.dxf", true), ("Plain.dxf", false)] {
        let i = app.recovery.items.iter().position(|r| r.drawing == name).unwrap();
        app.recover_item(i).unwrap();
        assert_eq!(app.session.state().unwrap().first_frame_fit_pending(), !sheet, "{name}");
        // A fresh witness for this frame: the canvas is drawn on it.
        app.canvas.rect = None;
        first_frame(&mut app, &ctx);
        if sheet {
            assert_sheet_view_on_first_frame(&app);
        } else {
            assert_line_fitted_on_first_frame(&app);
        }
    }
    for (name, fits_layout) in SHEETLESS {
        let i = app.recovery.items.iter().position(|r| r.drawing == name).unwrap();
        app.recover_item(i).unwrap();
        assert_eq!(app.session.state().unwrap().first_frame_fit_pending(), fits_layout, "{name}");
        app.canvas.rect = None;
        first_frame(&mut app, &ctx);
        assert_first_frame_of(&app, fits_layout);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
