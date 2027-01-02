//! With LWDISPLAY on, a layout shows lines as wide as they plot: in proportion to their lineweight
//! and to the zoom, also inside its viewports (#4621). In model space the width on screen does not
//! follow the zoom.

use cadcraft_color::Color;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{
    Common, Drawing, EndStyle, EntityKind, Line, Lineweight, LwPolyline, PlotStyle, PlotStyleTable, Space, Transparency, Viewport,
};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
use cadcraft_engine::render::Sheet;
use cadcraft_ui_egui::{CadApp, Services};
use egui::epaint::{ClippedShape, ColorMode, PathStroke};
use egui::{Color32, Shape, Stroke, vec2};
use egui_kittest::Harness;
use egui_kittest::wgpu::WgpuTestRenderer;
use serde_json::json;

/// Red lines 0.25 mm wide and blue ones 0.50 mm wide: a pair in model space, seen at 1:10 through
/// Layout1's viewport, and a green and a magenta pair of the same widths on the layout itself, with a
/// transparent yellow polyline.
/// Drawn with `gpu` when there is one, else on the CPU.
fn harness(gpu: Option<&egui_wgpu::RenderState>) -> Harness<'static, CadApp> {
    let mut d = Drawing::new_metric();
    let paper = Space::Paper("Layout1".into());
    for (space, y, aci, lw) in [(Space::Model, 0.0, 1, 25), (Space::Model, 100.0, 5, 50), (paper.clone(), 95.0, 3, 25), (paper.clone(), 105.0, 6, 50)]
    {
        let (a, b) = if space == Space::Model { (-500.0, 500.0) } else { (50.0, 150.0) };
        let common = Common { color: Color::from_aci(aci), lineweight: Lineweight::Mm100(lw), ..Common::default() };
        d.add(&space, common, EntityKind::Line(Line { a: Vec3::new(a, y, 0.0), b: Vec3::new(b, y, 0.0) })).unwrap();
    }
    // Half transparent, 2 mm wide and with a vertex every millimetre.
    let common =
        Common { color: Color::from_aci(2), lineweight: Lineweight::Mm100(200), transparency: Transparency::Percent(50), ..Common::default() };
    let vertices = (50..=150).map(|x| PolyVertex::new(Vec2::new(f64::from(x), 98.0))).collect();
    let polyline = LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false };
    d.add(&paper, common, EntityKind::LwPolyline(polyline)).unwrap();
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(100.0, 100.0, 0.0),
            width: 150.0,
            height: 100.0,
            view_center: Vec2::new(0.0, 0.0),
            view_height: 1000.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let mut session = Session::empty();
    session.open_drawing(d, "layout lineweights", None);
    session.execute("pagesetup", &json!({"layout": "Layout1", "paper": "A4", "paperUnits": "mm"})).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.session.execute("lwdisplay", &json!({ "on": true })).unwrap();
    let mut builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0));
    if let Some(rs) = gpu {
        app.set_wgpu(rs, None);
        builder = builder.renderer(WgpuTestRenderer::from_render_state(rs.clone()));
    }
    builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    )
}

/// The widest stroke of colour `c` on screen, in points.
fn width(h: &Harness<'_, CadApp>, c: Color32) -> f32 {
    fn widest(s: &Shape, c: Color32) -> f32 {
        match s {
            Shape::Vec(v) => v.iter().map(|s| widest(s, c)).fold(0.0, f32::max),
            Shape::LineSegment { stroke: Stroke { width, color }, .. } if *color == c => *width,
            Shape::Path(p) => match &p.stroke {
                PathStroke { width, color: ColorMode::Solid(color), .. } if *color == c => *width,
                _ => 0.0,
            },
            _ => 0.0,
        }
    }
    h.output().shapes.iter().map(|ClippedShape { shape, .. }| widest(shape, c)).fold(0.0, f32::max)
}

