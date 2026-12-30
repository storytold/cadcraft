//! A clipped layout viewport's contents and selection highlight are clipped on the GPU (#688):
//! the outline is drawn into the stencil buffer as a triangle fan that flips a bit (even-odd),
//! and they draw only where it is set. Renders through the canvas pipelines into an offscreen
//! colour + stencil target and reads the pixels back.

use std::sync::Arc;

use cadcraft_engine::doc::Handle;
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::render::{DPrim, DisplayList, Kind};
use cadcraft_ui_egui::gpu::{
    self, CanvasCallback, GpuFaults, LAYER_DRAWING, LAYER_HIGHLIGHT, LAYER_MASK, LAYER_VIEWPORT, MeshSlot, Stencil, Weights,
};
use egui_wgpu::wgpu;
use egui_wgpu::{CallbackTrait, ScreenDescriptor};

const SIZE: u32 = 64;
const STENCIL: wgpu::TextureFormat = wgpu::TextureFormat::Stencil8;

/// A display list of one black filled polygon given as triangles.
fn tris(pts: Vec<Vec2>) -> DisplayList {
    let len = pts.len() as u32;
    let bounds = Bounds2::from_points(pts.iter().copied());
    let prim =
        DPrim { handle: Handle(1), color: cadcraft_color::Rgb(0, 0, 0), aci7: false, lw: 0.0, transparency: 0, kind: Kind::Tris, start: 0, len };
    DisplayList { prims: vec![prim], tris: pts, bounds, ..Default::default() }
}

/// A triangle fan over `outline` (what the canvas masks a clipped viewport with).
fn fan(outline: &[Vec2]) -> DisplayList {
    let mut t = Vec::new();
    for w in outline[1..].windows(2) {
        t.extend_from_slice(&[outline[0], w[0], w[1]]);
    }
    tris(t)
}

/// A callback drawing `list` on `layer`, one world unit per pixel, world (32, 32) at the centre.
fn callback(list: &DisplayList, layer: usize, key: u64, stencil: Stencil) -> CanvasCallback {
    let slot: MeshSlot = Arc::default();
    *slot.lock().unwrap() = Some(gpu::build_mesh(list, Vec2::ZERO, cadcraft_color::Rgb(255, 255, 255), Weights::Off));
    CanvasCallback {
        key,
        slot,
        offset: [-32.0, -32.0],
        scale: 1.0,
        center: [32.0, 32.0],
        layer,
        xform: gpu::IDENTITY_XFORM,
        dash: 0.0,
        points_per_mm: 0.0,
        stencil,
        surround: None,
    }
}

/// Render the callbacks in order into a white target with a cleared stencil buffer; returns
/// whether each pixel came out dark, row by row from the top.
fn render(rs: &egui_wgpu::RenderState, callbacks: &[CanvasCallback]) -> Vec<bool> {
    let (device, queue) = (&rs.device, &rs.queue);
    let extent = wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 };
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
    let stencil = texture(STENCIL, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let (color_view, stencil_view) = (color.create_view(&Default::default()), stencil.create_view(&Default::default()));
    let screen = ScreenDescriptor { size_in_pixels: [SIZE, SIZE], pixels_per_point: 1.0 };
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut renderer = rs.renderer.write();
    for cb in callbacks {
        let _ = cb.prepare(device, queue, &screen, &mut encoder, &mut renderer.callback_resources);
    }
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &stencil_view,
                    depth_ops: None,
                    stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
                }),
                ..Default::default()
            })
            .forget_lifetime();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE as f32, SIZE as f32));
        for cb in callbacks {
            let info = egui::PaintCallbackInfo { viewport: rect, clip_rect: rect, pixels_per_point: 1.0, screen_size_px: [SIZE, SIZE] };
            cb.paint(info, &mut pass, &renderer.callback_resources);
        }
    }
    let row = SIZE * 4;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * SIZE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(SIZE) },
        },
        extent,
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) }).unwrap();
    let pixels = buffer.slice(..).get_mapped_range().unwrap();
    pixels.chunks(4).map(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 300).collect()
}

fn dark(px: &[bool], x: u32, y: u32) -> bool {
    px[(y * SIZE + x) as usize]
}

