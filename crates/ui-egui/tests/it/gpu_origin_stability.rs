//! Exact-head GPU check for deep-zoom vertex origin stability and hysteresis (#3287):
//! exercises the real `egui_wgpu` render pipeline (`CanvasCallback::prepare` / `paint`) for
//! drawings placed far from the origin in both Model Space and an active Layout Viewport
//! (`MSPACE`), verifying GPU buffer reuse inside the hysteresis band, origin recentering across
//! the drift boundary, and sub-pixel drawing/highlight alignment.

use cadcraft_color::Color;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Point, Space, Viewport};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_ui_egui::gpu::{self, LAYER_DRAWING, LAYER_HIGHLIGHT, LAYER_HOVER, LAYER_VIEWPORT};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_wgpu::{ScreenDescriptor, wgpu};
use serde_json::json;

use crate::software_gpu::{self, SoftwareGpu};

const WIDTH: u32 = 1024;
const HEIGHT: u32 = 768;

const BASE: Vec2 = Vec2::new(10_000_000.0, 20_000_000.0);
const TARGET1: Vec2 = Vec2::new(10_000_020.0, 20_000_020.0);
const TARGET2: Vec2 = Vec2::new(10_000_620.0, 20_000_020.0);

struct PixelStats {
    lit: usize,
    centroid: Pos2,
}

struct FrameRender {
    draw: PixelStats,
    hl: PixelStats,
}

fn create_render_state() -> SoftwareGpu {
    let rs = software_gpu::render_state();
    let info = rs.adapter.get_info();
    println!("gpu_origin_stability adapter: {} ({:?}, {:?})", info.name, info.backend, info.device_type);
    rs
}

fn add_cross(d: &mut Drawing, center: Vec2, half: f64, color: Color) -> [cadcraft_engine::doc::Handle; 2] {
    let common = Common { color, ..Common::default() };
    let h = d
        .add(
            &Space::Model,
            common.clone(),
            EntityKind::Line(Line { a: Vec3::new(center.x - half, center.y, 0.0), b: Vec3::new(center.x + half, center.y, 0.0) }),
        )
        .unwrap();
    let v = d
        .add(
            &Space::Model,
            common,
            EntityKind::Line(Line { a: Vec3::new(center.x, center.y - half, 0.0), b: Vec3::new(center.x, center.y + half, 0.0) }),
        )
        .unwrap();
    [h, v]
}

fn render_callbacks_and_measure(
    rs: &egui_wgpu::RenderState,
    callbacks: &[egui::epaint::ClippedPrimitive],
    clear: wgpu::Color,
    canvas_rect: Rect,
) -> PixelStats {
    let (device, queue) = (&rs.device, &rs.queue);
    let extent = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let color = texture(rs.target_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
    let color_view = color.create_view(&Default::default());
    let screen = ScreenDescriptor { size_in_pixels: [WIDTH, HEIGHT], pixels_per_point: 1.0 };

    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let renderer = rs.renderer.read();
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, callbacks, &screen);
    }

    let row = WIDTH * 4;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * HEIGHT),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(HEIGHT) },
        },
        extent,
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) }).unwrap();

    let pixels = buffer.slice(..).get_mapped_range().unwrap();
    let x0 = (canvas_rect.min.x.floor().max(0.0) as u32).min(WIDTH);
    let x1 = (canvas_rect.max.x.ceil().max(0.0) as u32).min(WIDTH);
    let y0 = (canvas_rect.min.y.floor().max(0.0) as u32).min(HEIGHT);
    let y1 = (canvas_rect.max.y.ceil().max(0.0) as u32).min(HEIGHT);
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut lit = 0usize;
    for y in y0..y1 {
        let base = (y * WIDTH) as usize * 4;
        for x in x0..x1 {
            let i = base + (x as usize) * 4;
            let peak = pixels[i].max(pixels[i + 1]).max(pixels[i + 2]);
            if peak > 20 {
                sum_x += f64::from(x) + 0.5;
                sum_y += f64::from(y) + 0.5;
                lit += 1;
            }
        }
    }
    let centroid = if lit > 0 { pos2((sum_x / lit as f64) as f32, (sum_y / lit as f64) as f32) } else { Pos2::ZERO };
    PixelStats { lit, centroid }
}