const RED: Color32 = Color32::from_rgb(255, 0, 0);
const BLUE: Color32 = Color32::from_rgb(0, 0, 255);
const GREEN: Color32 = Color32::from_rgb(0, 255, 0);
const MAGENTA: Color32 = Color32::from_rgb(255, 0, 255);

/// Whether a stroke is the nearest whole number of pixels to `b` wide.
fn near(a: f32, b: f32) -> bool {
    a > 1.0 && (a - b).abs() <= 0.51
}

#[test]
fn a_layout_shows_lineweights_as_they_plot() {
    let mut h = harness(None);
    let mut view = |layout: &str, center: [f64; 2], height: f64| {
        let s = &mut h.state_mut().session;
        s.execute("layout.set", &json!({ "name": layout })).unwrap();
        s.execute("view.set", &json!({ "center": center, "height": height })).unwrap();
        h.run_steps(4);
        // Points per millimetre of paper.
        let zoom = h.state().canvas.rect.unwrap().height() / height as f32;
        ([RED, BLUE, GREEN, MAGENTA].map(|c| width(&h, c)), zoom)
    };
    let mut close = [0.0; 4];
    for height in [60.0, 30.0] {
        let (widths, zoom) = view("Layout1", [100.0, 102.0], height);
        let [thin, wide, thin_paper, wide_paper] = widths;
        assert!(near(thin_paper, 0.25 * zoom) && near(wide_paper, 0.5 * zoom), "true to the sheet: {widths:?} at {zoom}");
        assert_eq!([thin, wide], [thin_paper, wide_paper], "a viewport's scale does not change them");
        close = widths;
    }
    // A line whose middle is just outside the view still shows the half of its width inside it.
    let (edge, _) = view("Layout1", [100.0, 105.6], 1.0);
    assert!(edge[3] > 0.0, "{edge:?}");
    view("Layout1", [100.0, 102.0], 30.0);

    // Working in the viewport, whose contents are then drawn apart, changes nothing.
    h.state_mut().session.execute("mspace", &json!({})).unwrap();
    h.run_steps(4);
    assert_eq!([RED, BLUE, GREEN, MAGENTA].map(|c| width(&h, c)), close);
}

/// Toggling the drawing's LWDISPLAY updates both the sheet and the separately cached viewport.
#[test]
fn toggling_lineweights_rebuilds_the_sheet_and_active_viewport() {
    let mut h = harness(None);
    let s = &mut h.state_mut().session;
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("view.set", &json!({"center": [100, 102], "height": 30})).unwrap();
    s.execute("mspace", &json!({})).unwrap();
    h.run_steps(4);

    let wide = [width(&h, BLUE), width(&h, MAGENTA)];
    assert!(wide.iter().all(|&w| w > 1.0), "{wide:?}");
    h.state_mut().session.execute("lwdisplay", &json!({"on": false})).unwrap();
    h.run_steps(4);
    let thin = [width(&h, BLUE), width(&h, MAGENTA)];
    assert!(thin.iter().all(|&w| w > 0.0 && w <= 1.0), "{thin:?}");

    h.state_mut().session.execute("lwdisplay", &json!({"on": true})).unwrap();
    h.run_steps(4);
    assert_eq!([width(&h, BLUE), width(&h, MAGENTA)], wide);
}

#[test]
fn model_space_lineweights_ignore_the_zoom() {
    let mut h = harness(None);
    h.state_mut().session.execute("layout.set", &json!({"name": "Model"})).unwrap();
    let mut at = |height: f64| {
        h.state_mut().session.execute("view.set", &json!({"center": [0, 50], "height": height})).unwrap();
        h.run_steps(4);
        width(&h, BLUE)
    };
    let (far, close) = (at(1000.0), at(200.0));
    assert!(far > 1.0 && far == close, "{far}, {close}");
}