#[test]
fn clipped_viewport_contents_draw_only_inside_their_outline() {
    let rs = crate::software_gpu::render_state();
    let faults = Arc::new(GpuFaults::default());
    let target = gpu::install(&rs, &faults, Some(STENCIL));
    assert_eq!(target.stencil, Some(STENCIL));
    // The contents: a black square over the whole target.
    let square = |key| {
        let (a, b, c, d) = (Vec2::new(0.0, 0.0), Vec2::new(64.0, 0.0), Vec2::new(64.0, 64.0), Vec2::new(0.0, 64.0));
        callback(&tris(vec![a, b, c, a, c, d]), LAYER_VIEWPORT, key, Stencil::Inside)
    };

    // A circle of radius 20 about the centre (screen and world agree at the centre; y is up).
    let circle: Vec<Vec2> =
        (0..=64).map(|i| f64::from(i) * std::f64::consts::TAU / 64.0).map(|a| Vec2::new(32.0 + 20.0 * a.cos(), 32.0 + 20.0 * a.sin())).collect();
    let px = render(&rs, &[callback(&fan(&circle), LAYER_MASK, 1, Stencil::Mask), square(2)]);
    assert!(dark(&px, 32, 32) && dark(&px, 45, 32) && dark(&px, 32, 18));
    assert!(!dark(&px, 4, 4) && !dark(&px, 60, 60) && !dark(&px, 58, 32) && !dark(&px, 32, 58));

    // A concave L: the fan covers the notch twice, which leaves it unmasked.
    let l = [(8.0, 8.0), (56.0, 8.0), (56.0, 24.0), (24.0, 24.0), (24.0, 56.0), (8.0, 56.0), (8.0, 8.0)].map(|(x, y)| Vec2::new(x, y));
    let px = render(&rs, &[callback(&fan(&l), LAYER_MASK, 3, Stencil::Mask), square(4)]);
    // World (16, 40) is screen (16, 24); world (40, 16) is screen (40, 48); the notch, world
    // (40, 40), is screen (40, 24).
    assert!(dark(&px, 16, 24) && dark(&px, 40, 48), "inside both arms of the L");
    assert!(!dark(&px, 40, 24), "the notch is outside");
    assert!(!dark(&px, 2, 2) && !dark(&px, 60, 60));

    // The selection highlight inside a clipped viewport stays inside its outline too: a wide
    // line across the whole target at world y 32, masked by the circle.
    let line = DisplayList {
        prims: vec![DPrim {
            handle: Handle(1),
            color: cadcraft_color::Rgb(0, 0, 0),
            aci7: false,
            lw: 0.0,
            transparency: 0,
            kind: Kind::Polyline,
            start: 0,
            len: 2,
        }],
        verts: vec![Vec2::new(0.0, 32.0), Vec2::new(64.0, 32.0)],
        bounds: Bounds2::new(Vec2::new(0.0, 32.0), Vec2::new(64.0, 32.0)),
        ..Default::default()
    };
    let slot: MeshSlot = Arc::default();
    *slot.lock().unwrap() = Some(gpu::build_highlight_mesh(&line, &[0], Vec2::ZERO, [0, 0, 0, 255], 3.0, false));
    let highlight = CanvasCallback { slot, layer: LAYER_HIGHLIGHT, ..callback(&line, LAYER_HIGHLIGHT, 6, Stencil::Inside) };
    let px = render(&rs, &[callback(&fan(&circle), LAYER_MASK, 1, Stencil::Mask), highlight]);
    assert!(dark(&px, 32, 32) && dark(&px, 20, 32) && dark(&px, 44, 32), "inside the circle");
    assert!(!dark(&px, 4, 32) && !dark(&px, 60, 32), "outside it");

    // Without a mask, Off draws everywhere.
    let mut off = square(5);
    off.stencil = Stencil::Off;
    let px = render(&rs, &[off]);
    assert!(px.iter().all(|d| *d));
    // wgpu reported nothing (validation errors land in the faults instead of panicking).
    assert_eq!(faults.take(), None);
}