/// The app driven through the standard headless UI runtime, as `file_tab_titles.rs` drives it.
fn harness(app: CadApp) -> Harness<'static, CadApp> {
    Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(WIDTH as f32, HEIGHT as f32))
        .with_pixels_per_point(1.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        )
}

/// One frame through the headless runtime, then the drawing and highlight callbacks rendered and measured.
fn step_and_render(h: &mut Harness<'static, CadApp>, rs: &egui_wgpu::RenderState, drawing_cb_index: usize) -> FrameRender {
    let ctx = h.ctx.clone();
    // The desktop app sets the runtime's frame input in `raw_input_hook`, before the frame's passes.
    h.state_mut().before_input(&ctx);
    h.step();
    let out = h.output();
    let canvas_rect = h.state().canvas.rect.expect("canvas rect");
    let primitives = ctx.tessellate(out.shapes.clone(), 1.0);
    let cb_primitives: Vec<egui::epaint::ClippedPrimitive> =
        primitives.into_iter().filter(|p| matches!(p.primitive, egui::epaint::Primitive::Callback(_))).collect();
    assert!(cb_primitives.len() > drawing_cb_index + 1, "expected drawing + highlight GPU callbacks, got {}", cb_primitives.len());

    let screen = ScreenDescriptor { size_in_pixels: [WIDTH, HEIGHT], pixels_per_point: 1.0 };
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    let cmds = {
        let mut renderer = rs.renderer.write();
        renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &cb_primitives, &screen)
    };
    let mut submit = cmds;
    submit.push(encoder.finish());
    rs.queue.submit(submit);

    let draw = render_callbacks_and_measure(rs, &[cb_primitives[drawing_cb_index].clone()], wgpu::Color::TRANSPARENT, canvas_rect);
    let hl = render_callbacks_and_measure(rs, &[cb_primitives[cb_primitives.len() - 1].clone()], wgpu::Color::TRANSPARENT, canvas_rect);
    let _combined = render_callbacks_and_measure(rs, &cb_primitives, wgpu::Color::WHITE, canvas_rect);
    assert_eq!(h.state().gpu_faults.take(), None, "wgpu reported GPU faults");
    FrameRender { draw, hl }
}

#[test]
fn changing_the_layout_surround_recolors_off_sheet_adaptive_geometry() {
    let rs = create_render_state();
    let mut session = Session::new();
    session.new_drawing(true);
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    session.execute("line", &json!({"points": [[-80, 90], [-20, 90]]})).unwrap();
    session.execute("view.set", &json!({"center": [0, 100], "height": 320})).unwrap();
    session.set_selection(session.doc().unwrap().space(&Space::Paper("Layout1".into())).unwrap().handles());
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(&rs, None);
    let mut h = harness(app);

    // Only the drawing callback is measured. Black ink is unlit even when a selection highlight is present.
    let before = step_and_render(&mut h, &rs, 0);
    h.state_mut().run("options", json!({"layoutBackground": "#000000"})).unwrap();
    let after = step_and_render(&mut h, &rs, 0);
    assert!(after.draw.lit > before.draw.lit, "the line gains white ink over the black surround");
    h.state_mut().run("options", json!({"layoutBackground": null})).unwrap();
    let restored = step_and_render(&mut h, &rs, 0);
    assert!(restored.draw.lit < after.draw.lit, "the default surround restores the original ink");
}

/// Attempts at the reuse checks before the tests give up on a font set that keeps changing (see
/// [`font_stamp`]).
pub(crate) const SETTLE_ATTEMPTS: usize = 40;

/// The process-wide font-set change counters. Any test in this binary that registers a font,
/// sets FONTALT/FONTFALLBACK or changes the SHX folders bumps them, and the canvas then drops its
/// display list and rebuilds it (`font_generation` in the canvas's `ensure_list`), which gives
/// the drawing, viewport and highlight layers new mesh keys and uploads. The hysteresis checks
/// below assert that a view-only change reuses the meshes, so they only mean something when the
/// stamp is the same before and after the frames they cover; otherwise the attempt is repeated.
pub(crate) fn font_stamp() -> (u64, u64) {
    (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation())
}

