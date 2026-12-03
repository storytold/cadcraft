//! GPU canvas: draws the drawing's display list with an `egui_wgpu` paint callback.
//!
//! The display list is converted once per (document, revision, tessellation band, background,
//! lineweight display, vertex origin) into vertex data ([`MeshData`]) and uploaded to wgpu
//! buffers; each frame only a small view uniform changes. Positions are stored as f32 relative to
//! a per-build origin so large world coordinates keep their precision; at deep zoom the origin
//! follows the view (see [`choose_origin`]).
//!
//! Batches: filled triangles (TriangleList), 1-px hairlines (LineList), and instanced screen-space
//! quads for wide lineweights and point markers. Within a draw-order group fills are drawn first,
//! then lines on top. A wipeout starts a new group (see [`MeshData::breaks`]): its
//! background-coloured mask is drawn after everything before it and under everything after it. So
//! does a fill that overlaps lines or points drawn before it in its group, so a fill brought to
//! front covers them (up to [`MAX_FILL_BREAKS`] per list). The shader only uses vertex buffers and
//! one uniform buffer, so it runs on WebGPU and WebGL2.
//!
//! Infinite lines (xline/ray) and all overlays stay egui shapes (see `canvas.rs`), and the
//! canvas falls back to the CPU path when no wgpu render state was handed to the app.

use std::sync::{Arc, Mutex};

use cadcraft_color::Rgb;
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{DisplayList, Kind};
use egui_wgpu::wgpu;
use egui_wgpu::wgpu::util::DeviceExt;

use crate::switch::Switch;

/// Line/triangle vertex: position (2 × f32, relative to the origin) + sRGB colour (4 × u8,
/// premultiplied by its alpha: transparent objects blend with what is under them).
const VERTEX_SIZE: usize = 12;
/// Wide-line / point instance: a, b (2 × f32 each) + colour (4 × u8) + width in points (f32) +
/// length along its polyline before `a`, in world units (f32; dashing).
const INSTANCE_SIZE: usize = 28;
/// Vertices (or instances) per GPU buffer; divisible by 2 and 3 so no primitive straddles two.
const CHUNK: usize = 4_194_300;
/// Point markers are 1.5 × 1.5 points (as on the CPU path).
const POINT_SIZE: f32 = 1.5;
/// Most draw-order groups started per list because a fill overlaps lines drawn before it (see
/// [`build_mesh`]). Past it, later fills go under their group's lines as before, so a drawing of
/// many such fills never costs more than about three times this many draw calls.
const MAX_FILL_BREAKS: usize = 2048;

/// How the native window presents frames (`NativeOptions::wgpu_options.surface`).
///
/// The canvas hides the OS pointer and draws its own crosshair, so every frame the swapchain holds
/// back is visible as cursor lag. With FIFO (vsync) wgpu asks for one queued frame, but Vulkan
/// clamps that to the driver's minimum swapchain size, which is three images on X11 (two frames
/// queued behind the one on screen; Windows DX12 honours one). `low_latency` (the
/// app passes it on Linux/BSD) prefers a mode that never queues: `AutoNoVsync` picks Immediate,
/// then Mailbox, then falls back to FIFO, so it is valid on every surface; under a compositor the
/// compositor still syncs to the display. `vsync` is the `CADCRAFT_VSYNC` override: `1`/`on`
/// forces FIFO (tear-free without a compositor), `0`/`off` forces the low-latency mode.
pub fn surface_config(vsync: Switch, low_latency: bool) -> egui_wgpu::SurfaceConfig {
    let no_vsync = !vsync.or(!low_latency);
    egui_wgpu::SurfaceConfig {
        present_mode: if no_vsync { wgpu::PresentMode::AutoNoVsync } else { wgpu::PresentMode::AutoVsync },
        desired_maximum_frame_latency: Some(1),
    }
}

/// Frame-rate cap for presenting without vsync. Nothing else paces frames then (on X11; Wayland
/// still throttles to the compositor), so a 1000 Hz mouse made the app render ~900 frames per
/// second and keep a CPU core busy. Waiting out the rest of a short minimum interval adds at most
/// that interval of input age, far less than a vsync queue.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
pub struct FrameCap {
    min: std::time::Duration,
    next: Option<std::time::Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FrameCap {
    /// At most `max_fps` frames per second.
    pub fn new(max_fps: u32) -> Self {
        FrameCap { min: std::time::Duration::from_secs(1) / max_fps.max(1), next: None }
    }

    /// How long a frame starting at `now` waits; records when the following one may start.
    pub fn wait_at(&mut self, now: std::time::Instant) -> std::time::Duration {
        let wait = self.next.map_or(std::time::Duration::ZERO, |n| n.saturating_duration_since(now));
        self.next = now.checked_add(wait.saturating_add(self.min));
        wait
    }

    /// Block until this frame may start (call once per frame, at its start).
    pub fn wait(&mut self) {
        let wait = self.wait_at(std::time::Instant::now());
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}

/// The wgpu target the app renders into, recorded by [`install`].
#[derive(Clone, Copy, Debug)]
pub struct GpuTarget {
    pub format: wgpu::TextureFormat,
    /// The stencil buffer format of the render pass, when it has one (the native window asks
    /// for one): clipped viewports are clipped with it.
    pub stencil: Option<wgpu::TextureFormat>,
}

/// CPU-side vertex data for one display list, waiting to be uploaded.
#[derive(Default)]
pub struct MeshData {
    pub lines: Vec<u8>,
    pub tris: Vec<u8>,
    pub quads: Vec<u8>,
    /// Draw-order breaks, one before each wipeout mask and before each fill that overlaps lines
    /// or points earlier in its group: the fill vertices, line vertices and quad instances drawn
    /// before it. Each group is drawn fills, lines, quads in turn.
    pub breaks: Vec<[usize; 3]>,
    /// The vertex buffers already created from this data (see [`MeshData::upload_now`]); the
    /// paint callback then only swaps them in.
    uploaded: Option<Uploaded>,
}

/// GPU buffers made ahead of the frame that draws them.
struct Uploaded {
    lines: Vec<Batch>,
    tris: Vec<Batch>,
    quads: Vec<Batch>,
}

impl MeshData {
    /// Create the vertex buffers now, on the calling thread, and let the CPU copy go. Making a
    /// buffer zero-fills and copies it: about 0.35 s for a million-primitive drawing, which a
    /// background rebuild does off the UI thread (see `canvas::rebuild`).
    pub fn upload_now(&mut self, device: &wgpu::Device) {
        let usage = wgpu::BufferUsages::VERTEX;
        self.uploaded = Some(Uploaded {
            lines: upload(device, "cad_lines", &self.lines, VERTEX_SIZE, usage),
            tris: upload(device, "cad_fills", &self.tris, VERTEX_SIZE, usage),
            quads: upload(device, "cad_quads", &self.quads, INSTANCE_SIZE, usage),
        });
        self.lines = Vec::new();
        self.tris = Vec::new();
        self.quads = Vec::new();
    }

    pub fn line_vertices(&self) -> usize {
        self.lines.len() / VERTEX_SIZE
    }
    pub fn tri_vertices(&self) -> usize {
        self.tris.len() / VERTEX_SIZE
    }
    pub fn quad_instances(&self) -> usize {
        self.quads.len() / INSTANCE_SIZE
    }
}

fn rel(p: Vec2, origin: Vec2) -> [f32; 2] {
    [(p.x - origin.x) as f32, (p.y - origin.y) as f32]
}

fn push_vertex(out: &mut Vec<u8>, p: [f32; 2], c: [u8; 4]) {
    out.extend_from_slice(&p[0].to_le_bytes());
    out.extend_from_slice(&p[1].to_le_bytes());
    out.extend_from_slice(&c);
}

fn push_instance(out: &mut Vec<u8>, a: [f32; 2], b: [f32; 2], c: [u8; 4], width: f32, start: f32) {
    for v in [a[0], a[1], b[0], b[1]] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&c);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
}

/// Lineweight in screen points for a primitive (as on the CPU path), or `None` for a hairline.
pub fn wide_width(lw: f32, lwdisplay: bool) -> Option<f32> {
    if !lwdisplay || lw <= 0.0 {
        return None;
    }
    let w = (lw * 3.78).clamp(1.0, 12.0);
    (w > 1.0).then_some(w)
}

/// `c` with alpha `a`, premultiplied (as the pipelines blend).
fn premultiplied(c: Rgb, a: u8) -> [u8; 4] {
    let k = |v: u8| u8::try_from((u32::from(v) * u32::from(a) + 127) / 255).unwrap_or(v);
    [k(c.0), k(c.1), k(c.2), a]
}

/// Which cells of a 128 × 128 grid over a display list's bounds the lines and points of the
/// current draw-order group touch (by bounding box), so a later fill can tell whether it overlaps
/// any of them. One bit per cell: marking or testing a box costs one OR or AND per row it spans.
///
/// Wide lines and point markers are drawn a number of screen points across, so how far they reach
/// past their centreline in world units depends on the zoom, which the mesh outlives. Their
/// footprint is unknown here: once the group has one, every later fill in it counts as over it.
struct StrokeGrid {
    min: Vec2,
    /// Cells per world unit along x and y (0 when the bounds have no width or height).
    scale: Vec2,
    rows: [u128; 128],
    empty: bool,
    /// The group has a stroke drawn wider than its centreline (see [`StrokeGrid::add_wide`]).
    wide: bool,
}

impl StrokeGrid {
    fn new(area: &Bounds2) -> StrokeGrid {
        let s = |len: f64| if len.is_finite() && len > 0.0 { 128.0 / len } else { 0.0 };
        let min = if area.is_empty() { Vec2::ZERO } else { area.min };
        StrokeGrid { min, scale: Vec2::new(s(area.width()), s(area.height())), rows: [0; 128], empty: true, wide: false }
    }