/// The GPU draws the lines from vertex data that does not change with the zoom.
#[test]
fn the_gpu_canvas_shows_a_layouts_lineweights_as_they_plot() {
    let rs = crate::software_gpu::render_state();
    let mut h = harness(Some(&rs));
    h.state_mut().session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    h.run_steps(2);
    let canvas = h.state().canvas.rect.unwrap();
    let mut view = |mspace: bool, height: f32| {
        let s = &mut h.state_mut().session;
        s.execute("pspace", &json!({})).unwrap();
        s.execute("view.set", &json!({"center": [100.0, 102.0], "height": height})).unwrap();
        if mspace {
            s.execute("mspace", &json!({})).unwrap();
        }
        h.run_steps(4);
        while h.state().canvas.building() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_steps(1);
        }
        let image = h.render().unwrap();
        assert_eq!(h.state().gpu_faults.take(), None);
        // Pixels of each colour down a column away from the crosshair and the viewport's middle.
        let x = (canvas.center().x + 0.2 * canvas.width()) as u32;
        let column = || (canvas.top() as u32..canvas.bottom() as u32).map(|y| image.get_pixel(x, y).0);
        let widths = [RED, BLUE, GREEN, MAGENTA].map(|c| column().filter(|p| *p == c.to_array()).count() as f32);
        let keys = h.state().canvas.gpu_mesh_state();
        (widths, canvas.height() / height, (keys.drawing_key, mspace.then_some(keys.viewport_key)))
    };
    for mspace in [false, true] {
        // Two zooms the canvas uses one display list for.
        let fonts = || (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation());
        let before = fonts();
        let (far, far_zoom, far_keys) = view(mspace, canvas.height() / 32.0 * 1.9);
        let (close, close_zoom, close_keys) = view(mspace, canvas.height() / 32.0 * 1.1);
        for (widths, zoom) in [(far, far_zoom), (close, close_zoom)] {
            let plotted = [0.25, 0.5, 0.25, 0.5].map(|mm| mm * zoom);
            assert!(widths.iter().zip(plotted).all(|(w, p)| (w - p).abs() <= 1.0), "mspace {mspace}: {widths:?}, plotted {plotted:?}");
        }
        // Another test's font change rebuilds the list too.
        if fonts() == before {
            assert_eq!(far_keys, close_keys, "zooming makes no new vertex data (mspace {mspace})");
        }
    }
}

/// The segments of a transparent line do not show where they meet.
#[test]
fn a_transparent_line_on_a_layout_has_one_colour() {
    let rs = crate::software_gpu::render_state();
    let mut h = harness(Some(&rs));
    h.state_mut().session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    // A wide line with round joints, then one a couple of pixels wide.
    for height in [30.0, 700.0] {
        h.state_mut().session.execute("view.set", &json!({"center": [100.0, 102.0], "height": height})).unwrap();
        h.run_steps(4);
        let image = h.render().unwrap();
        assert_eq!(h.state().gpu_faults.take(), None);
        let xf = h.state().canvas.xf.unwrap();
        // The pixels from one place on the sheet towards another at the same height.
        let row = |from: Vec2, to: Vec2| {
            let (from, to) = (xf.to_screen(from), xf.to_screen(to));
            (from.x as u32..=to.x as u32).map(|x| image.get_pixel(x, from.y as u32).0).collect::<std::collections::BTreeSet<_>>()
        };
        let line = row(Vec2::new(90.0, 98.0), Vec2::new(99.0, 98.0));
        assert_eq!(line.len(), 1, "view {height} high: {line:?}");
        // Yellow and the sheet in equal parts.
        let sheet = row(Vec2::new(90.0, 92.0), Vec2::new(99.0, 92.0));
        let (Some(line), Some(sheet)) = (line.first(), sheet.first()) else { panic!("nothing drawn") };
        let half = [255, 255, 0].iter().zip(sheet).map(|(c, s)| (c + i32::from(*s)) / 2);
        assert!(half.zip(line).all(|(h, l)| (h - i32::from(*l)).abs() <= 3), "view {height} high: {line:?} on {sheet:?}");
    }
}