fn assert_aligned(app: &CadApp, r: &FrameRender, target: Vec2, label: &str) {
    let expected = app.canvas.xf.unwrap().to_screen(target);
    assert!(r.draw.lit > 0 && r.hl.lit > 0, "{label}: empty render");
    assert!(r.draw.centroid.distance(expected) <= 1.5, "{label}: draw {:?} vs expected {expected:?}", r.draw.centroid);
    assert!(r.hl.centroid.distance(expected) <= 1.5, "{label}: hl {:?} vs expected {expected:?}", r.hl.centroid);
    assert!(r.draw.centroid.distance(r.hl.centroid) <= 1.0, "{label}: draw {:?} vs hl {:?}", r.draw.centroid, r.hl.centroid);
}

#[test]
fn model_space_far_from_origin_reuses_mesh_recenters_and_keeps_highlight_aligned() {
    let rs = create_render_state();
    // A font-set change made by another test while this one runs rebuilds the list and renews
    // the mesh keys (see `font_stamp`). Each attempt builds its own app and harness: a repeat on
    // the same app would keep the origin the cut-short attempt's rebuild chose for the zoomed
    // view, and its hysteresis check would pass without testing anything.
    for attempt in 0..SETTLE_ATTEMPTS {
        let stamp = font_stamp();
        if model_space_pass(&rs, || font_stamp() != stamp) {
            return;
        }
        eprintln!("gpu_origin_stability: the font set changed during attempt {attempt}; repeating");
    }
    panic!("the font set kept changing during every attempt");
}