    /// The column bits and row range `b` covers, clamped to the grid (a side that isn't finite
    /// reaches the grid's edge), or `None` for an empty box.
    fn span(&self, b: &Bounds2) -> Option<(u128, std::ops::RangeInclusive<usize>)> {
        if b.is_empty() {
            return None;
        }
        let c = |v: f64, min: f64, scale: f64, edge: usize| {
            let i = ((v - min) * scale).floor();
            if i.is_finite() { i.clamp(0.0, 127.0) as usize } else { edge }
        };
        let (x0, x1) = (c(b.min.x, self.min.x, self.scale.x, 0), c(b.max.x, self.min.x, self.scale.x, 127));
        let (y0, y1) = (c(b.min.y, self.min.y, self.scale.y, 0), c(b.max.y, self.min.y, self.scale.y, 127));
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        Some(((u128::MAX >> (127 - (x1 - x0))) << x0, y0.min(y1)..=y0.max(y1)))
    }

    fn add(&mut self, b: &Bounds2) {
        if let Some((bits, rows)) = self.span(b) {
            for r in self.rows.get_mut(rows).into_iter().flatten() {
                *r |= bits;
            }
            self.empty = false;
        }
    }

    /// A stroke whose screen-sized footprint can reach any later fill at some zoom.
    fn add_wide(&mut self) {
        self.wide = true;
    }

    fn hits(&self, b: &Bounds2) -> bool {
        if self.wide {
            return !b.is_empty();
        }
        !self.empty && self.span(b).is_some_and(|(bits, rows)| self.rows.get(rows).is_some_and(|rs| rs.iter().any(|r| r & bits != 0)))
    }

    fn clear(&mut self) {
        if !self.empty {
            self.rows = [0; 128];
            self.empty = true;
        }
        self.wide = false;
    }
}

/// Convert a display list into vertex data relative to `origin`, colours resolved against `bg`.
///
/// Each array is counted first and allocated once at its final size. Grown by doubling, the quads
/// (wide-line segments and point markers) of a list near its budget passed 1 GiB, and their next
/// size was more than one allocation can take on a 32-bit target (the web build), which panics
/// with "capacity overflow" (#1603). For a list within the display budget (`MAX_DISPLAY_POINTS`,
/// 64M points) no array here passes 1.8 GB.
pub fn build_mesh(list: &DisplayList, origin: Vec2, bg: Rgb, lwdisplay: bool) -> MeshData {
    let (mut lines, mut quads) = (0usize, 0usize);
    for prim in &list.prims {
        let n = list.points(prim).len();
        match prim.kind {
            Kind::Polyline if wide_width(prim.lw, lwdisplay).is_some() => quads = quads.saturating_add(n.saturating_sub(1)),
            Kind::Polyline => lines = lines.saturating_add(n.saturating_sub(1).saturating_mul(2)),
            Kind::Point => quads = quads.saturating_add(n.min(1)),
            _ => {}
        }
    }
    let mut m = MeshData {
        lines: Vec::with_capacity(lines.saturating_mul(VERTEX_SIZE)),
        tris: Vec::with_capacity(list.tris.len().saturating_mul(VERTEX_SIZE)),
        quads: Vec::with_capacity(quads.saturating_mul(INSTANCE_SIZE)),
        breaks: Vec::new(),
        uploaded: None,
    };
    // The lines and points of the current group, so a fill over ones drawn before it starts a new
    // group and covers them (draw order). Only kept when the list has fills, and only for
    // MAX_FILL_BREAKS breaks.
    let mut strokes = list.prims.iter().any(|p| p.kind == Kind::Tris).then(|| StrokeGrid::new(&list.bounds));
    let mut fill_breaks = 0usize;
    for prim in &list.prims {
        let col = premultiplied(prim.display_rgb(bg), prim.alpha());
        let pts = list.points(prim);
        if let Some(s) = strokes.as_mut() {
            match prim.kind {
                // Hairlines by their bounds; wide lines and point markers reach past them by a
                // screen width (see StrokeGrid).
                Kind::Polyline if wide_width(prim.lw, lwdisplay).is_none() => s.add(&Bounds2::from_points(pts.iter().copied())),
                Kind::Polyline | Kind::Point => s.add_wide(),
                Kind::Tris if s.hits(&Bounds2::from_points(pts.iter().copied())) => {
                    m.breaks.push([m.tri_vertices(), m.line_vertices(), m.quad_instances()]);
                    s.clear();
                    fill_breaks += 1;
                    if fill_breaks >= MAX_FILL_BREAKS {
                        strokes = None;
                    }
                }
                Kind::Mask => s.clear(),
                Kind::Tris | Kind::Infinite { .. } | Kind::Image { .. } => {}
            }
        }
        match prim.kind {
            Kind::Polyline => match wide_width(prim.lw, lwdisplay) {
                Some(w) => {
                    for s in pts.windows(2) {
                        if let [a, b] = s {
                            push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), col, w, 0.0);
                        }
                    }
                }
                None => {
                    for s in pts.windows(2) {
                        if let [a, b] = s {
                            push_vertex(&mut m.lines, rel(*a, origin), col);
                            push_vertex(&mut m.lines, rel(*b, origin), col);
                        }
                    }
                }
            },
            Kind::Tris => {
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), col);
                    }
                }
            }
            Kind::Mask => {
                m.breaks.push([m.tri_vertices(), m.line_vertices(), m.quad_instances()]);
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), [bg.0, bg.1, bg.2, 255]);
                    }
                }
            }
            Kind::Point => {
                if let Some(q) = pts.first() {
                    let p = rel(*q, origin);
                    push_instance(&mut m.quads, p, p, col, POINT_SIZE, 0.0);
                }
            }
            // Drawn on the CPU each frame (clipped to the view).
            Kind::Infinite { .. } => {}
            // Drawn by the canvas as a textured mesh.
            Kind::Image { .. } => {}
        }
    }
    m
}

