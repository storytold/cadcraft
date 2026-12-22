//! The rollover highlight of the object under the cursor is uploaded to the GPU once per hovered
//! object, like the selection's, and not rebuilt as egui shapes on every frame. An object of
//! millions of points (a block reference of a large drawing) cost seconds per frame that way, so
//! the app froze while the cursor was over it.

use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::gpu::{self, LAYER_HOVER};
use cadcraft_ui_egui::{CadApp, Services};
use egui_wgpu::ScreenDescriptor;
use serde_json::json;

use crate::gpu_origin_stability::{SETTLE_ATTEMPTS, font_stamp};
use crate::software_gpu::{self, SoftwareGpu};

const SIZE: egui::Vec2 = egui::vec2(1024.0, 768.0);

/// One frame of the app, its paint callbacks prepared on the GPU as the renderer does. Returns the
/// number of egui shapes painted and of GPU paint callbacks in it.
fn frame(app: &mut CadApp, ctx: &egui::Context, rs: &SoftwareGpu, events: Vec<egui::Event>) -> (usize, usize) {
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)), events, ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    let shapes = out.shapes.len();
    let callbacks: Vec<egui::epaint::ClippedPrimitive> =
        ctx.tessellate(out.shapes, 1.0).into_iter().filter(|p| matches!(p.primitive, egui::epaint::Primitive::Callback(_))).collect();
    let screen = ScreenDescriptor { size_in_pixels: [SIZE.x as u32, SIZE.y as u32], pixels_per_point: 1.0 };
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    let mut submit = rs.renderer.write().update_buffers(&rs.device, &rs.queue, &mut encoder, &callbacks, &screen);
    submit.push(encoder.finish());
    rs.queue.submit(submit);
    (shapes, callbacks.len())
}

/// A zigzag of `n` segments across x in 0..100, around y = 50: a polyline whose dashed outline
/// on the CPU is one egui shape per dash, thousands in all.
fn zigzag(n: usize) -> Vec<[f64; 2]> {
    (0..=n).map(|i| [i as f64 * 100.0 / n as f64, 50.0 + (i % 2) as f64 * 10.0]).collect()
}

#[test]
fn the_hovered_objects_highlight_is_uploaded_once_not_rebuilt_every_frame() {
    // A font-set change made by another test rebuilds the list, and a new list uploads the hover
    // highlight again (see `font_stamp`): repeat on a fresh app when that happened.
    for attempt in 0..SETTLE_ATTEMPTS {
        let stamp = font_stamp();
        if upload_pass(|| font_stamp() != stamp) {
            return;
        }
        eprintln!("hover_highlight_gpu: the font set changed during attempt {attempt}; repeating");
    }
    panic!("the font set kept changing during every attempt");
}

/// One run on a fresh app and GPU. Returns `false` without asserting an upload count when
/// `font_set_changed()` says the font set changed since the pass began.
fn upload_pass(font_set_changed: impl Fn() -> bool) -> bool {
    let rs = software_gpu::render_state();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.canvas.zoom_pending = false;
    app.set_wgpu(&rs, None);
    app.run("pline", json!({ "vertices": zigzag(4000), "closed": false })).unwrap();
    app.run("line", json!({ "points": [[0, 10], [100, 10]] })).unwrap();
    app.run("view.set", json!({ "center": [50, 40], "height": 80 })).unwrap();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    frame(&mut app, &ctx, &rs, Vec::new());
    frame(&mut app, &ctx, &rs, Vec::new());
    // A display list rebuilt in the background while the pointer is over an object would upload
    // its highlight again: let every rebuild land before the counts below start.
    while app.canvas.building() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        frame(&mut app, &ctx, &rs, Vec::new());
    }
    let xf = app.canvas.xf.expect("canvas transform");

    // No pointer over the canvas: nothing hovered, nothing uploaded for it.
    let (shapes_away, callbacks_away) = frame(&mut app, &ctx, &rs, vec![egui::Event::PointerGone]);
    assert_eq!(app.canvas.hover, None);
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(&rs, LAYER_HOVER), 0);

    // On the plain line, then on a vertex of the polyline.
    let on_line = xf.to_screen(Vec2::new(30.0, 10.0));
    let on_zigzag = xf.to_screen(Vec2::new(40.0, 50.0));
    let (shapes_line, callbacks_line) = frame(&mut app, &ctx, &rs, vec![egui::Event::PointerMoved(on_line)]);
    let line = app.canvas.hover.expect("the line is hovered");
    // What the user pays per frame: the highlight is no egui shapes (a dashed outline on the CPU is
    // one shape per dash).
    assert!(shapes_line <= shapes_away + 40, "{shapes_line} shapes with the line hovered, {shapes_away} without");
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(&rs, LAYER_HOVER), 1, "the line's highlight is uploaded");
    assert_eq!(callbacks_line, callbacks_away + 1, "the highlight is one GPU paint callback");

    let mut shapes_zigzag = 0;
    for _ in 0..3 {
        shapes_zigzag = frame(&mut app, &ctx, &rs, vec![egui::Event::PointerMoved(on_zigzag)]).0;
    }
    let zigzag_handle = app.canvas.hover.expect("the polyline is hovered");
    assert_ne!(zigzag_handle, line);
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(&rs, LAYER_HOVER), 2, "one upload for the polyline, however many frames it stays hovered");
    // Its 4,000 segments are not painted as shapes: the count is the same as with no hover.
    assert!(shapes_zigzag <= shapes_away + 40, "{shapes_zigzag} shapes with the polyline hovered, {shapes_away} without");

    // The pointer moves along the same object: still the same upload.
    let along = xf.to_screen(Vec2::new(40.0 + 100.0 / 4000.0, 60.0));
    frame(&mut app, &ctx, &rs, vec![egui::Event::PointerMoved(along)]);
    assert_eq!(app.canvas.hover, Some(zigzag_handle));
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(&rs, LAYER_HOVER), 2, "moving over the same object uploads nothing");

    // Back to the line: it is uploaded again (the mesh holds one object).
    frame(&mut app, &ctx, &rs, vec![egui::Event::PointerMoved(on_line)]);
    assert_eq!(app.canvas.hover, Some(line));
    if font_set_changed() {
        return false;
    }
    assert_eq!(gpu::layer_uploads(&rs, LAYER_HOVER), 3);
    true
}