/// A layout's lines are as wide as on its paper at the current zoom, never vanish when zoomed out,
/// and end round like the plot's (#4621). The same vertex data serves every zoom.
#[test]
fn a_layouts_lines_widen_with_the_zoom_and_end_round() {
    let rs = crate::software_gpu::render_state();
    let faults = Arc::new(GpuFaults::default());
    gpu::install(&rs, &faults, Some(STENCIL));
    // Two millimetres wide, from world (20, 32) to (44, 32).
    let line = DisplayList {
        prims: vec![DPrim {
            handle: Handle(1),
            color: cadcraft_color::Rgb(0, 0, 0),
            aci7: false,
            lw: 2.0,
            transparency: 0,
            kind: Kind::Polyline,
            start: 0,
            len: 2,
        }],
        verts: vec![Vec2::new(20.0, 32.0), Vec2::new(44.0, 32.0)],
        bounds: Bounds2::new(Vec2::new(20.0, 32.0), Vec2::new(44.0, 32.0)),
        ..Default::default()
    };
    let slot: MeshSlot = Arc::default();
    *slot.lock().unwrap() = Some(gpu::build_mesh(&line, Vec2::ZERO, cadcraft_color::Rgb(255, 255, 255), Weights::Paper(1.0)));
    let at = |points_per_mm| CanvasCallback { slot: slot.clone(), points_per_mm, ..callback(&line, LAYER_DRAWING, 1, Stencil::Off) };
    let height = |px: &[bool]| (0..SIZE).filter(|y| dark(px, 32, *y)).count();

    let near = render(&rs, &[at(10.0)]);
    let middle = render(&rs, &[at(5.0)]);
    let far = render(&rs, &[at(0.001)]);
    assert!(height(&near).abs_diff(20) <= 1, "two millimetres at ten points each: {}", height(&near));
    assert_eq!(height(&near), 2 * height(&middle), "twice as wide at twice the zoom");
    assert_eq!(height(&far), 1, "a hairline once it is narrower than a pixel");
    // Ten pixels past the end is the tip of the round end; the corner of a square one is outside.
    assert!(dark(&near, 52, 32) && !dark(&near, 52, 24) && !dark(&near, 52, 40), "a round end");
    assert_eq!(gpu::layer_uploads(&rs, LAYER_DRAWING), 1, "zooming uploads nothing");
    assert_eq!(faults.take(), None);
}

/// A line of lineweight 0 in front of a wide one shows on a layout, as it plots.
#[test]
fn a_layouts_hairline_shows_in_front_of_a_wide_line() {
    let rs = crate::software_gpu::render_state();
    let faults = Arc::new(GpuFaults::default());
    gpu::install(&rs, &faults, Some(STENCIL));
    let verts = vec![Vec2::new(8.0, 32.0), Vec2::new(56.0, 32.0)];
    let line = |shade, lw| DPrim {
        handle: Handle(1),
        color: cadcraft_color::Rgb(shade, shade, shade),
        aci7: false,
        lw,
        transparency: 0,
        kind: Kind::Polyline,
        start: 0,
        len: 2,
    };
    let black_rows = |key, prims| {
        let list = DisplayList { prims, bounds: Bounds2::from_points(verts.iter().copied()), verts: verts.clone(), ..Default::default() };
        let slot: MeshSlot = Arc::default();
        *slot.lock().unwrap() = Some(gpu::build_mesh(&list, Vec2::ZERO, cadcraft_color::Rgb(255, 255, 255), Weights::Paper(5.0)));
        let px = render(&rs, &[CanvasCallback { slot, points_per_mm: 5.0, ..callback(&list, LAYER_DRAWING, key, Stencil::Off) }]);
        (0..SIZE).filter(|y| dark(&px, 32, *y)).count()
    };
    let (wide, white_hairline) = (line(0, 2.0), line(255, 0.0));
    let alone = black_rows(1, vec![wide]);
    assert!(alone > 2);
    assert_eq!(black_rows(2, vec![wide, white_hairline]), alone - 1, "the hairline is drawn over the wide line");
    assert_eq!(black_rows(3, vec![white_hairline, wide]), alone, "and under it when it is behind");
    assert_eq!(faults.take(), None);
}