/// One run of the model-space checks on a fresh app. Returns `false` without asserting the reuse
/// checks when `font_set_changed()` says the font set changed since the pass began.
fn model_space_pass(rs: &egui_wgpu::RenderState, font_set_changed: impl Fn() -> bool) -> bool {
    let mut d = Drawing::new_metric();
    let anchor = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(Line { a: Vec3::new(BASE.x, BASE.y + 50_000.0, 0.0), b: Vec3::new(BASE.x + 100_000.0, BASE.y + 50_000.0, 0.0) }),
        )
        .unwrap();
    let [h1_h, h1_v] = add_cross(&mut d, TARGET1, 0.03, Color::from_aci(1));
    let [h2_h, h2_v] = add_cross(&mut d, TARGET2, 0.03, Color::from_aci(1));

    let mut session = Session::empty();
    session.open_drawing(d, "gpu-origin-model", None);
    session.set_selection(vec![anchor, h1_h, h1_v, h2_h, h2_v]);

    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(rs, None);
    let mut h = harness(app);

    // Warm up one frame to measure the exact canvas height and settle copy-on-write.
    let _ = step_and_render(&mut h, rs, 0);
    let canvas_h = f64::from(h.state().canvas.rect.unwrap().height());
    let k = (1.0 / canvas_h).log2().floor() as i32;
    let band_lo = canvas_h * 2.0_f64.powi(k);
    let band_hi = canvas_h * 2.0_f64.powi(k + 1);
    let h_base = (band_lo + band_hi) * 0.5;
    let list_bounds = h.state().canvas.list.as_ref().unwrap().bounds;
    let base_origin = gpu::choose_origin(&list_bounds, TARGET1, h_base);
    let h_zoom =
        [band_lo * 1.05, band_hi * 0.95].into_iter().find(|&h| gpu::choose_origin(&list_bounds, TARGET1, h) != base_origin).unwrap_or(h_base * 0.9);

    {
        let st = h.state_mut().session.state_mut().unwrap();
        st.set_view_quiet(cadcraft_engine::View { center: TARGET1, height: h_base, twist: 0.0 });
    }
    let _ = step_and_render(&mut h, rs, 0);
    while h.state().canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _ = step_and_render(&mut h, rs, 0);
    }

    let r0 = step_and_render(&mut h, rs, 0);
    let s0 = h.state().canvas.gpu_mesh_state();
    let draw_uploads0 = gpu::layer_uploads(rs, LAYER_DRAWING);
    let hl_uploads0 = gpu::layer_uploads(rs, LAYER_HIGHLIGHT);
    assert!((s0.drawing_origin.x - TARGET1.x).abs() <= 128.0 && (s0.drawing_origin.y - TARGET1.y).abs() <= 128.0);
    assert_eq!(s0.drawing_origin, s0.highlight_origin);
    // The check below only means something when the zoom would pick another origin than the one in use.
    assert_eq!(s0.drawing_origin, base_origin);
    assert_ne!(gpu::choose_origin(&list_bounds, TARGET1, h_zoom), s0.drawing_origin);
    assert_aligned(h.state(), &r0, TARGET1, "model initial");

    // Zoom and pan inside the hysteresis window: GPU meshes must be reused without re-uploading.
    {
        let st = h.state_mut().session.state_mut().unwrap();
        st.set_view_quiet(cadcraft_engine::View { center: TARGET1 + Vec2::new(0.12, -0.08), height: h_zoom, twist: 0.0 });
    }
    let r1 = step_and_render(&mut h, rs, 0);
    let s1 = h.state().canvas.gpu_mesh_state();
    let (draw_uploads1, hl_uploads1) = (gpu::layer_uploads(rs, LAYER_DRAWING), gpu::layer_uploads(rs, LAYER_HIGHLIGHT));
    if font_set_changed() {
        return false;
    }
    assert_eq!(s1.drawing_key, s0.drawing_key);
    assert_eq!(s1.drawing_origin, s0.drawing_origin);
    assert_eq!(s1.highlight_key, s0.highlight_key);
    assert_eq!(s1.highlight_origin, s0.highlight_origin);
    assert_eq!(draw_uploads1, draw_uploads0);
    assert_eq!(hl_uploads1, hl_uploads0);
    assert_aligned(h.state(), &r1, TARGET1, "model hysteresis");

    // Pan across the recenter boundary (> 512 * view_height): both layers must recenter and re-upload.
    {
        let st = h.state_mut().session.state_mut().unwrap();
        st.set_view_quiet(cadcraft_engine::View { center: TARGET2, height: h_base, twist: 0.0 });
    }
    let r2 = step_and_render(&mut h, rs, 0);
    let s2 = h.state().canvas.gpu_mesh_state();
    // A font-triggered rebuild also changes the origins and raises the upload counts, so the
    // recenter asserts below would pass without the recentering they are meant to check.
    if font_set_changed() {
        return false;
    }
    assert_ne!(s2.drawing_origin, s0.drawing_origin);
    assert_ne!(s2.highlight_origin, s0.highlight_origin);
    assert!((s2.drawing_origin.x - TARGET2.x).abs() <= 128.0 && (s2.drawing_origin.y - TARGET2.y).abs() <= 128.0);
    assert!((s2.highlight_origin.x - TARGET2.x).abs() <= 128.0 && (s2.highlight_origin.y - TARGET2.y).abs() <= 128.0);
    assert!(gpu::layer_uploads(rs, LAYER_DRAWING) > draw_uploads0);
    assert!(gpu::layer_uploads(rs, LAYER_HIGHLIGHT) > hl_uploads0);
    assert_aligned(h.state(), &r2, TARGET2, "model recentered");

    // Wait for any background display-list rebuild to land and re-verify alignment.
    while h.state().canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _ = step_and_render(&mut h, rs, 0);
    }
    let r3 = step_and_render(&mut h, rs, 0);
    assert_aligned(h.state(), &r3, TARGET2, "model post-rebuild");
    true
}

#[test]
fn layout_viewport_far_from_origin_reuses_mesh_recenters_and_keeps_highlight_aligned() {
    let rs = create_render_state();
    // A font-set change made by another test while this one runs rebuilds the lists and renews
    // the mesh keys (see `font_stamp`). Each attempt builds its own app and harness, so a repeat
    // never inherits the view, the viewport content or the GPU buffers of one that was cut short.
    for attempt in 0..SETTLE_ATTEMPTS {
        let stamp = font_stamp();
        if layout_viewport_pass(&rs, || font_stamp() != stamp) {
            return;
        }
        eprintln!("gpu_origin_stability: the font set changed during attempt {attempt}; repeating");
    }
    panic!("the font set kept changing during every attempt");
}