/// Vertex data drawing primitives `prims` of `list` in `color` (the selection highlight), as on
/// the CPU path: lines `width` points wide, and fills filled, or with `dashed` (SELECTIONEFFECT 0;
/// the callback's `dash` dashes the lines) outlined. A wipeout is always outlined, since filling it
/// would hide the drawing; infinite lines are left to the CPU (they are clipped per frame).
///
/// Each array is counted first and allocated once at its final size, as in [`build_mesh`]: grown
/// by doubling, the quads of a selection of more than about 38 million segments passed 1 GiB, and
/// their next size was more than one allocation can take on the web build (#1603). Fill outlines
/// are worked out once, while counting, and kept until they are drawn.
pub fn build_highlight_mesh(list: &DisplayList, prims: &[usize], origin: Vec2, color: [u8; 4], width: f32, dashed: bool) -> MeshData {
    let selected = || prims.iter().filter_map(|&i| list.prims.get(i));
    // As many as the loop below draws, kind by kind.
    let (mut tris, mut quads) = (0usize, 0usize);
    let mut outlines = Vec::new();
    for prim in selected() {
        let n = list.points(prim).len();
        match prim.kind {
            Kind::Polyline => quads = quads.saturating_add(n.saturating_sub(1)),
            Kind::Point => quads = quads.saturating_add(n.min(1)),
            Kind::Tris if !dashed => tris = tris.saturating_add(n / 3 * 3),
            Kind::Tris | Kind::Mask => {
                let lines = list.fill_outlines(prim);
                quads = lines.iter().fold(quads, |q, line| q.saturating_add(line.len().saturating_sub(1)));
                outlines.push(lines);
            }
            Kind::Infinite { .. } => {}
            Kind::Image { .. } => quads = quads.saturating_add(n),
        }
    }
    let mut m = MeshData {
        tris: Vec::with_capacity(tris.saturating_mul(VERTEX_SIZE)),
        quads: Vec::with_capacity(quads.saturating_mul(INSTANCE_SIZE)),
        ..MeshData::default()
    };
    let mut outlines = outlines.into_iter();
    for prim in selected() {
        let pts = list.points(prim);
        match prim.kind {
            Kind::Polyline => {
                let mut run = 0.0;
                for s in pts.windows(2) {
                    if let [a, b] = s {
                        push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                        run += a.dist(*b);
                    }
                }
            }
            Kind::Point => {
                if let Some(q) = pts.first() {
                    let p = rel(*q, origin);
                    push_instance(&mut m.quads, p, p, color, 3.0, 0.0);
                }
            }
            Kind::Tris if !dashed => {
                let fill = translucent(color, HIGHLIGHT_FILL_ALPHA);
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), fill);
                    }
                }
            }
            Kind::Tris | Kind::Mask => {
                for line in outlines.next().unwrap_or_default() {
                    let mut run = 0.0;
                    for s in line.windows(2) {
                        if let [a, b] = s {
                            push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                            run += a.dist(*b);
                        }
                    }
                }
            }
            Kind::Infinite { .. } => {}
            Kind::Image { .. } => {
                let mut run = 0.0;
                for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
                    push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                    run += a.dist(*b);
                }
            }
        }
    }
    m
}

/// Maximum drift of a cached vertex origin from `view_center` (in multiples of `view_height`)
/// before re-centering to preserve `f32` GPU vertex precision.
const MAX_ORIGIN_DRIFT_FACTOR: f64 = 512.0;

/// The vertex origin for a display list seen at `view_center` / `view_height`: the list's centre
/// normally; at deep zoom (the view much smaller than the drawing) a point near the view, snapped
/// to a coarse power-of-two grid so consecutive zoom steps and panning re-upload rarely.
pub fn choose_origin(bounds: &Bounds2, view_center: Vec2, view_height: f64) -> Vec2 {
    let size = bounds.width().max(bounds.height());
    if bounds.is_empty()
        || !view_center.is_finite()
        || view_height.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
        || view_height * 2000.0 >= size
    {
        return if bounds.is_empty() { Vec2::ZERO } else { bounds.center() };
    }
    let raw = view_height * 64.0;
    if !raw.is_finite() || raw <= 0.0 {
        return bounds.center();
    }
    let exp = raw.log2().floor().clamp(-1000.0, 1000.0) as i32;
    let step = 2.0_f64.powi(exp);
    if !step.is_finite() || step <= 0.0 {
        return bounds.center();
    }
    let o = Vec2::new((view_center.x / step).round() * step, (view_center.y / step).round() * step);
    if o.is_finite() { o } else { bounds.center() }
}

/// Whether an already uploaded mesh's `origin` is still close enough to `view_center` for `f32`
/// vertex precision at `view_height`, avoiding needless GPU mesh rebuilds while zooming or panning.
pub fn origin_usable(origin: Vec2, bounds: &Bounds2, view_center: Vec2, view_height: f64) -> bool {
    if !origin.is_finite() {
        return false;
    }
    if bounds.is_empty() || !view_center.is_finite() || view_height.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return true;
    }
    let size = bounds.width().max(bounds.height());
    if view_height * 2000.0 >= size && origin == bounds.center() {
        return true;
    }
    let d = (view_center.x - origin.x).abs().max((view_center.y - origin.y).abs());
    d.is_finite() && d <= view_height * MAX_ORIGIN_DRIFT_FACTOR
}

/// Pending upload shared between the canvas (producer) and the paint callback (consumer).
pub type MeshSlot = Arc<Mutex<Option<MeshData>>>;

/// Per-frame parameters for the paint callback.
pub struct CanvasCallback {
    /// Identifies the mesh in `slot`; the GPU buffers are rebuilt when it changes.
    pub key: u64,
    pub slot: MeshSlot,
    /// (origin − view centre) in world units.
    pub offset: [f32; 2],
    /// Points per world unit.
    pub scale: f32,
    /// Canvas rect centre in points.
    pub center: [f32; 2],
    /// Which buffers to draw: [`LAYER_DRAWING`], [`LAYER_DRAG`], [`LAYER_HIGHLIGHT`] or
    /// [`LAYER_VIEWPORT`].
    pub layer: usize,
    /// Affine transform applied to the origin-relative positions before `offset`: the linear
    /// part (a, b, c, d as in `Mat3`) and the translation. [`IDENTITY_XFORM`] for the drawing.
    pub xform: [f32; 6],
    /// Dash period in points for wide lines (0 = solid): the selection highlight.
    pub dash: f32,
    /// How the draw uses the stencil buffer.
    pub stencil: Stencil,
}

/// How a [`CanvasCallback`] uses the stencil buffer ([`GpuTarget::stencil`]): a clipped
/// viewport's outline is drawn as a triangle fan that flips a stencil bit ([`Stencil::Mask`],
/// even-odd, as the outline clips on the CPU), then its contents draw only where the bit is set
/// ([`Stencil::Inside`]). The stencil is cleared every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stencil {
    #[default]
    Off,
    Mask,
    Inside,
}

/// The drawing's display list.
pub const LAYER_DRAWING: usize = 0;
/// The objects a MOVE/COPY/ROTATE/SCALE preview drags, uploaded once per drag.
pub const LAYER_DRAG: usize = 1;
/// The selection highlight, rebuilt only when the selection or the drawing changes.
pub const LAYER_HIGHLIGHT: usize = 2;
/// Model space seen through the active layout viewport, moved to its current view each frame.
pub const LAYER_VIEWPORT: usize = 3;
/// The outline of the active viewport when it is clipped (stencil only, see [`Stencil`]).
pub const LAYER_MASK: usize = 4;