/// The saved plot scale sizes what is drawn on the sheet, not its lineweights, so a layout plotted
/// at 2:1 shows its lines half as wide against the drawing. So does one fitted to the same scale.
#[test]
fn lineweights_allow_for_the_paper_units_and_the_saved_plot_scale() {
    let mut h = harness(None);
    let mut wide_line = |page: serde_json::Value, fit: bool, height: f64| {
        let s = &mut h.state_mut().session;
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        s.execute("pagesetup", &page).unwrap();
        let layout = s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
        if fit {
            let p = Sheet::from_page(&layout.page, 1.0).printable;
            layout.page.plot_window = [p.min.x, p.min.y, p.center().x, p.center().y];
            layout.page.plot_area = "window".into();
            layout.page.scale_to_fit = true;
        }
        s.execute("view.set", &json!({"center": [100.0, 105.0], "height": height})).unwrap();
        h.run_steps(4);
        width(&h, MAGENTA) / (h.state().canvas.rect.unwrap().height() / height as f32)
    };
    // Zoomed in so far that rounding a width to whole pixels does not matter.
    let full = wide_line(json!({"scale": 1}), false, 1.0);
    let double = wide_line(json!({"scale": 2}), false, 1.0);
    let fitted = wide_line(json!({"scale": 1}), true, 1.0);
    assert!((full / double - 2.0).abs() < 0.02 && (full / fitted - 2.0).abs() < 0.02, "{full}, {double}, {fitted}");
    // In inches a unit is 25.4 times as long, and the line that much narrower against it.
    let inches = wide_line(json!({"scale": 1, "scaleToFit": false, "paperUnits": "inches"}), false, 1.0 / 25.4);
    assert!((full / inches - 25.4).abs() < 0.2, "{full}, {inches}");
}

/// A pen with styled line ends draws a line as wide as a plain one of the same lineweight, on the
/// layout and through its viewport, at any saved plot scale (#4927).
#[test]
fn a_plot_style_pen_is_as_wide_as_a_plain_line_at_the_saved_plot_scale() {
    let rs = crate::software_gpu::render_state();
    let mut h = harness(Some(&rs));
    h.state_mut().session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    h.run_steps(2);
    let canvas = h.state().canvas.rect.unwrap();
    // 32 pixels per unit of the sheet at 1:1.
    let height = canvas.height() / 32.0;
    let mut blue_and_magenta = |styled: bool, scale: f64, mspace: bool| {
        let s = &mut h.state_mut().session;
        s.execute("pspace", &json!({})).unwrap();
        s.execute("pagesetup", &json!({"layout": "Layout1", "scale": scale})).unwrap();
        let d = s.doc_mut().unwrap();
        let square = |i| (styled && (i == 5 || i == 6)).then(|| PlotStyle { end: EndStyle::Square, ..PlotStyle::default() });
        d.plot_style_tables = vec![PlotStyleTable::color_dependent("pens.ctb", "", square)];
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        (page.plot_style_table, page.show_plot_styles) = ("pens.ctb".into(), true);
        s.execute("view.set", &json!({"center": [100.0, 102.0], "height": height})).unwrap();
        if mspace {
            s.execute("mspace", &json!({})).unwrap();
        }
        s.execute("regen", &json!({})).unwrap();
        h.run_steps(4);
        while h.state().canvas.building() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_steps(1);
        }
        let image = h.render().unwrap();
        assert_eq!(h.state().gpu_faults.take(), None);
        let x = (canvas.center().x + 0.2 * canvas.width()) as u32;
        [BLUE, MAGENTA].map(|c| (canvas.top() as u32..canvas.bottom() as u32).filter(|y| image.get_pixel(x, *y).0 == c.to_array()).count())
    };
    for mspace in [false, true] {
        for (scale, plotted) in [(1.0, 16), (2.0, 8), (0.5, 32)] {
            let (plain, styled) = (blue_and_magenta(false, scale, mspace), blue_and_magenta(true, scale, mspace));
            for widths in [plain, styled] {
                assert!(widths.iter().all(|w| w.abs_diff(plotted) <= 1), "{scale}:1, mspace {mspace}: plain {plain:?}, styled {styled:?}");
            }
        }
    }
}