/// One run of the layout-viewport checks on a fresh app. Returns `false` without asserting the
/// reuse checks of a stage when `font_set_changed()` says the font set changed since the pass
/// began (the frames rebuilt their lists for that, not for the view).
fn layout_viewport_pass(rs: &egui_wgpu::RenderState, font_set_changed: impl Fn() -> bool) -> bool {
    let mut d = Drawing::new_metric();
    let anchor = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(Line { a: Vec3::new(BASE.x - 4_000.0, BASE.y + 4_000.0, 0.0), b: Vec3::new(BASE.x + 4_000.0, BASE.y + 4_000.0, 0.0) }),
        )
        .unwrap();
    let [h1_h, h1_v] = add_cross(&mut d, TARGET1, 0.03, Color::from_aci(1));
    let [h2_h, h2_v] = add_cross(&mut d, TARGET2, 0.03, Color::from_aci(1));

    let paper = Space::Paper("Layout1".into());
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(1_000_000.0, 2_000_000.0, 0.0),
            width: 10_000.0,
            height: 10_000.0,
            view_center: TARGET1,
            view_height: 10_000.0,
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
    session.open_drawing(d, "gpu-origin-viewport", None);
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    session.execute("view.set", &json!({"center": [1_000_000.0, 2_000_000.0], "height": 1.0})).unwrap();
    session.execute("mspace", &json!({})).unwrap();
    session.set_selection(vec![anchor, h1_h, h1_v, h2_h, h2_v]);

    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(rs, None);
    let mut harness_state = harness(app);
    let h = &mut harness_state;

    // Settle initial copy-on-write and measure initial GPU state.
    let _ = step_and_render(h, rs, 0);
    {
        let st = h.state_mut().session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(v);
    }
    let r0 = step_and_render(h, rs, 0);
    let (_, builds0) = h.state().canvas.viewport_content().expect("active viewport content");
    let s0 = h.state().canvas.gpu_mesh_state();
    let vp_uploads0 = gpu::layer_uploads(rs, LAYER_VIEWPORT);
    let hl_uploads0 = gpu::layer_uploads(rs, LAYER_HIGHLIGHT);
    assert!((s0.viewport_origin.x - 1_000_000.0).abs() <= 128.0 && (s0.viewport_origin.y - 2_000_000.0).abs() <= 128.0);
    assert!((s0.highlight_origin.x - TARGET1.x).abs() <= 128.0 && (s0.highlight_origin.y - TARGET1.y).abs() <= 128.0);
    assert_aligned(h.state(), &r0, TARGET1, "viewport initial");

    // Zoom & pan within MSPACE hysteresis and within the same VpHighlight tolerance band.
    let scale0 = h.state().canvas.xf.unwrap().scale;
    let band_k = (1.0 / scale0).log2().floor() as i32;
    let band_max_scale = 2.0_f64.powi(-band_k);
    let zoom_factor = (band_max_scale / scale0 * 0.9).clamp(1.02, 1.3);
    {
        let st = h.state_mut().session.state_mut().unwrap();
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: TARGET1 + Vec2::new(0.12, -0.08), height: v.height / zoom_factor, twist: 0.0 });
    }
    let r1 = step_and_render(h, rs, 0);
    let (_, builds1) = h.state().canvas.viewport_content().expect("active viewport content");
    let s1 = h.state().canvas.gpu_mesh_state();
    let (vp_uploads1, hl_uploads1) = (gpu::layer_uploads(rs, LAYER_VIEWPORT), gpu::layer_uploads(rs, LAYER_HIGHLIGHT));
    if font_set_changed() {
        return false;
    }
    assert_eq!(builds1, builds0);
    assert_eq!(s1.viewport_key, s0.viewport_key);
    assert_eq!(s1.viewport_origin, s0.viewport_origin);
    assert_eq!(s1.highlight_key, s0.highlight_key);
    assert_eq!(s1.highlight_origin, s0.highlight_origin);
    assert_eq!(vp_uploads1, vp_uploads0);
    assert_eq!(hl_uploads1, hl_uploads0);
    assert_aligned(h.state(), &r1, TARGET1, "viewport hysteresis");

    // Pan inside MSPACE across the recenter boundary (> 512 * view_height, still inside VpContent margin).
    {
        let st = h.state_mut().session.state_mut().unwrap();
        st.set_view_quiet(cadcraft_engine::View { center: TARGET2, height: 1.0, twist: 0.0 });
    }
    let r2 = step_and_render(h, rs, 0);
    let (_, builds2) = h.state().canvas.viewport_content().expect("active viewport content");
    let s2 = h.state().canvas.gpu_mesh_state();
    if font_set_changed() {
        return false;
    }
    assert_eq!(builds2, builds0, "VpContent list must not rebuild within its margin");
    assert_ne!(s2.viewport_origin, s0.viewport_origin);
    assert_ne!(s2.highlight_origin, s0.highlight_origin);
    assert!(gpu::layer_uploads(rs, LAYER_VIEWPORT) > vp_uploads0);
    assert!(gpu::layer_uploads(rs, LAYER_HIGHLIGHT) > hl_uploads0);
    assert_aligned(h.state(), &r2, TARGET2, "viewport recentered");

    // Zoom past the 2x band in MSPACE: the viewport contents rebuild in the background with their
    // GPU mesh, keeping the geometry aligned while the old list is drawn until the new one lands.
    let (_, builds_before_zoom) = h.state().canvas.viewport_content().expect("active viewport content");
    let vp_uploads_before_zoom = gpu::layer_uploads(rs, LAYER_VIEWPORT);
    h.state_mut().session.zoom_about(2.1, TARGET2).unwrap();
    let _ = step_and_render(h, rs, 0);
    if font_set_changed() {
        return false;
    }
    assert!(h.state().canvas.building(), "crossing the 2x band rebuilds the viewport contents in the background");
    while h.state().canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _ = step_and_render(h, rs, 0);
    }
    let r3 = step_and_render(h, rs, 0);
    let (_, builds_after_zoom) = h.state().canvas.viewport_content().expect("active viewport content");
    let s3 = h.state().canvas.gpu_mesh_state();
    assert!(builds_after_zoom > builds_before_zoom);
    assert_ne!(s3.viewport_key, s2.viewport_key);
    assert!(gpu::layer_uploads(rs, LAYER_VIEWPORT) > vp_uploads_before_zoom);
    assert_aligned(h.state(), &r3, TARGET2, "viewport background rebuild");
    true
}