/// Opacity of filled areas in the selection and hover highlight: see-through, so the lines and
/// text on (and under) a highlighted hatch stay visible, as the reference app's dot pattern does.
pub const HIGHLIGHT_FILL_ALPHA: f32 = 0.5;

/// `c` at `alpha` opacity, premultiplied (as the pipelines blend).
fn translucent(c: [u8; 4], alpha: f32) -> [u8; 4] {
    let a = alpha.clamp(0.0, 1.0);
    let m = |v: u8| (f32::from(v) * a).round() as u8;
    [m(c[0]), m(c[1]), m(c[2]), m(c[3])]
}
pub const IDENTITY_XFORM: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

struct Batch {
    buffer: wgpu::Buffer,
    count: u32,
}

/// One uploaded mesh with its own view uniform (each callback's transform differs).
struct Layer {
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    key: Option<u64>,
    uploads: u64,
    lines: Vec<Batch>,
    tris: Vec<Batch>,
    quads: Vec<Batch>,
    breaks: Vec<[usize; 3]>,
}

struct Resources {
    line_pipeline: wgpu::RenderPipeline,
    tri_pipeline: wgpu::RenderPipeline,
    quad_pipeline: wgpu::RenderPipeline,
    /// With a stencil buffer: the pipelines of [`Stencil::Mask`] and [`Stencil::Inside`].
    clipped: Option<ClipPipelines>,
    linear_out: bool,
    layers: Vec<Layer>,
}

struct ClipPipelines {
    /// Flips the stencil bit under each triangle; draws no colour.
    mask: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    tri: wgpu::RenderPipeline,
    quad: wgpu::RenderPipeline,
}

const UNIFORM_SIZE: u64 = 80;

const SHADER: &str = r#"
struct View {
    a: vec4<f32>, // offset x, offset y (world), scale (device px per unit), 1 = linear output
    b: vec4<f32>, // canvas centre x, y (device px), screen w, h (device px)
    c: vec4<f32>, // pixels per point, dash period in points (0 = solid)
    d: vec4<f32>, // transform linear part: a, b, c, d (x' = a x + c y, y' = b x + d y)
    e: vec4<f32>, // transform translation x, y (world, origin-relative)
};
@group(0) @binding(0) var<uniform> view: View;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    // Device pixels along a wide line from its start (dashing).
    @location(1) along: f32,
};

fn to_px(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(view.d.x * p.x + view.d.z * p.y, view.d.y * p.x + view.d.w * p.y) + view.e.xy;
    let w = (q + view.a.xy) * view.a.z;
    return vec2<f32>(view.b.x + w.x, view.b.y - w.y);
}

fn px_to_clip(px: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(px.x / view.b.z * 2.0 - 1.0, 1.0 - px.y / view.b.w * 2.0, 0.0, 1.0);
}

// `c` is premultiplied sRGB; a linear target gets it linearised, still premultiplied.
fn out_color(c: vec4<f32>) -> vec4<f32> {
    if (view.a.w > 0.5) {
        let s = c.rgb / max(c.a, 0.0001);
        let lo = s / 12.92;
        let hi = pow((s + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
        return vec4<f32>(select(hi, lo, s <= vec3<f32>(0.04045)) * c.a, c.a);
    }
    return c;
}

@vertex
fn vs_line(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> VOut {
    var o: VOut;
    o.pos = px_to_clip(to_px(pos));
    o.color = out_color(color);
    o.along = 0.0;
    return o;
}

@vertex
fn vs_quad(
    @builtin(vertex_index) vi: u32,
    @location(0) a: vec2<f32>,
    @location(1) b: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) width: f32,
    @location(4) start: f32,
) -> VOut {
    let pa = to_px(a);
    let pb = to_px(b);
    let d = pb - pa;
    let len = length(d);
    var dir = vec2<f32>(1.0, 0.0);
    if (len > 0.0001) {
        dir = d / len;
    }
    let n = vec2<f32>(-dir.y, dir.x);
    // Width arrives in points.
    let hw = 0.5 * width * view.c.x;
    let t = select(0.0, 1.0, vi == 1u || vi == 4u || vi == 5u);
    let s = select(-1.0, 1.0, vi == 2u || vi == 3u || vi == 5u);
    let along = mix(pa - dir * hw, pb + dir * hw, t);
    var o: VOut;
    o.pos = px_to_clip(along + n * hw * s);
    o.color = out_color(color);
    o.along = start * view.a.z + mix(-hw, len + hw, t);
    return o;
}

@fragment
fn fs_main(v: VOut) -> @location(0) vec4<f32> {
    if (view.c.y > 0.0) {
        // 6 on, 4 off (as the CPU selection highlight's dashes).
        if (fract(v.along / (view.c.y * view.c.x)) > 0.6) {
            discard;
        }
    }
    return v.color;
}
"#;

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x2, 1 => Unorm8x4];
    wgpu::VertexBufferLayout { array_stride: VERTEX_SIZE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS }
}

fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Float32, 4 => Float32];
    wgpu::VertexBufferLayout { array_stride: INSTANCE_SIZE as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &ATTRS }
}

impl Resources {
    fn new(device: &wgpu::Device, target: GpuTarget) -> Self {
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("cad_canvas"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("cad_canvas"), entries: &[entry(0)] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cad_canvas"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let layer = || {
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cad_canvas_view"),
                size: UNIFORM_SIZE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cad_canvas"),
                layout: &bgl,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
            });
            Layer { uniform, bind_group, key: None, uploads: 0, lines: Vec::new(), tris: Vec::new(), quads: Vec::new(), breaks: Vec::new() }
        };
        // A render pass with a stencil buffer needs every pipeline to name its format; only the
        // clipped-viewport pipelines read or write it.
        let face = |compare, pass_op| wgpu::StencilFaceState {
            compare,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op,
        };
        let stencil_state = |s: Stencil| {
            target.stencil.map(|format| {
                let stencil = match s {
                    Stencil::Off => wgpu::StencilState::default(),
                    Stencil::Mask => {
                        let f = face(wgpu::CompareFunction::Always, wgpu::StencilOperation::Invert);
                        wgpu::StencilState { front: f, back: f, read_mask: 1, write_mask: 1 }
                    }
                    Stencil::Inside => {
                        let f = face(wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep);
                        wgpu::StencilState { front: f, back: f, read_mask: 1, write_mask: 0 }
                    }
                };
                wgpu::DepthStencilState { format, depth_write_enabled: None, depth_compare: None, stencil, bias: wgpu::DepthBiasState::default() }
            })
        };
        let pipeline = |label: &str, vs: &str, topology: wgpu::PrimitiveTopology, buffer: wgpu::VertexBufferLayout<'static>, s: Stencil| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    buffers: &[Some(buffer)],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: stencil_state(s),
                multisample: wgpu::MultisampleState { count: 1, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target.format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: if s == Stencil::Mask { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL },
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::PrimitiveTopology::{LineList, TriangleList};
        Resources {
            line_pipeline: pipeline("cad_lines", "vs_line", LineList, vertex_layout(), Stencil::Off),
            tri_pipeline: pipeline("cad_fills", "vs_line", TriangleList, vertex_layout(), Stencil::Off),
            quad_pipeline: pipeline("cad_quads", "vs_quad", TriangleList, instance_layout(), Stencil::Off),
            clipped: target.stencil.map(|_| ClipPipelines {
                mask: pipeline("cad_clip_mask", "vs_line", TriangleList, vertex_layout(), Stencil::Mask),
                line: pipeline("cad_clip_lines", "vs_line", LineList, vertex_layout(), Stencil::Inside),
                tri: pipeline("cad_clip_fills", "vs_line", TriangleList, vertex_layout(), Stencil::Inside),
                quad: pipeline("cad_clip_quads", "vs_quad", TriangleList, instance_layout(), Stencil::Inside),
            }),
            linear_out: target.format.is_srgb(),
            layers: (0..=LAYER_MASK).map(|_| layer()).collect(),
        }
    }
}