/// The hover highlight goes through the GPU and is uploaded once per hovered object: moving the
/// pointer along the object or panning keeps the uploaded vertex data (#4448: re-dashing a dense
/// block's outlines on the CPU every frame cost ~57 ms).
#[test]
fn hover_highlight_is_uploaded_once_per_hovered_object() {
    let rs = create_render_state();
    // A font-set change made by another test rebuilds the list, and a new list uploads the hover
    // highlight again (see `font_stamp`): repeat on a fresh app when that happened.
    for attempt in 0..SETTLE_ATTEMPTS {
        let stamp = font_stamp();
        if hover_upload_pass(&rs, || font_stamp() != stamp) {
            return;
        }
        eprintln!("gpu_origin_stability: the font set changed during attempt {attempt}; repeating");
    }
    panic!("the font set kept changing during every attempt");
}

/// One run of the hover upload checks on a fresh app. Returns `false` without asserting the upload
/// counts when `font_set_changed()` says the font set changed since the pass began.
fn hover_upload_pass(rs: &egui_wgpu::RenderState, font_set_changed: impl Fn() -> bool) -> bool {
    let mut d = Drawing::new_metric();
    let line = |y: f64| EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
    let a = d.add(&Space::Model, Common::default(), line(0.0)).unwrap();
    let b = d.add(&Space::Model, Common::default(), line(5.0)).unwrap();
    let mut session = Session::empty();
    session.open_drawing(d, "gpu-hover", None);
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(rs, None);
    let mut h = harness(app);
    // Nothing hovered yet: only the drawing's callback, so step without rendering.
    let step = |h: &mut Harness<'static, CadApp>| {
        let ctx = h.ctx.clone();
        h.state_mut().before_input(&ctx);
        h.step();
    };
    step(&mut h);
    h.state_mut().session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: Vec2::new(5.0, 2.5), height: 20.0, twist: 0.0 });
    step(&mut h);
    while h.state().canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        step(&mut h);
    }
    let hover = |h: &mut Harness<'static, CadApp>, at: Vec2| {
        let p = h.state().canvas.xf.unwrap().to_screen(at);
        h.event(egui::Event::PointerMoved(p));
        step_and_render(h, rs, 0)
    };
    let uploads0 = gpu::layer_uploads(rs, LAYER_HOVER);
    let r = hover(&mut h, Vec2::new(2.0, 0.0));
    assert_eq!(h.state().canvas.hover, Some(a));
    assert!(r.hl.lit > 0, "the hover highlight is drawn");
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(rs, LAYER_HOVER), uploads0 + 1);
    for x in [3.0, 4.0, 6.0] {
        let _ = hover(&mut h, Vec2::new(x, 0.0));
        assert_eq!(h.state().canvas.hover, Some(a));
    }
    h.state_mut().session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: Vec2::new(5.5, 2.5), height: 21.0, twist: 0.0 });
    let _ = hover(&mut h, Vec2::new(6.0, 0.0));
    assert_eq!(h.state().canvas.hover, Some(a));
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(rs, LAYER_HOVER), uploads0 + 1, "same object, moved pointer and view: no re-upload");
    let _ = hover(&mut h, Vec2::new(6.0, 5.0));
    assert_eq!(h.state().canvas.hover, Some(b));
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(rs, LAYER_HOVER), uploads0 + 2, "another object is uploaded");
    true
}