fn upload(device: &wgpu::Device, label: &str, bytes: &[u8], stride: usize, usage: wgpu::BufferUsages) -> Vec<Batch> {
    bytes
        .chunks(CHUNK * stride)
        .filter(|c| c.len() >= stride)
        .map(|c| Batch {
            buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: c, usage }),
            count: u32::try_from(c.len() / stride).unwrap_or(0),
        })
        .collect()
}

/// GPU trouble wgpu reported: uncaptured errors (validation, out of memory) and the device being
/// lost (a driver reset or a hung GPU). wgpu's default handler panics on the first uncaptured
/// error, closing the app with any unsaved work (#602); the handlers [`install`] registers record
/// them here instead, and the app autosaves and tells the user (see `CadApp::gpu_fault_tick`).
#[derive(Debug, Default)]
pub struct GpuFaults {
    state: Mutex<FaultState>,
}

#[derive(Debug, Default)]
struct FaultState {
    errors: u64,
    errors_seen: u64,
    lost: bool,
    lost_seen: bool,
    last: String,
}

/// What [`GpuFaults::take`] reports.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuFault {
    /// Uncaptured errors so far (an invalid resource can fail again every frame).
    pub errors: u64,
    /// The device was lost: nothing more can be drawn until the app restarts.
    pub lost: bool,
    /// The latest error or device-lost message.
    pub message: String,
}

impl GpuFaults {
    /// Errors logged in full before only every 1000th is (a repeating error would flood the log).
    const LOGGED: u64 = 10;

    pub fn error(&self, message: String) {
        let Ok(mut s) = self.state.lock() else { return };
        s.errors += 1;
        if s.errors <= Self::LOGGED || s.errors % 1000 == 0 {
            log::error!("wgpu error #{}: {message}", s.errors);
        }
        s.last = message;
    }

    pub fn device_lost(&self, reason: wgpu::DeviceLostReason, message: String) {
        // `Destroyed` is the device being dropped on purpose (the app closing), not a failure.
        if reason == wgpu::DeviceLostReason::Destroyed {
            return;
        }
        log::error!("wgpu device lost ({reason:?}): {message}");
        let Ok(mut s) = self.state.lock() else { return };
        s.lost = true;
        s.last = message;
    }

    /// Faults reported since the last call, if any.
    pub fn take(&self) -> Option<GpuFault> {
        let Ok(mut s) = self.state.lock() else { return None };
        if s.errors == s.errors_seen && s.lost == s.lost_seen {
            return None;
        }
        s.errors_seen = s.errors;
        s.lost_seen = s.lost;
        Some(GpuFault { errors: s.errors, lost: s.lost, message: s.last.clone() })
    }
}

/// Create the canvas pipelines in the renderer's callback resources, and report wgpu errors and
/// device loss to `faults` instead of panicking. Call once with the app's render state (eframe
/// `CreationContext::wgpu_render_state`) and the format of its render pass's stencil buffer,
/// if it has one (eframe `NativeOptions::stencil_buffer`).
pub fn install(rs: &egui_wgpu::RenderState, faults: &Arc<GpuFaults>, stencil: Option<wgpu::TextureFormat>) -> GpuTarget {
    let f = Arc::clone(faults);
    rs.device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| f.error(e.to_string())));
    let f = Arc::clone(faults);
    rs.device.set_device_lost_callback(move |reason, message| f.device_lost(reason, message));
    let target = GpuTarget { format: rs.target_format, stencil: stencil.filter(|s| s.has_stencil_aspect()) };
    let res = Resources::new(&rs.device, target);
    rs.renderer.write().callback_resources.insert(res);
    log::info!("gpu canvas: target {:?}, stencil {:?}", rs.target_format, target.stencil);
    target
}

/// Number of GPU mesh uploads completed on `layer` since [`install`].
#[doc(hidden)]
pub fn layer_uploads(rs: &egui_wgpu::RenderState, layer: usize) -> u64 {
    rs.renderer.read().callback_resources.get::<Resources>().and_then(|r| r.layers.get(layer)).map_or(0, |l| l.uploads)
}

impl egui_wgpu::CallbackTrait for CanvasCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<Resources>() else { return Vec::new() };
        let linear_out = res.linear_out;
        let Some(res) = res.layers.get_mut(self.layer) else { return Vec::new() };
        if res.key != Some(self.key) {
            let pending = self.slot.lock().ok().and_then(|mut s| s.take());
            if let Some(mut m) = pending {
                if m.uploaded.is_none() {
                    m.upload_now(device);
                }
                if let Some(u) = m.uploaded {
                    (res.lines, res.tris, res.quads) = (u.lines, u.tris, u.quads);
                }
                res.breaks = m.breaks;
                res.key = Some(self.key);
                res.uploads = res.uploads.saturating_add(1);
            }
        }
        let ppp = screen.pixels_per_point;
        let [w, h] = screen.size_in_pixels;
        let a = [self.offset[0], self.offset[1], self.scale * ppp, if linear_out { 1.0 } else { 0.0 }];
        let b = [self.center[0] * ppp, self.center[1] * ppp, w.max(1) as f32, h.max(1) as f32];
        let c = [ppp, self.dash, 0.0, 0.0];
        let [ma, mb, mc, md, tx, ty] = self.xform;
        let d = [ma, mb, mc, md];
        let e = [tx, ty, 0.0, 0.0];
        let bytes: Vec<u8> = a.iter().chain(&b).chain(&c).chain(&d).chain(&e).flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&res.uniform, 0, &bytes);
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(shared) = resources.get::<Resources>() else { return };
        let Some(res) = shared.layers.get(self.layer) else { return };
        if res.key != Some(self.key) {
            return;
        }
        let [sw, sh] = info.screen_size_px;
        if sw == 0 || sh == 0 {
            return;
        }
        // Whole-screen device pixels; egui already set the scissor to the canvas clip rect.
        pass.set_viewport(0.0, 0.0, sw as f32, sh as f32, 0.0, 1.0);
        pass.set_bind_group(0, &res.bind_group, &[]);
        let (tri, line, quad) = match (self.stencil, &shared.clipped) {
            (Stencil::Off, _) => (&shared.tri_pipeline, &shared.line_pipeline, &shared.quad_pipeline),
            // The outline is all triangles.
            (Stencil::Mask, Some(c)) => (&c.mask, &c.mask, &c.mask),
            (Stencil::Inside, Some(c)) => (&c.tri, &c.line, &c.quad),
            // No stencil buffer: the canvas never asks for these.
            (_, None) => return,
        };
        if self.stencil != Stencil::Off {
            pass.set_stencil_reference(1);
        }
        let mask = self.stencil == Stencil::Mask;
        // Draw-order groups split at each wipeout; without wipeouts there is one group.
        let total = |bs: &[Batch]| bs.iter().map(|b| b.count as usize).sum::<usize>();
        let all = [total(&res.tris), if mask { 0 } else { total(&res.lines) }, if mask { 0 } else { total(&res.quads) }];
        let mut from = [0usize; 3];
        for to in res.breaks.iter().copied().chain(std::iter::once(all)) {
            for (i, (pipeline, batches)) in [(tri, &res.tris), (line, &res.lines), (quad, &res.quads)].into_iter().enumerate() {
                let parts = batch_ranges(batches.iter().map(|b| b.count), from[i]..to[i]);
                if parts.is_empty() {
                    continue;
                }
                pass.set_pipeline(pipeline);
                for (j, r) in parts {
                    let Some(b) = batches.get(j) else { continue };
                    pass.set_vertex_buffer(0, b.buffer.slice(..));
                    // Quads are instanced: six vertices per instance.
                    if i == 2 { pass.draw(0..6, r) } else { pass.draw(r, 0..1) }
                }
            }
            from = to;
        }
    }
}

/// For batches holding `counts` vertices (or instances) each: the batch indices and the ranges
/// within them that cover `range` of the batches laid end to end.
fn batch_ranges(counts: impl IntoIterator<Item = u32>, range: std::ops::Range<usize>) -> Vec<(usize, std::ops::Range<u32>)> {
    let mut out = Vec::new();
    let mut off = 0usize;
    for (j, n) in counts.into_iter().enumerate() {
        let n = n as usize;
        let (lo, hi) = (range.start.max(off), range.end.min(off + n));
        if lo < hi {
            out.push((j, (lo - off) as u32..(hi - off) as u32));
        }
        off += n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::Handle;
    use cadcraft_render::DPrim;

    #[test]
    fn surface_config_prefers_low_latency_where_asked_and_honours_override() {
        use wgpu::PresentMode::{AutoNoVsync, AutoVsync};
        assert_eq!(surface_config(Switch::Default, true).present_mode, AutoNoVsync);
        assert_eq!(surface_config(Switch::Default, false).present_mode, AutoVsync);
        assert_eq!(surface_config(Switch::On, true).present_mode, AutoVsync);
        assert_eq!(surface_config(Switch::Off, false).present_mode, AutoNoVsync);
        assert_eq!(surface_config(Switch::Default, true).desired_maximum_frame_latency, Some(1));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn frame_cap_waits_out_the_minimum_interval_only() {
        use std::time::{Duration, Instant};
        let mut cap = FrameCap::new(250); // 4 ms
        let t0 = Instant::now();
        assert_eq!(cap.wait_at(t0), Duration::ZERO, "first frame never waits");
        assert_eq!(cap.wait_at(t0 + Duration::from_millis(1)), Duration::from_millis(3));
        // That frame started at 4 ms; the next one 10 ms later is long past the interval.
        assert_eq!(cap.wait_at(t0 + Duration::from_millis(14)), Duration::ZERO);
        assert_eq!(cap.wait_at(t0 + Duration::from_millis(18)), Duration::ZERO);
        assert_eq!(FrameCap::new(0).min, Duration::from_secs(1));
    }

    fn list() -> DisplayList {
        let mut l = DisplayList {
            verts: vec![Vec2::new(1e6, 1e6), Vec2::new(1e6 + 1.0, 1e6), Vec2::new(1e6 + 1.0, 1e6 + 1.0), Vec2::new(5.0, 5.0)],
            tris: vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)],
            ..Default::default()
        };
        let p = |kind, start, len, lw| DPrim { handle: Handle(1), color: Rgb(255, 255, 255), aci7: true, lw, transparency: 0, kind, start, len };
        l.prims =
            vec![p(Kind::Polyline, 0, 3, 0.0), p(Kind::Tris, 0, 3, 0.0), p(Kind::Point, 3, 1, 0.0), p(Kind::Infinite { ray: false }, 0, 2, 0.0)];
        for v in l.verts.clone() {
            l.bounds.add(v);
        }
        l
    }

    #[test]
    fn highlight_dashes_run_on_along_each_polyline() {
        let l = list();
        // The 3-point polyline (two unit segments) and the point marker.
        let m = build_highlight_mesh(&l, &[0, 2], Vec2::new(1e6, 1e6), [1, 2, 3, 255], 1.5, true);
        assert_eq!(m.quad_instances(), 3);
        let start = |i: usize| {
            let o = i * INSTANCE_SIZE + 24;
            f32::from_le_bytes([m.quads[o], m.quads[o + 1], m.quads[o + 2], m.quads[o + 3]])
        };
        assert_eq!([start(0), start(1), start(2)], [0.0, 1.0, 0.0]);
        assert!(m.lines.is_empty() && m.tris.is_empty());
    }

    #[test]
    fn highlight_fills_fills_and_outlines_wipeouts() {
        let mut l = list();
        // The filled triangle (0,0) (1,0) (0,1) is filled in the highlight colour...
        let m = build_highlight_mesh(&l, &[1], Vec2::ZERO, [1, 2, 3, 255], 1.5, false);
        assert_eq!((m.tri_vertices(), m.quad_instances()), (3, 0));
        assert_eq!(&m.tris[8..12], &[1, 1, 2, 128], "in the highlight colour, see-through (premultiplied)");
        // ...or, dashed (SELECTIONEFFECT 0), outlined by its three edges, the dash running on.
        let m = build_highlight_mesh(&l, &[1], Vec2::ZERO, [1, 2, 3, 255], 1.5, true);
        assert_eq!((m.tri_vertices(), m.quad_instances()), (0, 3));
        let start = |i: usize| {
            let o = i * INSTANCE_SIZE + 24;
            f32::from_le_bytes([m.quads[o], m.quads[o + 1], m.quads[o + 2], m.quads[o + 3]])
        };
        let mut runs = [start(0), start(1), start(2)];
        runs.sort_by(f32::total_cmp);
        assert!(runs[0] == 0.0 && runs[1] > 0.9 && runs[2] > runs[1] + 0.9, "{runs:?}");
        // A wipeout would hide the drawing if filled: outlined either way.
        if let Some(p) = l.prims.get_mut(1) {
            p.kind = Kind::Mask;
        }
        let m = build_highlight_mesh(&l, &[1], Vec2::ZERO, [1, 2, 3, 255], 1.5, false);
        assert_eq!((m.tri_vertices(), m.quad_instances()), (0, 3));
    }

    #[test]
    fn rebuilding_dashed_fill_highlights_keeps_the_same_gpu_dash_positions() {
        let l = list();
        let expected = build_highlight_mesh(&l, &[1], Vec2::ZERO, [1, 2, 3, 255], 1.5, true);
        assert_eq!(expected.quad_instances(), 3);
        for _ in 0..64 {
            let rebuilt = build_highlight_mesh(&l, &[1], Vec2::ZERO, [1, 2, 3, 255], 1.5, true);
            assert_eq!(rebuilt.quads, expected.quads, "the same filled triangle must keep its segment positions, directions and dash offsets");
        }
    }

    #[test]
    fn mesh_counts_and_precision() {
        let l = list();
        let origin = Vec2::new(1e6, 1e6);
        let m = build_mesh(&l, origin, Rgb(255, 255, 255), false);
        assert_eq!(m.line_vertices(), 4, "two segments");
        assert_eq!(m.tri_vertices(), 3);
        assert_eq!(m.quad_instances(), 1, "the point marker");
        // First vertex is stored relative to the origin, so it's exactly zero.
        assert_eq!(&m.lines[0..8], &[0u8; 8]);
        // Colour 7 on a white background inverts to black (display_rgb).
        assert_eq!(&m.lines[8..12], &[0, 0, 0, 255]);
        let x = f32::from_le_bytes([m.lines[12], m.lines[13], m.lines[14], m.lines[15]]);
        assert_eq!(x, 1.0);
    }

    #[test]
    fn transparent_objects_get_premultiplied_alpha() {
        let mut l = list();
        for p in &mut l.prims {
            p.transparency = 50;
        }
        // Colour 7 on a black background is white: half of it, premultiplied.
        let m = build_mesh(&l, Vec2::ZERO, Rgb(0, 0, 0), false);
        assert_eq!(&m.lines[8..12], &[128, 128, 128, 128]);
        assert_eq!(&m.tris[8..12], &[128, 128, 128, 128]);
        // A wipeout's mask stays opaque.
        if let Some(p) = l.prims.get_mut(1) {
            p.kind = Kind::Mask;
        }
        let m = build_mesh(&l, Vec2::ZERO, Rgb(10, 20, 30), false);
        assert_eq!(&m.tris[8..12], &[10, 20, 30, 255]);
        assert_eq!(premultiplied(Rgb(255, 0, 0), 255), [255, 0, 0, 255], "opaque colours are unchanged");
    }

    #[test]
    fn lineweights_become_quads() {
        let mut l = list();
        if let Some(p) = l.prims.first_mut() {
            p.lw = 0.7;
        }
        let m = build_mesh(&l, Vec2::ZERO, Rgb(0, 0, 0), true);
        assert_eq!(m.line_vertices(), 0);
        assert_eq!(m.quad_instances(), 3);
        assert_eq!(wide_width(0.25, true), None, "thin lineweights stay hairlines");
        assert_eq!(wide_width(0.7, false), None);
    }

    #[test]
    fn vertex_data_is_allocated_once_at_its_final_size() {
        // Grown by doubling, the quads of a list near its budget needed more than a 32-bit target
        // can allocate (#1603). A wide copy of the polyline and five more point markers: with
        // lineweights shown the wide one becomes quads, otherwise lines.
        let mut l = list();
        let mut prims = l.prims.clone();
        prims.extend(l.prims.iter().take(1).map(|p| DPrim { lw: 0.7, ..*p }));
        prims.extend(l.prims.iter().filter(|p| p.kind == Kind::Point).cycle().take(5).copied());
        l.prims = prims;
        for lwdisplay in [false, true] {
            let m = build_mesh(&l, Vec2::ZERO, Rgb(0, 0, 0), lwdisplay);
            assert!(m.line_vertices() > 0 && m.tri_vertices() > 0 && m.quad_instances() >= 6, "{lwdisplay}");
            assert_eq!([m.lines.capacity(), m.tris.capacity(), m.quads.capacity()], [m.lines.len(), m.tris.len(), m.quads.len()], "{lwdisplay}");
        }
    }

    #[test]
    fn highlight_vertex_data_is_allocated_once_at_its_final_size() {
        // As in `build_mesh`: grown by doubling, the quads of a selection of about 38 million
        // segments needed more than a 32-bit target can allocate (#1603). Every kind the highlight
        // draws, a wipeout and an image frame among them, with the polyline selected twice.
        let mut l = list();
        let corners = u32::try_from(l.verts.len()).unwrap_or(u32::MAX);
        l.verts.extend([Vec2::new(10.0, 10.0), Vec2::new(12.0, 10.0), Vec2::new(12.0, 11.0), Vec2::new(10.0, 11.0)]);
        let more: Vec<DPrim> = (l.prims.iter().filter(|p| p.kind == Kind::Tris).map(|p| DPrim { kind: Kind::Mask, ..*p }))
            .chain(l.prims.iter().take(1).map(|p| DPrim { kind: Kind::Image { index: 0 }, start: corners, len: 4, ..*p }))
            .collect();
        l.prims.extend(more);
        let mut sel: Vec<usize> = (0..l.prims.len()).collect();
        sel.push(0);
        for dashed in [false, true] {
            let m = build_highlight_mesh(&l, &sel, Vec2::ZERO, [1, 2, 3, 255], 1.5, dashed);
            // Two polylines of two segments, the point, the wipeout's three edges and the frame's four.
            assert!(m.quad_instances() >= 12 && (m.tri_vertices() > 0) != dashed, "{dashed}");
            assert_eq!([m.tris.capacity(), m.quads.capacity()], [m.tris.len(), m.quads.len()], "{dashed}");
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn shader_is_valid_for_webgpu_and_webgl2() {
        let module = naga::front::wgsl::parse_str(SHADER).unwrap();
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
        for (stage, entry) in
            [(naga::ShaderStage::Vertex, "vs_line"), (naga::ShaderStage::Vertex, "vs_quad"), (naga::ShaderStage::Fragment, "fs_main")]
        {
            let options = naga::back::glsl::Options { version: naga::back::glsl::Version::new_gles(300), ..Default::default() };
            let pipeline = naga::back::glsl::PipelineOptions { shader_stage: stage, entry_point: entry.into(), multiview: None };
            let mut out = String::new();
            let mut w =
                naga::back::glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default()).unwrap();
            w.write().unwrap();
            assert!(out.contains("#version 300 es"), "{entry}");
        }
    }

    #[test]
    fn origin_follows_deep_zoom() {
        let b = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(1e6, 1e6));
        assert_eq!(choose_origin(&b, Vec2::new(10.0, 10.0), 1e5), b.center());
        let o = choose_origin(&b, Vec2::new(123_456.7, 654_321.2), 1.0);
        assert!((o.x - 123_456.7).abs() <= 32.0 && (o.y - 654_321.2).abs() <= 32.0);
        assert_eq!(choose_origin(&Bounds2::EMPTY, Vec2::new(1.0, 1.0), 1.0), Vec2::ZERO);
        assert_eq!(choose_origin(&b, Vec2::new(f64::NAN, 0.0), 1.0), b.center());
    }

    #[test]
    fn choose_origin_is_stable_across_small_zoom_steps() {
        let b = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(1e6, 1e6));
        let center = Vec2::new(123_456.7, 654_321.2);
        let base = choose_origin(&b, center, 1.0);
        for h in [1.1, 1.25, 1.5, 1.9] {
            assert_eq!(choose_origin(&b, center, h), base, "view_height {h} changed origin within 2x band");
        }
        // Panning far away or zooming across much larger/smaller scales still tracks the camera.
        let panned = choose_origin(&b, Vec2::new(900_000.0, 900_000.0), 1.0);
        assert_ne!(panned, base);
        assert!((panned.x - 900_000.0).abs() <= 32.0);
        let zoomed_out = choose_origin(&b, center, 64.0);
        assert!((zoomed_out.x - center.x).abs() <= 2048.0);
        let zoomed_in = choose_origin(&b, Vec2::new(123_456.789, 654_321.123), 1e-3);
        assert!((zoomed_in.x - 123_456.789).abs() <= 0.1);
        // Degenerate view heights and extreme scales fall back cleanly without panicking or NaN.
        assert_eq!(choose_origin(&b, center, 0.0), b.center());
        assert_eq!(choose_origin(&b, center, -1.0), b.center());
        assert_eq!(choose_origin(&b, center, f64::NAN), b.center());
        assert!(choose_origin(&b, center, 1e-300).is_finite());
        assert_eq!(choose_origin(&b, center, 1e300), b.center());
    }

    #[test]
    fn origin_usable_keeps_origin_within_precision_budget() {
        let b = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(1e6, 1e6));
        let center = Vec2::new(123_456.7, 654_321.2);
        let o = choose_origin(&b, center, 1.0);
        // Small pans and zooming out or moderately in keep the uploaded origin valid.
        assert!(origin_usable(o, &b, center + Vec2::new(100.0, -200.0), 1.0));
        assert!(origin_usable(o, &b, center, 10.0));
        assert!(origin_usable(o, &b, o + Vec2::new(256.0, -256.0), 0.5));
        // Exceeding 512 * view_height or non-finite origins force a recenter.
        assert!(!origin_usable(o, &b, o + Vec2::new(513.0, 0.0), 1.0));
        assert!(!origin_usable(o, &b, o + Vec2::new(60.0, 0.0), 0.1));
        assert!(!origin_usable(Vec2::new(f64::NAN, 0.0), &b, center, 1.0));
    }

    #[test]
    fn wipeout_masks_start_a_draw_order_group() {
        let mut l = list();
        if let Some(p) = l.prims.get_mut(1) {
            p.kind = Kind::Mask;
        }
        let bg = Rgb(10, 20, 30);
        let m = build_mesh(&l, Vec2::ZERO, bg, false);
        // The polyline's two segments come before the mask; the point marker after it.
        assert_eq!(m.breaks, vec![[0, 4, 0]]);
        assert_eq!(m.tri_vertices(), 3);
        assert_eq!(&m.tris[8..12], &[10, 20, 30, 255], "the mask takes the background colour");
        assert_eq!(m.quad_instances(), 1);
    }

    #[test]
    fn fills_over_earlier_lines_keep_draw_order() {
        // A line (0,0)-(10,0), a filled triangle over its middle, a line far away and a point
        // marker on the first line.
        let mut l = DisplayList {
            verts: vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(50.0, 50.0), Vec2::new(60.0, 50.0), Vec2::new(5.0, 0.0)],
            tris: vec![Vec2::new(4.0, -1.0), Vec2::new(6.0, -1.0), Vec2::new(6.0, 1.0)],
            ..Default::default()
        };
        let p = |kind, start, len| DPrim { handle: Handle(1), color: Rgb(255, 255, 255), aci7: false, lw: 0.0, transparency: 0, kind, start, len };
        for v in l.verts.clone() {
            l.bounds.add(v);
        }
        let bg = Rgb(0, 0, 0);
        // The fill starts a group after the first line, so it is drawn over it.
        l.prims = vec![p(Kind::Polyline, 0, 2), p(Kind::Tris, 0, 3), p(Kind::Polyline, 2, 2)];
        let m = build_mesh(&l, Vec2::ZERO, bg, false);
        assert_eq!(m.breaks, vec![[0, 2, 0]]);
        assert_eq!((m.tri_vertices(), m.line_vertices()), (3, 4));
        // So does one over a point marker.
        l.prims = vec![p(Kind::Point, 4, 1), p(Kind::Tris, 0, 3)];
        assert_eq!(build_mesh(&l, Vec2::ZERO, bg, false).breaks, vec![[0, 0, 1]]);
        // Fill first, then the line: nothing to reorder, one group.
        l.prims = vec![p(Kind::Tris, 0, 3), p(Kind::Polyline, 0, 2)];
        assert!(build_mesh(&l, Vec2::ZERO, bg, false).breaks.is_empty());
        // A line elsewhere doesn't split the group.
        l.prims = vec![p(Kind::Polyline, 2, 2), p(Kind::Tris, 0, 3)];
        assert!(build_mesh(&l, Vec2::ZERO, bg, false).breaks.is_empty());
        // A wipeout's group starts empty: a fill after it over a line before it needs no break.
        l.prims = vec![p(Kind::Polyline, 0, 2), p(Kind::Mask, 0, 3), p(Kind::Tris, 0, 3)];
        assert_eq!(build_mesh(&l, Vec2::ZERO, bg, false).breaks, vec![[0, 2, 0]]);
        // A point marker away from the fill still splits: its size is in screen points.
        l.verts.push(Vec2::new(100.0, 100.0));
        l.prims = vec![p(Kind::Point, 5, 1), p(Kind::Tris, 0, 3)];
        assert_eq!(build_mesh(&l, Vec2::ZERO, bg, false).breaks, vec![[0, 0, 1]]);
        // Many fills over lines: the breaks stop at the budget.
        l.prims = (0..MAX_FILL_BREAKS + 50).flat_map(|_| [p(Kind::Polyline, 0, 2), p(Kind::Tris, 0, 3)]).collect();
        assert_eq!(build_mesh(&l, Vec2::ZERO, bg, false).breaks.len(), MAX_FILL_BREAKS);
    }

    #[test]
    fn fills_beside_wide_lines_keep_draw_order() {
        // A line along y = 20.5 and a fill just above it, in grid rows of their own. With
        // lineweights shown the line is 3.78 points wide, which covers the fill at one point per
        // unit and reaches further when zoomed out.
        let mut l = DisplayList {
            verts: vec![Vec2::new(0.0, 20.5), Vec2::new(128.0, 20.5)],
            tris: vec![Vec2::new(20.0, 21.0), Vec2::new(30.0, 21.0), Vec2::new(25.0, 22.0)],
            bounds: Bounds2::new(Vec2::ZERO, Vec2::new(128.0, 128.0)),
            ..Default::default()
        };
        let p = |kind, start, len, lw| DPrim { handle: Handle(1), color: Rgb(255, 255, 255), aci7: false, lw, transparency: 0, kind, start, len };
        let bg = Rgb(0, 0, 0);
        l.prims = vec![p(Kind::Polyline, 0, 2, 1.0), p(Kind::Tris, 0, 3, 0.0)];
        let m = build_mesh(&l, Vec2::ZERO, bg, true);
        assert_eq!(m.quad_instances(), 1, "drawn as a wide line");
        assert_eq!(m.breaks, vec![[0, 0, 1]], "the fill starts a group over the wide line");
        // Lineweights off: a hairline, which stays in its own row.
        assert!(build_mesh(&l, Vec2::ZERO, bg, false).breaks.is_empty());
        // A thin lineweight is still a hairline.
        l.prims = vec![p(Kind::Polyline, 0, 2, 0.1), p(Kind::Tris, 0, 3, 0.0)];
        assert!(build_mesh(&l, Vec2::ZERO, bg, true).breaks.is_empty());
        // A wipeout starts a group with no wide line in it.
        l.prims = vec![p(Kind::Polyline, 0, 2, 1.0), p(Kind::Mask, 0, 3, 0.0), p(Kind::Tris, 0, 3, 0.0)];
        assert_eq!(build_mesh(&l, Vec2::ZERO, bg, true).breaks, vec![[0, 0, 1]]);
    }

    #[test]
    fn stroke_grid_tests_boxes_by_cell() {
        let mut g = StrokeGrid::new(&Bounds2::new(Vec2::ZERO, Vec2::new(128.0, 128.0)));
        let b = |x0, y0, x1, y1| Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1));
        assert!(!g.hits(&b(0.0, 0.0, 128.0, 128.0)));
        g.add(&b(10.2, 20.2, 12.5, 20.7));
        assert!(g.hits(&b(12.1, 20.1, 40.0, 40.0)), "shares cell (12, 20)");
        assert!(!g.hits(&b(13.0, 20.0, 40.0, 40.0)) && !g.hits(&b(0.0, 21.0, 128.0, 128.0)));
        // Outside the bounds clamps to the edge cells; an infinite side reaches the grid's edge.
        g.add(&b(-50.0, 500.0, -40.0, 600.0));
        assert!(g.hits(&b(0.5, 127.5, 0.6, 127.6)));
        assert!(g.hits(&b(f64::NEG_INFINITY, 20.5, 1e300, 20.5)) && !g.hits(&b(f64::NEG_INFINITY, 64.0, 1e300, 64.0)));
        assert!(g.hits(&b(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY)));
        g.clear();
        assert!(!g.hits(&b(0.0, 0.0, 128.0, 128.0)));
        // A list with no area still works: every box is in the one cell.
        let mut g = StrokeGrid::new(&Bounds2::EMPTY);
        g.add(&b(1.0, 1.0, 2.0, 2.0));
        assert!(g.hits(&b(100.0, 100.0, 101.0, 101.0)));
    }

    #[test]
    fn batch_ranges_cover_a_range_across_batches() {
        assert_eq!(batch_ranges([4, 4, 4], 2..9), vec![(0, 2..4), (1, 0..4), (2, 0..1)]);
        assert_eq!(batch_ranges([4, 4], 4..8), vec![(1, 0..4)]);
        assert!(batch_ranges([4, 4], 3..3).is_empty());
        assert!(batch_ranges([], 0..5).is_empty());
    }
}