/// A hovered POINT (PDMODE 0, dashed hover by default) is a quad with both ends at the point: its
/// highlight is drawn whole, centred on the point, not with the half before it dashed away.
#[test]
fn hovered_point_highlight_is_whole_and_centred() {
    let rs = create_render_state();
    let mut d = Drawing::new_metric();
    let at = Vec2::new(5.0, 5.0);
    let p = d.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(at.x, at.y, 0.0), angle: 0.0 })).unwrap();
    let mut session = Session::empty();
    session.open_drawing(d, "gpu-hover-point", None);
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(&rs, None);
    let mut h = harness(app);
    let step = |h: &mut Harness<'static, CadApp>| {
        let ctx = h.ctx.clone();
        h.state_mut().before_input(&ctx);
        h.step();
    };
    step(&mut h);
    h.state_mut().session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: at, height: 20.0, twist: 0.0 });
    step(&mut h);
    while h.state().canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        step(&mut h);
    }
    let screen = h.state().canvas.xf.unwrap().to_screen(at);
    h.event(egui::Event::PointerMoved(screen));
    let r = step_and_render(&mut h, &rs, 0);
    assert_eq!(h.state().canvas.hover, Some(p));
    println!("point highlight: {} px at {:?}; drawn point: {} px at {:?}; point at {screen:?}", r.hl.lit, r.hl.centroid, r.draw.lit, r.draw.centroid);
    // With half of it dashed away the highlight was smaller than the point it outlines.
    assert!(r.hl.lit >= r.draw.lit && r.draw.lit > 0, "highlight {} px, drawn point {} px", r.hl.lit, r.draw.lit);
    assert!(r.hl.centroid.distance(screen) <= 0.75, "highlight centroid {:?} vs point {screen:?}", r.hl.centroid);
}

/// Closing the last drawing frees what was drawn of it, on the GPU too: it stayed in memory for as
/// long as the start page was shown. The next drawing is uploaded and drawn as the first was.
#[test]
fn closing_the_last_drawing_frees_its_meshes() {
    let rs = create_render_state();
    let open = |session: &mut Session| {
        let mut d = Drawing::new_metric();
        let handles = add_cross(&mut d, Vec2::new(5.0, 5.0), 2.0, Color::from_aci(1));
        session.open_drawing(d, "gpu-close", None);
        session.set_selection(handles.to_vec());
        session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: Vec2::new(5.0, 5.0), height: 20.0, twist: 0.0 });
    };
    let mut session = Session::empty();
    open(&mut session);
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(&rs, None);
    let mut h = harness(app);
    let first = step_and_render(&mut h, &rs, 0);
    assert!(first.draw.lit > 0 && first.hl.lit > 0);
    assert!(gpu::mesh_bytes(&rs) > 0);

    h.state_mut().session.execute("closeall", &json!({})).unwrap();
    h.step();
    assert_eq!(gpu::mesh_bytes(&rs), 0);
    assert!(h.state().canvas.list.is_none());

    open(&mut h.state_mut().session);
    h.state_mut().canvas.zoom_pending = false;
    let again = step_and_render(&mut h, &rs, 0);
    assert_eq!((again.draw.lit, again.hl.lit), (first.draw.lit, first.hl.lit));
}
