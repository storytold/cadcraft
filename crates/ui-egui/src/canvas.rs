//! The drawing area: grid, entities, selection highlighting, grips, rubber bands, object-snap
//! markers, crosshair cursor, ViewCube, UCS icon and mouse handling.

use cadcraft_color::Rgb;
use cadcraft_doc::Handle;
use cadcraft_engine::Input;
use cadcraft_engine::snap::{self, SnapHit};
use cadcraft_geom::{Bounds2, Mat3, Vec2};
use cadcraft_render::{DisplayList, Kind};
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

use crate::CadApp;
use crate::gpu::Weights;
use crate::theme::Tokens;

mod area_fill;
mod cursor;
mod cycle;
mod draw;
mod dyn_boxes;
mod grid;
mod grips;
mod hover_details;
mod list;
mod pick;
mod press;
mod scroll;
mod viewport;
mod widgets;

use area_fill::{AreaPreviewCache, area_preview_fill};
use cursor::{crosshair_spot, draw_crosshair, draw_snap_marker, draw_tracking, effective_point, on_run, override_cursor};
use cycle::{CycleList, cycle_badge, cycle_click, cycle_list, over_canvas_menu, shift_space_cycle};
use draw::{
    Background, CLIP_MARGIN, dashed_path, dashed_polygon, dashed_rect, draw_drag_gpu, draw_highlight_gpu, draw_list_gpu, draw_list_on_background,
    list_mesh_key, selection_area_fill,
};
pub(crate) use draw::{Look, draw_highlight, draw_list};
use dyn_boxes::dynamic_input;
pub(crate) use dyn_boxes::length_units;
use grid::draw_grid;
use grips::{click_grip, draw_selection_grips, grip_at, grip_menu, grip_options, grip_to_measure};
pub(crate) use hover_details::{REST_SLOP, path_len};
use list::{AnnoOthers, OnlyList, PrimIndex, draw_anno_others, ensure_list, rebuilt_preview, weights};
#[cfg(test)]
use list::{preview_options, prims_of};
use pick::{array_at, edit_text_at, hatch_at, image_at, wheel_zoom_points};
pub(crate) use scroll::note_scroll;
pub(crate) use viewport::content_covers_model;
#[cfg(test)]
use viewport::viewport_highlight_tolerance;
use viewport::{HoverPart, VpContent, VpFrame, VpHighlight, content_covers_visible_model, draw_vp_content, ensure_vp_content, projection_xf};
use widgets::{draw_tiles, draw_ucs_icon, draw_viewcube, tile_rects, tile_xf, viewport_label};

/// World ↔ screen transform for the canvas rect.
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    pub rect: Rect,
    pub center: Vec2,
    /// Pixels (points) per drawing unit.
    pub scale: f64,
    /// The view twist (radians counterclockwise, `cadcraft_engine::View::twist`): the drawing
    /// appears turned by it about `center`. 0 for paper space.
    pub twist: f64,
}

impl Xf {
    /// A world offset from `center` in the screen's frame (y up): turned by the twist.
    fn turn(&self, v: Vec2) -> Vec2 {
        if self.twist == 0.0 { v } else { v.rotate(self.twist) }
    }
    pub fn to_screen(&self, p: Vec2) -> Pos2 {
        let c = self.rect.center();
        let q = self.turn(p - self.center);
        pos2(c.x + (q.x * self.scale) as f32, c.y - (q.y * self.scale) as f32)
    }
    pub fn to_world(&self, p: Pos2) -> Vec2 {
        let c = self.rect.center();
        self.center + self.screen_delta_to_world(p - c)
    }
    /// The world offset a screen offset `d` (points, y down) covers: a pan moves the view by it.
    pub fn screen_delta_to_world(&self, d: egui::Vec2) -> Vec2 {
        let q = Vec2::new(f64::from(d.x) / self.scale, -f64::from(d.y) / self.scale);
        if self.twist == 0.0 { q } else { q.rotate(-self.twist) }
    }
    /// The world box holding everything on screen (in a twisted view, the box of the rect's
    /// four corners).
    pub fn world_bounds(&self) -> Bounds2 {
        self.world_bounds_of(self.rect)
    }
    /// [`Self::world_bounds`] of the screen rect `r` (a part of the view) instead of the whole view.
    pub fn world_bounds_of(&self, r: Rect) -> Bounds2 {
        Bounds2::from_points([r.left_bottom(), r.right_top(), r.left_top(), r.right_bottom()].map(|p| self.to_world(p)))
    }
    /// The GPU transform ([`crate::gpu::CanvasCallback::xform`]) that draws vertex data built at
    /// `origin`, moved by `m` (a drag; [`Mat3::IDENTITY`] for the drawing), in this view: the
    /// shader takes `L·p + e + (origin − center)` to the screen frame, which must be
    /// `R(m(origin + p) − center)` with `R` the twist, so `L = R·m` and
    /// `e = R(m(origin) − center) − (origin − center)`.
    pub(crate) fn gpu_xform(&self, origin: Vec2, m: Mat3) -> [f32; 6] {
        let (a, b) = (self.turn(Vec2::new(m.a, m.b)), self.turn(Vec2::new(m.c, m.d)));
        let e = self.turn(m.apply(origin) - self.center) - (origin - self.center);
        [a.x as f32, a.y as f32, b.x as f32, b.y as f32, e.x as f32, e.y as f32]
    }
}

/// What a display list was built from: drawing uid and revision, tessellation band, hatch level
/// of detail band, lineweight and transparency display, active viewport view, whether the active
/// viewport's contents were left out of the list, and whether a command shows other layers than
/// the stored drawing (LAY WALK) (see [`ensure_list`]). The drawing's Arc pointer is not part of
/// the key: view-only navigation can copy a shared drawing while keeping the same content and
/// revision.
type ListKey = (u64, u64, i32, i32, bool, bool, u64, bool, bool);

/// Whether two list keys are for the same drawing content, ignoring only view-dependent fields
/// (tessellation band, hatch level of detail band, active viewport view and whether the active
/// viewport's contents are drawn apart).
fn same_drawing(a: &ListKey, b: &ListKey) -> bool {
    (a.0, a.1, a.4, a.5, a.8) == (b.0, b.1, b.4, b.5, b.8)
}

/// Whether two list keys are for the same drawing content in the same viewport view.
fn same_content(a: &ListKey, b: &ListKey) -> bool {
    same_drawing(a, b) && a.6 == b.6 && a.7 == b.7
}

#[derive(Default)]
pub struct CanvasState {
    pub list: Option<DisplayList>,
    /// AREA's fixed selected-edge validation, reused across cursor movements.
    area_preview_cache: AreaPreviewCache,
    /// The font set the list was drawn with ([`cadcraft_fonts::ttf::generation`] and
    /// [`cadcraft_fonts::shx::generation`]): a new font folder redraws the text.
    font_generation: u64,
    key: ListKey,
    /// The active viewport's view and whether its contents are drawn apart, as the current
    /// frame wants them in the layout list. [`CanvasState::geometry_pending`] compares the
    /// installed list's against this, independently of a retained background job.
    wanted_vp_view: (u64, bool),
    /// The viewports as the installed layout list draws them, keyed by handle. A clipped active
    /// viewport drawn inside the layout list (no stencil clip) rebuilds a quiet view change in
    /// the background; picking and highlights follow the installed projection until the new
    /// list is installed, not the viewport's newer stored view.
    embedded_vps: Vec<(Handle, cadcraft_doc::Viewport)>,
    /// Cache of the current layout's embedded viewport view hash: the layout entity store's
    /// content token it was computed from, the viewport left out of the layout list when drawn
    /// apart (if any), and the hash. The token changes on every edit to the layout, including
    /// quiet MSPACE navigation that edits a viewport's view without bumping the drawing revision.
    vp_view_cache: Option<(u64, Option<Handle>, u64)>,
    /// The area `list` was built for (hatch patterns exist only inside it); a view leaving it
    /// rebuilds the list.
    window: Option<Bounds2>,
    /// What `list` was built of, for bringing it up to date after an edit.
    built_of: Option<list::BuiltOf>,
    /// A rebuild for a new view running on a worker thread (see [`rebuild`]); `list` is drawn
    /// meanwhile.
    job: Option<rebuild::Job>,
    /// Bumped whenever `list` is rebuilt (identifies it for [`PrimIndex`]).
    list_gen: u64,
    prim_index: PrimIndex,
    /// Set when the app runs on wgpu: entities are drawn by [`crate::gpu`]; otherwise on the CPU.
    pub gpu: Option<crate::gpu::GpuTarget>,
    /// The wgpu device, for background rebuilds to create their buffers (see [`rebuild`]).
    pub gpu_device: Option<egui_wgpu::wgpu::Device>,
    /// The renderer holding what was uploaded, to free it when no drawing is open.
    pub(crate) gpu_renderer: Option<std::sync::Arc<egui::mutex::RwLock<egui_wgpu::Renderer>>>,
    /// The mesh last handed to the GPU (see [`crate::gpu::CanvasCallback::key`]).
    mesh_key: Option<u64>,
    mesh_slot: crate::gpu::MeshSlot,
    mesh_origin: Vec2,
    /// The dragged objects of a MOVE/COPY/ROTATE/SCALE preview, uploaded once per drag (see
    /// [`draw_drag_gpu`]).
    drag_key: Option<u64>,
    drag_slot: crate::gpu::MeshSlot,
    drag_origin: Vec2,
    /// The selection highlight on the GPU (see [`draw_highlight_gpu`]).
    hl_key: Option<u64>,
    hl_slot: crate::gpu::MeshSlot,
    hl_origin: Vec2,
    /// Selected infinite lines (clipped and drawn on the CPU each frame).
    hl_infinite: Vec<usize>,
    /// The model-space hover highlight on the GPU, as `hl_*` for the selection.
    hover_hl_key: Option<u64>,
    hover_hl_slot: crate::gpu::MeshSlot,
    hover_hl_origin: Vec2,
    hover_hl_infinite: Vec<usize>,
    /// The selection and hover highlights inside the active MSPACE viewport (see [`VpHighlight`]).
    vp_sel: VpHighlight,
    vp_hover: VpHighlight,
    /// Selected annotative objects at their other scales (see [`AnnoOthers`]).
    anno_others: AnnoOthers,
    /// The part of the hovered object a running command highlights instead of all of it (see
    /// [`HoverPart`]).
    hover_part: HoverPart,
    /// Model space seen through the active MSPACE viewport (see [`VpContent`]).
    vp: VpContent,
    /// What a running command shows in place of the drawing (see [`OnlyList`]).
    only: OnlyList,
    /// Indices of infinite-line primitives in `list` (drawn on the CPU in GPU mode).
    infinite: Vec<usize>,
    /// Milliseconds spent converting the display list to vertex data (last rebuild).
    pub mesh_ms: f64,
    pub rect: Option<Rect>,
    pub xf: Option<Xf>,
    pub hover: Option<Handle>,
    pub snap: Option<SnapHit>,
    /// Effective cursor point after snaps/ortho/polar.
    pub cursor: Option<Vec2>,
    /// While a TK run waits: the run's last point, the cursor last tracked, and the point before
    /// the run held it on its axis, where a locked Dynamic Input value holds it (see
    /// [`CanvasState::before_run`]).
    off_run: Option<(Vec2, Vec2, Vec2)>,
    /// The polar or object snap tracking path(s) the cursor is on.
    pub track: Option<snap::tracking::Track>,
    /// The grid point snap mode holds the cursor on at a point prompt: where the crosshair is
    /// drawn (object snaps, tracking and ortho move the rubber band, not the crosshair).
    pub grid: Option<Vec2>,
    pan_last: Option<Pos2>,
    /// What this frame's scroll does, and what it takes over from the frames before.
    scroll: scroll::Scroll,
    /// Hot grips (object, grip index): the ones Shift+clicked while idle, then the ones the
    /// running GRIP edit works on (the engine's grip modes take them from there).
    pub hot_grips: Vec<(Handle, usize)>,
    /// Grip dimensional input: the value fields of the grip being stretched.
    pub grip_dyn: crate::grip_dyn::GripDyn,
    /// The lengths shown while the idle cursor rests on a grip.
    pub(crate) grip_hover: crate::grip_dyn::GripHover,
    /// A GRIP edit was running last frame (its grips go cold when it ends).
    grip_editing: bool,
    /// The grip whose menu (Stretch, Add Vertex, Lengthen…) a right-click opened.
    pub(crate) grip_menu: Option<(Handle, usize)>,
    /// Dynamic block grips of the selection (cached), the one being dragged, and the list grip
    /// whose choices are open (and whether it opened this frame).
    pub(crate) dyn_grips: crate::dyngrips::Cache,
    pub(crate) dyn_hot: Option<(Handle, i32, cadcraft_engine::doc::dynblock::GripPart)>,
    pub(crate) dyn_menu: Option<(Handle, cadcraft_engine::doc::dynblock::DynGrip)>,
    pub(crate) dyn_menu_fresh: bool,
    /// Layout mode: the rectangles of the model areas the layouts show ([`crate::layout_mode`]).
    pub layout: crate::layout_mode::LayoutMode,
    /// Explicit zoom on the next canvas paint. File opens keep their own fits
    /// on the drawing so another tab can't consume them.
    pub zoom_pending: bool,
    /// The fit the last canvas paint made: the drawing, the canvas size it was made for and the
    /// view it left. The next paint makes it again if the size has changed and the view has not.
    first_fit: Option<(u64, (f64, f64), cadcraft_engine::View)>,
    pub build_ms: f64,
    pub draw_ms: f64,
    hover_at: Option<Pos2>,
    /// The drawing point under the cursor and the view scale when `hover` was picked: a pan under
    /// a resting pointer (trackpad scroll) moves the point, and a zoom about the pointer keeps the
    /// point but changes the pick aperture; either repicks.
    hover_world: Option<(Vec2, f64)>,
    /// When the wheel (or a pinch) last zoomed, in egui's time: while the same point stays under
    /// the pointer, what is there is picked again once the zoom rests ([`ZOOM_REST`]).
    zoomed_at: Option<f64>,
    /// The layers frozen in the active viewport when the object and the cycling badge under the
    /// cursor were last worked out ([`cadcraft_engine::DocState::viewport_frozen`]).
    hover_frozen: Vec<String>,
    /// The drawing (`DocState::uid`) and its revision `hover` was picked in: another drawing made
    /// active (a keyboard switch) or an edit (undo, a typed MOVE) while the pointer rests repicks,
    /// so `hover` never names another drawing's object or one that is no longer under it.
    hover_doc: (u64, u64),
    /// Constraint glyphs for the parametric overlay (cached per drawing revision).
    pub param: crate::parametric::Cache,
    /// The primary-button press being held, when it was acted on (see [`press`]).
    press: Option<press::Press>,
    /// A Shift+left-drag Zoom Window in progress: its two world corners (start, current). The
    /// gesture is transparent and never disturbs a running command.
    zoom_window: Option<(Vec2, Vec2)>,
    /// The Shift+drag ended as a Zoom Window this frame (taken by [`navigate_canvas`]): the held
    /// Shift press released with it is dropped instead of clicking.
    zoom_drag_stopped: bool,
    /// The right-click that opened the shortcut menu held Shift or Ctrl: it is the object snap
    /// menu ([`crate::context_menu`]).
    pub snap_menu: bool,
    /// The number (in the session's count of commands) of the INSERT the Blocks palette started
    /// and is placing: a quick right-click at its insertion point cancels it
    /// ([`right_click_cancels_placing`]).
    pub palette_insert: Option<u64>,
    /// The same number for the INSERT that Insert ▸ Drawing File... started: repeating it asks for
    /// a file again.
    pub drawing_insert: Option<u64>,
    /// The picked drawing file being placed: what became of it is told when its command ends.
    pub placing: Option<crate::placed::Placing>,
    /// Tab was pressed over a snap marker: show the next candidate ([`SnapCycle`]).
    pub snap_tab: bool,
    pub snap_cycle: Option<SnapCycle>,
    /// The selection cycling list a click over overlapping objects opened (SELECTIONCYCLING 2).
    cycle: Option<CycleList>,
    /// Selection cycling's badge shows beside the cursor, and the pointer, world point and
    /// installed geometry generation it was last worked out for.
    cycle_badge: bool,
    cycle_badge_at: Option<Pos2>,
    cycle_badge_world: Option<Vec2>,
    cycle_badge_installed: Option<(u64, u64)>,
    /// The details card for the object under the cursor (see `hover_details`).
    hover_details: Option<hover_details::HoverTip>,
    /// Shift+Space stepping the highlight through the objects under the cursor (selection
    /// cycling's temporary override): where it started, the objects, which one is highlighted.
    hover_cycle: Option<(Pos2, Vec<Handle>, usize)>,
    /// What the cycling list and the Shift+Space highlight were made for (see [`CycleKey`]).
    cycle_key: Option<CycleKey>,
    /// The drawing (its uid) shown in the last pass; `None` while the Start page is.
    pub(crate) shown: Option<u64>,
    /// A drawing opened or became active and has yet to ask for the keyboard focus ([`focus_opened`]).
    wants_focus: bool,
}

/// The command, prompt, drawing (and its revision) and view that the objects under the cursor
/// were listed for: when any of them changes, the list and the Shift+Space highlight are stale.
type CycleKey = (Option<String>, Option<String>, u64, u64, Vec2, f64);

impl CanvasState {
    /// The point `shown` was before TK's run held it on its axis: `shown` itself without a run, or
    /// once something else has moved the cursor since it was tracked.
    ///
    /// `run_from` is the last point of the TK run that waits now (`None` with no run): the point
    /// saved is only the one of that run, not of one that has ended since.
    pub(crate) fn before_run(&self, run_from: Option<Vec2>, shown: Vec2) -> Vec2 {
        match self.off_run {
            Some((from, tracked, before)) if run_from == Some(from) && tracked == shown => before,
            _ => shown,
        }
    }

    /// The active MSPACE viewport's contents when they are drawn apart from the layout's list
    /// (see [`VpContent`]): where they are on paper at the viewport's current view, and how many
    /// times they have been built.
    pub fn viewport_content(&self) -> Option<(Bounds2, u64)> {
        self.vp.key.and(self.vp.paper_bounds()).map(|b| (b, self.vp.builds))
    }

    /// The details card for the object under the cursor: its title and (label, value) rows. `None`
    /// until the cursor has rested on the object and the card is worked out.
    pub fn hover_details(&self) -> Option<(&str, &[(String, String)])> {
        self.hover_details.as_ref().filter(|t| t.described).map(|t| (t.title.as_str(), t.rows.as_slice()))
    }

    /// The lengths shown beside the grip the cursor rests on: each as written, and its box.
    pub fn grip_hover_lengths(&self) -> &[(String, Rect)] {
        &self.grip_hover.shown
    }

    /// Open the selection cycling list over `items` at `at`, as a click over them does.
    #[cfg(test)]
    pub(crate) fn open_cycle_list(&mut self, at: Pos2, items: Vec<(Handle, String, String)>) {
        self.cycle = Some(CycleList::new(at, items));
    }

    /// The rows of the open selection cycling list (screen rectangle, object), top to bottom.
    pub fn cycle_rows(&self) -> Vec<(Rect, Handle)> {
        self.cycle.as_ref().map(|c| c.rows.iter().copied().zip(c.items.iter().map(|(h, _, _)| *h)).collect()).unwrap_or_default()
    }

    /// Whether a rebuild for the current view (the layout list or the active viewport's contents)
    /// is still running in the background (the canvas shows the previous list until it lands).
    pub fn building(&self) -> bool {
        self.job.is_some() || self.vp.building()
    }

    /// Whether the frame's geometry is stale or will change when pending work lands: a layout
    /// list built for another active-viewport view or embedded viewport view, or viewport content
    /// built at another scale or whose area no longer covers the viewport (including a zoom-settle
    /// interval before its rebuild is queued). Screenshot capture waits for geometry to settle
    /// instead of issuing a stale frame after its rebuild allowance.
    pub(crate) fn geometry_pending(&self) -> bool {
        (self.key.6, self.key.7) != self.wanted_vp_view || self.vp.geometry_pending()
    }

    /// Snapshot of the cached GPU mesh keys and vertex origins across the drawing, active
    /// layout viewport, and selection highlight layers.
    #[doc(hidden)]
    pub fn gpu_mesh_state(&self) -> GpuMeshState {
        GpuMeshState {
            drawing_key: self.mesh_key,
            drawing_origin: self.mesh_origin,
            viewport_key: self.vp.mesh_key,
            viewport_origin: self.vp.mesh_origin,
            highlight_key: self.hl_key,
            highlight_origin: self.hl_origin,
        }
    }

    /// No drawing is open: let go of the last one, and of what was made to draw it, here and on
    /// the GPU. Up to gigabytes, it stayed until another drawing was shown.
    pub(crate) fn drawings_closed(&mut self) {
        self.built_of = None;
        self.job = None;
        self.vp.clear();
        if self.list.take().is_none() {
            return;
        }
        self.prim_index = PrimIndex::default();
        self.infinite = Vec::new();
        self.hl_infinite = Vec::new();
        self.hover_hl_infinite = Vec::new();
        self.vp_sel.clear();
        self.vp_hover.clear();
        self.anno_others.clear();
        self.hover_part.clear();
        self.only.clear();
        (self.mesh_key, self.drag_key, self.hl_key, self.hover_hl_key) = (None, None, None, None);
        for slot in [&self.mesh_slot, &self.drag_slot, &self.hl_slot, &self.hover_hl_slot] {
            if let Ok(mut slot) = slot.lock() {
                *slot = None;
            }
        }
        if let Some(renderer) = &self.gpu_renderer {
            crate::gpu::free_meshes(&mut renderer.write());
        }
    }

    /// Put a finished background build in place, with its GPU vertex data when it has some.
    fn install(&mut self, key: ListKey, window: Option<Bounds2>, embedded_vps: Vec<(Handle, cadcraft_doc::Viewport)>, built: rebuild::Built) {
        self.list_gen = self.list_gen.wrapping_add(1);
        if let Some(m) = built.mesh {
            if let Ok(mut slot) = self.mesh_slot.lock() {
                *slot = Some(m.data);
            }
            self.mesh_key = Some(list_mesh_key(self.list_gen, m.origin, m.bg, m.weights));
            self.mesh_origin = m.origin;
            self.mesh_ms = m.ms;
            self.infinite = m.infinite;
        }
        self.list = Some(built.list);
        self.key = key;
        self.window = window;
        self.embedded_vps = embedded_vps;
        self.build_ms = built.build_ms;
    }
}

/// Snapshot of the cached GPU mesh keys and vertex origins across the drawing, active layout
/// viewport, and selection highlight layers.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuMeshState {
    pub drawing_key: Option<u64>,
    pub drawing_origin: Vec2,
    pub viewport_key: Option<u64>,
    pub viewport_origin: Vec2,
    pub highlight_key: Option<u64>,
    pub highlight_origin: Vec2,
}

/// Tab cycling through the candidate snaps under the cursor: where it started and which
/// candidate shows. Moving the cursor out of the aperture ends it.
#[derive(Clone, Copy, Debug)]
pub struct SnapCycle {
    anchor: Vec2,
    index: usize,
}

#[derive(Clone, Copy)]
struct PointerInput {
    hover_pos: Option<Pos2>,
    mods: egui::Modifiers,
    middle_down: bool,
    pressed_primary: bool,
    pressed_secondary: bool,
    dbl_middle: bool,
    dbl_primary: bool,
}

struct Navigation<'a> {
    rect: Rect,
    tiles: &'a [(Rect, cadcraft_engine::ModelTile)],
    response: &'a egui::Response,
    xf: Xf,
    pointer: PointerInput,
}

fn navigate_canvas(app: &mut CadApp, ui: &mut egui::Ui, nav: &Navigation<'_>) -> Option<(bool, bool)> {
    let p = nav.pointer;
    app.canvas.zoom_drag_stopped = false;
    let inside = p.hover_pos.is_some_and(|at| nav.rect.contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id()) && nav.response.hovered());
    let on_menu = p.hover_pos.is_some_and(|at| over_canvas_menu(app, at));
    if p.mods.shift != app.session.shift_down || p.mods.ctrl != app.session.ctrl_down {
        ui.ctx().request_repaint();
    }
    app.session.ctrl_down = p.mods.ctrl;
    app.session.shift_down = p.mods.shift;
    handle_scroll_zoom(app, ui, nav, inside);
    handle_button_navigation(app, nav, inside);
    // Shift+left over the drawing area is a zoom modifier, with or without a command running: a
    // drag sets a region (Zoom Window) and a double-click goes back (Zoom Previous). A plain
    // Shift+click while a command runs is held and delivered on release as a Shift click (see
    // `handle_presses`), except the second click of a Shift+double-click; with no command running
    // it keeps its usual idle meaning (deselect, or a grip click).
    let shift_zoom = inside && p.mods.shift && !p.mods.ctrl && !p.mods.alt;
    if !shift_zoom && nav.response.dragged_by(egui::PointerButton::Primary) && app.session.realtime_zoom_active() {
        let _ = app.session.realtime_zoom(f64::from(nav.response.drag_delta().y));
    }
    if shift_zoom && p.dbl_primary {
        let _ = app.run("zoom.previous", serde_json::json!({}));
    }
    let press_origin = ui.input(|i| i.pointer.press_origin());
    if shift_zoom
        && nav.response.drag_started_by(egui::PointerButton::Primary)
        && let Some(origin) = press_origin
        && nav.rect.contains(origin)
    {
        app.canvas.zoom_window = Some((nav.xf.to_world(origin), nav.xf.to_world(origin)));
    }
    if let (Some((start, _)), Some(hp)) = (app.canvas.zoom_window, p.hover_pos) {
        app.canvas.zoom_window = Some((start, nav.xf.to_world(hp)));
    }
    // A Shift drag can end after Shift itself was let go: the release belongs to the zoom, not to
    // the command. The held Shift press released with it is dropped instead of clicking the
    // command (see `handle_presses`), and the completed region runs the transparent Zoom Window.
    // egui also calls a press a drag when it is only held long (#2813): a region no bigger than a
    // click is one, and its press is left to click.
    if nav.response.drag_stopped_by(egui::PointerButton::Primary)
        && let Some((start, end)) = app.canvas.zoom_window.take()
        && nav.xf.to_screen(start).distance(nav.xf.to_screen(end)) > press::TOLERANCE
    {
        app.canvas.zoom_drag_stopped = true;
        if (start.x - end.x).abs() > 1e-9 && (start.y - end.y).abs() > 1e-9 {
            let _ = app.run("zoom.window", serde_json::json!({"p1": [start.x, start.y], "p2": [end.x, end.y]}));
        }
    }
    // PAN (realtime): the drawing follows a left-button drag. Only a drag that started on the
    // current tile pans it: the canvas response covers every tile, and a drag from another one
    // would move this one's view.
    let pressed_here = ui.input(|i| i.pointer.press_origin()).is_some_and(|at| nav.rect.contains(at));
    if pressed_here && nav.response.dragged_by(egui::PointerButton::Primary) && app.session.realtime_pan_active() {
        let d = nav.response.drag_delta();
        let _ = app.session.realtime_pan(f64::from(d.x), f64::from(d.y));
    }
    if p.pressed_primary
        && let Some(at) = p.hover_pos
        && !nav.rect.contains(at)
        && let Some(i) = nav.tiles.iter().position(|(r, _)| r.contains(at))
    {
        if let Err(e) = app.session.click_tile(i) {
            app.session.echo(e.to_string());
        }
        ui.ctx().request_repaint();
        return None;
    }
    Some((inside, on_menu))
}

fn handle_scroll_zoom(app: &mut CadApp, ui: &mut egui::Ui, nav: &Navigation<'_>, inside: bool) {
    let p = nav.pointer;
    let opts = ui.ctx().options(|o| o.input_options);
    let (pan, scrolled) = app.canvas.scroll.take();
    let mut panned = Vec2::default();
    if inside
        && pan != egui::Vec2::ZERO
        && let Ok(st) = app.session.state_mut()
    {
        panned = nav.xf.screen_delta_to_world(pan);
        let view = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: view.center - panned, height: view.height, twist: view.twist });
    }
    // The point under the pointer once the view has panned: a zoom in the same frame holds it there.
    let under = p.hover_pos.map(|at| nav.xf.to_world(at) - panned);
    let wheel = wheel_zoom_points(&scrolled, &opts, nav.rect.height());
    if inside
        && wheel != 0.0
        && let Some(about) = under
    {
        let factor = app.session.wheel_zoom_factor(f64::from(wheel));
        let _ = app.session.zoom_about(factor, about);
        app.canvas.zoomed_at = Some(ui.input(|i| i.time));
    }
    // A pinch, or a ⌘ or Ctrl scroll: egui decides how long the key holds after it is let go.
    let pinch = ui.input(|i| crate::animation::zoom_delta(i, &opts, app.shows_animations()));
    if inside
        && (pinch - 1.0).abs() > 1e-4
        && let Some(about) = under
    {
        let _ = app.session.zoom_about(f64::from(pinch), about);
        app.canvas.zoomed_at = Some(ui.input(|i| i.time));
    }
}

fn handle_button_navigation(app: &mut CadApp, nav: &Navigation<'_>, inside: bool) {
    // MBUTTONPAN 0: the middle button opens the object snap menu instead (and with panning goes
    // the double click's Zoom Extents), so it never moves the view.
    if !app.session.settings.mbuttonpan {
        app.canvas.pan_last = None;
        return;
    }
    let p = nav.pointer;
    let middle_pressed = nav.response.ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle));
    let focused = nav.response.ctx.input(|i| i.focused);
    if p.middle_down
        && focused
        && (app.canvas.pan_last.is_some() || (middle_pressed && inside))
        && let Some(at) = p.hover_pos
    {
        if let Some(last) = app.canvas.pan_last {
            let delta = at - last;
            if let Ok(st) = app.session.state_mut() {
                let view = st.view();
                st.set_view_quiet(cadcraft_engine::View {
                    center: view.center - nav.xf.screen_delta_to_world(delta),
                    height: view.height,
                    twist: view.twist,
                });
            }
        }
        app.canvas.pan_last = Some(at);
    } else {
        app.canvas.pan_last = None;
    }
    if p.dbl_middle && inside && !p.mods.shift {
        let _ = app.session.zoom_extents();
    }
}

struct CanvasPaint<'a> {
    app: &'a mut CadApp,
    ui: &'a mut egui::Ui,
    painter: &'a egui::Painter,
    tokens: Tokens,
    full: Rect,
    tiles: &'a [(Rect, cadcraft_engine::ModelTile)],
    rect: Rect,
    xf: Xf,
    xf_paper: Xf,
    view: cadcraft_engine::View,
    active_vp: Option<cadcraft_doc::Viewport>,
    active_clip: Option<cadcraft_render::clip::PolyClip>,
    inside: bool,
    on_menu: bool,
    hover_pos: Option<Pos2>,
    raw_world: Option<Vec2>,
}

/// The part of the hovered object a click changes ([`HoverPart`]: the piece TRIM removes, the
/// stretch EXTEND adds): a wide, see-through band in the hover colour under the usual rollover
/// highlight. The rollover look alone (a thin dashed line over the object itself) is hard to see
/// on part of an object, and this is what the user is about to change.
fn draw_hover_part(p: &egui::Painter, xf: &Xf, part: &DisplayList, color: Color32, look: Look) {
    let all: Vec<usize> = (0..part.prims.len()).collect();
    draw_highlight(p, xf, part, &all, color.gamma_multiply(0.45), Look { width: 6.0, dashed: false });
    draw_highlight(p, xf, part, &all, color, look);
}

/// Draw the display-only preview, or the active viewport's contents apart from the layout's list,
/// then the hover and selection highlights for the active space. `vp_frame` is the viewport
/// content installed for this frame, if any.
fn paint_content_highlights(
    frame: &mut CanvasPaint<'_>,
    bg: Background,
    sel: &[Handle],
    preview_look: Look,
    selection_look: Option<Look>,
    vp_frame: Option<VpFrame>,
) {
    let app = &mut *frame.app;
    let painter = frame.painter;
    let xf_paper = frame.xf_paper;
    let rect = frame.rect;
    let xf = frame.xf;
    let t = frame.tokens;
    let active_vp = &frame.active_vp;
    let active_clip = &frame.active_clip;
    let scale = frame.xf.scale;
    let (hover, cursor) = (app.canvas.hover, app.canvas.cursor);
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    // The active viewport's contents, drawn apart from the layout's list, under its own objects.
    // `masked`: its outline is in the stencil buffer this frame.
    let mut masked = false;
    let weights = weights(&app.session, xf_paper.scale);
    if let Some(only) = app.session.display_only() {
        // A command that shows only some objects while it runs (DVIEW's preview set): those,
        // in the view being changed (inside the active viewport, clipped to it).
        let clip = active_vp.as_ref().map_or(rect, |vp| {
            Rect::from_two_pos(
                xf_paper.to_screen(Vec2::new(vp.center.x - vp.width / 2.0, vp.center.y + vp.height / 2.0)),
                xf_paper.to_screen(Vec2::new(vp.center.x + vp.width / 2.0, vp.center.y - vp.height / 2.0)),
            )
            .intersect(rect)
        });
        if let Ok(st) = app.session.state() {
            // A clipped viewport's outline, in the model units the preview is built in.
            let outline =
                active_vp.as_ref().zip(active_clip.as_ref()).map(|(vp, c)| c.polygon().iter().map(|q| vp.paper_to_model(*q)).collect::<Vec<_>>());
            app.canvas.only.update(st, &only, scale, outline.as_deref());
        }
        draw_list_on_background(&painter.with_clip_rect(clip), &xf, &app.canvas.only.list, bg, weights);
    } else {
        if let Some(f) = vp_frame {
            let gpu = app.canvas.gpu.is_some();
            let clipped = painter.with_clip_rect(f.on_screen.intersect(rect));
            draw_vp_content(&mut app.canvas.vp, gpu, &clipped, &f, &xf_paper, bg, weights);
            masked = gpu && f.outline.is_some();
        }
        if app.canvas.gpu.is_some() {
            draw_list_gpu(&mut app.canvas, painter, &xf_paper, bg, weights);
        } else if let Some(list) = &app.canvas.list {
            draw_list_on_background(painter, &xf_paper, list, bg, weights);
        }
    }
    if let Some(vp) = &active_vp {
        // The active viewport: a heavy border, highlights in model units clipped to it.
        let r = Rect::from_two_pos(
            xf_paper.to_screen(Vec2::new(vp.center.x - vp.width / 2.0, vp.center.y + vp.height / 2.0)),
            xf_paper.to_screen(Vec2::new(vp.center.x + vp.width / 2.0, vp.center.y - vp.height / 2.0)),
        );
        let heavy = Stroke::new(3.0, Color32::from_rgb(0x2a, 0x2a, 0x2a));
        match &active_clip {
            Some(c) => {
                let mut pts: Vec<egui::Pos2> = c.polygon().iter().map(|q| xf_paper.to_screen(*q)).collect();
                pts.extend(pts.first().copied());
                painter.add(egui::Shape::line(pts, heavy));
            }
            None => {
                painter.rect_stroke(r, 0.0, heavy, egui::StrokeKind::Middle);
            }
        }
        if let (Ok(st), Ok(doc)) = (app.session.state(), app.session.shown_doc()) {
            // A clipped viewport's outline bounds (its outline is masked when `masked`).
            let bounds = active_clip.as_ref().map_or(r, |c| {
                let b = c.bounds();
                Rect::from_two_pos(xf_paper.to_screen(Vec2::new(b.min.x, b.max.y)), xf_paper.to_screen(Vec2::new(b.max.x, b.min.y)))
            });
            let clipped = painter.with_clip_rect(bounds.intersect(rect));
            let c = &mut app.canvas;
            if let Some(part) = &c.hover_part.list {
                draw_hover_part(&clipped, &xf, part, t.hover, preview_look);
            } else if let Some(h) = c.hover
                && !sel.contains(&h)
            {
                c.vp_hover.update(st, &doc, &[h], scale);
                let list = &c.vp_hover.list;
                draw_highlight(&clipped, &xf, list, &(0..list.prims.len()).collect::<Vec<_>>(), t.hover, preview_look);
            }
            if let Some(look) = selection_look
                && !sel.is_empty()
            {
                draw_anno_others(&mut c.anno_others, &app.session, &clipped, &xf, sel, look);
                c.vp_sel.update(st, &doc, sel, scale);
                let list = &c.vp_sel.list;
                let all = || (0..list.prims.len()).collect::<Vec<_>>();
                if c.gpu.is_some() {
                    // Shares the GPU highlight layer with the layout's own selection; the high bit
                    // keeps this list's generations apart from the layout list's.
                    let list_id = c.vp_sel.list_gen | 1 << 63;
                    let stencil = if masked { crate::gpu::Stencil::Inside } else { crate::gpu::Stencil::Off };
                    let hl = (&mut c.hl_key, &c.hl_slot, &mut c.hl_origin, &mut c.hl_infinite);
                    draw_highlight_gpu(&clipped, &xf, list, list_id, all, sel, t.selection, look, hl, stencil, crate::gpu::LAYER_HIGHLIGHT);
                    draw_highlight(&clipped, &xf, list, &c.hl_infinite, t.selection, look);
                } else {
                    draw_highlight(&clipped, &xf, list, &all(), t.selection, look);
                }
            }
        }
    } else if let CanvasState {
        list: Some(list),
        list_gen,
        prim_index,
        hover,
        hover_part,
        gpu,
        hl_key,
        hl_slot,
        hl_origin,
        hl_infinite,
        hover_hl_key,
        hover_hl_slot,
        hover_hl_origin,
        hover_hl_infinite,
        anno_others,
        ..
    } = &mut app.canvas
    {
        if let Some(part) = &hover_part.list {
            draw_hover_part(painter, &xf, part, t.hover, preview_look);
        } else if let Some(h) = *hover
            && !sel.contains(&h)
        {
            if gpu.is_some() {
                let hl = (hover_hl_key, &*hover_hl_slot, hover_hl_origin, &mut *hover_hl_infinite);
                let prims = || prim_index.prims(*list_gen, list, &[h]);
                draw_highlight_gpu(
                    painter,
                    &xf,
                    list,
                    *list_gen,
                    prims,
                    &[h],
                    t.hover,
                    preview_look,
                    hl,
                    crate::gpu::Stencil::Off,
                    crate::gpu::LAYER_HOVER,
                );
                draw_highlight(painter, &xf, list, hover_hl_infinite, t.hover, preview_look);
            } else {
                draw_highlight(painter, &xf, list, &prim_index.prims(*list_gen, list, &[h]), t.hover, preview_look);
            }
        }
        if let Some(look) = selection_look {
            if !sel.is_empty() {
                draw_anno_others(anno_others, &app.session, painter, &xf, sel, look);
            }
            if gpu.is_some() && !sel.is_empty() {
                let list_id = *list_gen;
                let hl = (hl_key, &*hl_slot, hl_origin, &mut *hl_infinite);
                draw_highlight_gpu(
                    painter,
                    &xf,
                    list,
                    list_id,
                    || prim_index.prims(list_id, list, sel),
                    sel,
                    t.selection,
                    look,
                    hl,
                    crate::gpu::Stencil::Off,
                    crate::gpu::LAYER_HIGHLIGHT,
                );
                draw_highlight(painter, &xf, list, hl_infinite, t.selection, look);
            } else {
                draw_highlight(painter, &xf, list, &prim_index.prims(*list_gen, list, sel), t.selection, look);
            }
        }
    }
}

fn paint_pointer_overlay(frame: &mut CanvasPaint<'_>, aids: AidSurface, sheet: Option<cadcraft_render::Sheet>) {
    let app = &mut *frame.app;
    let ui = &mut *frame.ui;
    let painter = frame.painter;
    let t = frame.tokens;
    let paper_rect = aids.paper;
    let surround = aids.surround;
    let rect = frame.rect;
    let full = frame.full;
    let tiles = frame.tiles;
    let xf = frame.xf;
    let inside = frame.inside;
    let on_menu = frame.on_menu;
    let hover_pos = frame.hover_pos;
    let view = frame.view;
    if let Some(cursor) = app.canvas.cursor {
        let run = app.session.tracking_run(cursor).and_then(|(from, to)| cadcraft_render::clip::clip_segment(from, to, &xf.world_bounds()));
        let ucs = app.session.input_ucs().rotation();
        let draw = |painter: &egui::Painter, snap, track| {
            // Clip the run before making dots: the last tracking point can be any distance away.
            if let Some((from, to)) = run {
                painter.extend(Shape::dotted_line(&[xf.to_screen(from), xf.to_screen(to)], track, 6.0, 1.0));
            }
            draw_tracking(painter, &xf, &app.session.tracking.acquired, app.canvas.track.as_ref(), view.height * 4.0, ucs, track);
            if let Some(hit) = app.canvas.snap {
                draw_snap_marker(painter, xf.to_screen(hit.point), &hit, snap);
            }
        };
        if let Some(paper) = paper_rect {
            // Layouts use the theme marks. Only their portions over a low-contrast surround need different ink.
            let marks = Tokens::of(crate::theme::active());
            let snap = crate::theme::mark_over_surround(surround, marks.snap);
            let track = crate::theme::mark_over_surround(surround, marks.track);
            if (snap, track) == (marks.snap, marks.track) {
                draw(painter, snap, track);
            } else {
                for (region, on_sheet) in AidSurface::regions(painter.clip_rect(), paper) {
                    let (snap, track) = if on_sheet { (marks.snap, marks.track) } else { (snap, track) };
                    draw(&painter.with_clip_rect(region), snap, track);
                }
            }
        } else {
            draw(painter, t.snap, t.track);
        }
    }
    draw_tiles(app, ui, tiles);
    // UCS icon, ViewCube and viewport label.
    if app.session.ucsicon_bits() & 1 != 0 {
        let place = crate::viewcube::IconPlace::of(app, rect, xf.twist, |p| xf.to_screen(p));
        draw_ucs_icon(painter, &place);
        // Clickable only at the Command prompt: while a command runs, a pick or a snap at the UCS
        // origin (where the icon may sit) reaches the drawing.
        if app.session.running.is_none() && app.session.pending_window.is_none() {
            crate::viewcube::ucs_icon(app, ui, rect, &place);
        }
    }
    if app.ui.show_viewcube && sheet.is_none() {
        draw_viewcube(app, ui, rect);
    }
    viewport_label(painter, rect);
    // A typed selection footprint or open window whose saved points are no longer under the
    // installed geometry cannot complete against live drawing.
    discard_uncovered_selection(app);
    // Typing and Escape reach the command line even when its overlay is hidden, unless the
    // inline constraint editor already handled this frame's keys (Enter would otherwise repeat
    // `last_command`, e.g. immediately undoing the edit after Cmd+Z).
    if !crate::parametric::take_keyboard(app) {
        crate::cmdline::keyboard(app, ui.ctx());
    }
    // Command line overlay.
    if app.ui.show_command_line {
        crate::cmdline::show(app, ui, full);
    }
    // Crosshair cursor.
    if inside && !on_menu {
        // Hide the OS cursor under the drawn crosshair, unless assistive tech needs it (#39).
        ui.ctx().set_cursor_icon(if app.ui.system_cursor { egui::CursorIcon::Crosshair } else { egui::CursorIcon::None });
        if let Some(hp) = hover_pos {
            // Use the painted sheet even in MSPACE, where the editing transform follows a
            // model viewport. The whole cursor takes one colour from its centre.
            let (at, ink) = crosshair_spot(app, &xf, hp, paper_rect, &t, surround);
            let picking = app.session.picking_objects() && app.session.pending_window.is_none();
            draw_crosshair(app, painter, rect, at, picking, ink);
            if app.canvas.cycle_badge && app.canvas.cycle.is_none() {
                cycle_badge(painter, hp);
            }
            let now = ui.input(|i| i.time);
            let world = app.canvas.xf.map(|xf| xf.to_world(hp));
            // On a grip with lengths that can show, they take the place of the details card.
            let under = grip_to_measure(app, ui, &xf, hp);
            if crate::grip_dyn::hover(app, ui, painter, aids, under) {
                hover_details::clear(app);
            } else {
                hover_details::update(app, now, hp, world);
                hover_details::draw(app, ui, painter, hp, now);
            }
        } else {
            hover_details::clear(app);
            app.canvas.grip_hover = Default::default();
        }
    } else {
        hover_details::clear(app);
        app.canvas.grip_hover = Default::default();
    }
    if inside
        && app.session.settings.dynmode
        && let Some(hp) = hover_pos
    {
        // A stretched grip shows its dimensions instead of the pointer boxes; a prompt asking for
        // a distance shows its one field and keeps the prompt and its options.
        let fields = crate::grip_dyn::draw(app, painter, aids);
        if !fields || app.session.current_prompt().is_some_and(|p| p.distance) {
            dynamic_input(app, painter, hp, fields);
        }
    }
    // Over the crosshair, so the row under the pointer reads clearly.
    cycle_list(app, painter);
    // No continuous repaint while hovering: input events repaint by themselves. Repainting every
    // frame kept a vsync swapchain's queue full (every frame waited behind queued ones) and would
    // spin the CPU with the low-latency present mode (`gpu::surface_config`).
}
/// The part of the unit circle ([`unit_circle`]) in view, as screen points.
struct UnitArc {
    /// A closed ring (the last point is the first) or an arc, within half a point of the circle.
    pts: Vec<Pos2>,
    /// How far into a dash pattern `pts[0]` lies: the arc length from the circle's angle 0, so the
    /// dashes stay where they are on the circle as the view pans (at one zoom and twist).
    along: f64,
}

/// The part of the circle of radius `r` about `base` that a scale factor prompt marks a factor of 1
/// with: all of it when the view reaches its centre, otherwise only the arc the view can show, so
/// the circle stays drawn however far in the view is zoomed. `None` when it is too small to see, or
/// misses the view.
fn unit_circle(xf: &Xf, base: Vec2, r: f64) -> Option<UnitArc> {
    use std::f64::consts::{PI, TAU};
    let radius = r * xf.scale;
    if !radius.is_finite() || radius < UNIT_CIRCLE_MIN_PX {
        return None;
    }
    // The circle's centre in points from the view's centre, y up, in f64: the centre itself may be
    // millions of points out, where an f32 screen position loses the arc.
    let o = xf.turn(base - xf.center) * xf.scale;
    if !o.x.is_finite() || !o.y.is_finite() {
        return None;
    }
    let margin = f64::from(CLIP_MARGIN);
    let half = Vec2::new(f64::from(xf.rect.width()) / 2.0 + margin, f64::from(xf.rect.height()) / 2.0 + margin);
    let near = Vec2::new((o.x.abs() - half.x).max(0.0), (o.y.abs() - half.y).max(0.0)).len();
    let far = Vec2::new(o.x.abs() + half.x, o.y.abs() + half.y).len();
    if radius < near || radius > far {
        return None;
    }
    let (start, span, closed) = if near == 0.0 {
        (0.0, TAU, true)
    } else {
        // The view lies in a range of directions from the centre, around the one toward its middle.
        let mid = (-o.y).atan2(-o.x);
        let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
        for (sx, sy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
            let a = (sy * half.y - o.y).atan2(sx * half.x - o.x) - mid;
            let a = (a + PI).rem_euclid(TAU) - PI;
            lo = lo.min(a);
            hi = hi.max(a);
        }
        (mid + lo, hi - lo, false)
    };
    // Enough chords that each stays within half a point of the circle: an angle of 2 / sqrt(radius)
    // each, pi * sqrt(radius) for the whole circle.
    let n = (span * radius.sqrt() / 2.0).ceil().clamp(if closed { 64.0 } else { 8.0 }, 4096.0) as u32;
    let c = xf.rect.center();
    let pts = (0..=n)
        .map(|i| {
            let a = start + span * f64::from(i) / f64::from(n);
            pos2(c.x + (o.x + radius * a.cos()) as f32, c.y - (o.y + radius * a.sin()) as f32)
        })
        .collect();
    // Wrapped into one turn, so the pattern's seam stays at angle 0 wherever the view lies.
    Some(UnitArc { pts, along: radius * start.rem_euclid(TAU) })
}

/// What the drawing-area aids (grip dimension lines, the unit circle) are drawn over: the model
/// background, or on a layout tab the sheet and its surround. A custom surround includes the
/// COMPARE wash when it was painted this frame.
#[derive(Clone, Copy)]
pub(crate) struct AidSurface {
    paper: Option<Rect>,
    surround: Color32,
    compared: bool,
}

impl AidSurface {
    fn new(t: &Tokens, paper: Option<Rect>, compared: bool) -> Self {
        let surround = if compared && paper.is_some() && t.layout_bg != crate::theme::SHEET_SURROUND {
            t.layout_bg.blend(compare::dimmer(t))
        } else {
            t.layout_bg
        };
        Self { paper, surround, compared }
    }

    /// `draw` gets the (ink, faint ink) pair for each region. During COMPARE the sheet and default
    /// surround use the model palette, and a custom surround gets ink chosen for its washed colour.
    pub fn paint(&self, painter: &egui::Painter, t: &Tokens, mut draw: impl FnMut(&egui::Painter, (Color32, Color32))) {
        let model = t.aids_over(t.canvas);
        let Some(paper) = self.paper else { return draw(painter, model) };
        if self.compared && t.layout_bg == crate::theme::SHEET_SURROUND {
            return draw(painter, model);
        }
        let sheet = if self.compared { model } else { t.aids_over(t.paper) };
        let surround = Tokens::aids_over_surround(self.surround);
        for (region, on_sheet) in Self::regions(painter.clip_rect(), paper) {
            draw(&painter.with_clip_rect(region), if on_sheet { sheet } else { surround });
        }
    }

    /// The parts of `clip` over the sheet (`true`) and over the surround (`false`): they do not
    /// overlap and together cover `clip` exactly. Empty parts are left out.
    fn regions(clip: Rect, paper: Rect) -> Vec<(Rect, bool)> {
        let inner = clip.intersect(paper);
        if inner.width() <= 0.0 || inner.height() <= 0.0 {
            return vec![(clip, false)];
        }
        [
            (inner, true),
            (Rect::from_min_max(clip.min, pos2(clip.max.x, inner.min.y)), false),
            (Rect::from_min_max(pos2(clip.min.x, inner.max.y), clip.max), false),
            (Rect::from_min_max(pos2(clip.min.x, inner.min.y), pos2(inner.min.x, inner.max.y)), false),
            (Rect::from_min_max(pos2(inner.max.x, inner.min.y), pos2(clip.max.x, inner.max.y)), false),
        ]
        .into_iter()
        .filter(|(r, _)| r.width() > 0.0 && r.height() > 0.0)
        .collect()
    }
}

/// The dashed unit circle ([`unit_circle`]) as shapes, its dashes running on unbroken round the
/// whole of it.
fn unit_circle_shapes(xf: &Xf, clip: Rect, base: Vec2, r: f64, stroke: Stroke) -> Vec<Shape> {
    unit_circle(xf, base, r).map_or_else(Vec::new, |arc| dashed_path(clip, &arc.pts, arc.along, stroke, 5.0, 3.0))
}

/// The unit circle is drawn from this radius on screen (points); a larger one is drawn as far as
/// the view shows it.
const UNIT_CIRCLE_MIN_PX: f64 = 2.0;

struct DoubleClickContext<'a> {
    inside: bool,
    double: bool,
    hover: Option<Pos2>,
    xf: Xf,
    xf_paper: Xf,
    scale: f64,
    active_viewport: &'a Option<cadcraft_doc::Viewport>,
    active_clip: &'a Option<cadcraft_render::clip::PolyClip>,
}

fn handle_double_click(app: &mut CadApp, ctx: DoubleClickContext<'_>) -> Option<bool> {
    let DoubleClickContext { inside, double, hover, xf, xf_paper, scale, active_viewport, active_clip } = ctx;
    if inside
        && double
        && !app.session.prompting()
        && matches!(app.session.layout_space(), cadcraft_doc::Space::Paper(_))
        && let Some(hp) = hover
    {
        let pp = xf_paper.to_world(hp);
        let in_rect = |v: &cadcraft_doc::Viewport| (pp.x - v.center.x).abs() <= v.width / 2.0 && (pp.y - v.center.y).abs() <= v.height / 2.0;
        let in_active = active_viewport.as_ref().is_some_and(|v| active_clip.as_ref().map_or(in_rect(v), |c| c.contains(pp)));
        // In paper space, a double-click on paper-space text edits it, as on the Model tab;
        // only elsewhere does it enter the viewport under the cursor.
        if active_viewport.is_none() && edit_text_at(app, pp) {
            return None;
        }
        // The same for an image on the sheet: the Adjust Image window.
        if active_viewport.is_none()
            && app.session.running.is_none()
            && let Some(h) = image_at(app, pp, scale)
        {
            crate::imagedlg::open_on(app, h);
            return Some(true);
        }
        if !in_active {
            app.canvas.hot_grips.clear();
            app.session.pending_window = None;
            app.canvas.press = None;
            // A viewport seen from below refuses the click and says why; the active one stays.
            if app.run("mspace", serde_json::json!({"at": [pp.x, pp.y]})).is_err()
                && active_viewport.is_some()
                && app.session.viewport_at(pp).is_none()
            {
                let _ = app.run("pspace", serde_json::json!({}));
            }
            app.session.pending_window = None;
            app.canvas.press = None;
            app.canvas.list = None;
            return None;
        }
    }
    // The text, hatch and array editor handoffs hit live drawing geometry. Only hand one an
    // object where the installed viewport content list actually draws geometry: a double-click in
    // an unrendered part of a rebuilding viewport must not edit something it has not shown.
    let world = hover.filter(|_| inside).map(|hp| xf.to_world(hp));
    let presented = world.is_none_or(|w| content_covers_model(app, w));
    // Double-click text to edit it, as in AutoCAD: TEXTEDIT with that object already picked.
    if inside
        && double
        && app.session.running.is_none()
        && presented
        && let Some(w) = world
        && edit_text_at(app, w)
    {
        return None;
    }

    let mut hatch_dialog = false;
    // Double-click a hatch (no command running) to edit it in the Hatch Edit dialog. The click is
    // used up: it must not also start a grip edit on the hatch's centre grip below.
    if inside
        && double
        && app.session.running.is_none()
        && presented
        && let Some(w) = world
        && let Some(h) = hatch_at(app, w, scale)
    {
        app.session.set_selection(vec![h]);
        crate::hatchdlg::open_edit(app);
        hatch_dialog = true;
    }
    // Double-click an image (no command running) to adjust it in the Adjust Image window; the
    // click is used up, as for an array.
    if inside
        && double
        && app.session.running.is_none()
        && presented
        && let Some(w) = world
        && let Some(h) = image_at(app, w, scale)
    {
        crate::imagedlg::open_on(app, h);
        return Some(true);
    }
    // Double-click an array (no command running) to edit it in the live Array window. The click is
    // used up: it must not also start a grip edit on the array's grips below.
    if inside
        && double
        && app.session.running.is_none()
        && presented
        && let Some(w) = world
        && let Some(h) = array_at(app, w, scale)
    {
        app.session.set_selection(vec![h]);
        crate::arraydlg::open_edit(app);
        return Some(true);
    }

    Some(hatch_dialog)
}

fn update_canvas_cursor(
    app: &mut CadApp,
    ui: &egui::Ui,
    xf: &Xf,
    inside: bool,
    hover: Option<Pos2>,
) -> (Option<Vec2>, Option<crate::dyninput::Frame>) {
    let raw_world = hover.filter(|_| inside).map(|p| xf.to_world(p));
    // A point typed into the Dynamic Input boxes holds the cursor, and a click uses it up; at a
    // scale factor prompt too, which shows one box but reads a typed point the same way.
    let dyn_frame = crate::cmdline::entry_frame(app);
    let shift = ui.ctx().input(|i| i.modifiers.shift);
    track_cursor(app, raw_world, xf, ui.ctx(), dyn_frame, shift);

    (raw_world, dyn_frame)
}

/// How long after a wheel notch the pointer picks again what is under it, in seconds. A zoom about
/// the pointer keeps the point under it and only shrinks or grows the aperture, while a pick at a
/// new zoom may have to draw a large block again: one for each notch made zooming stutter.
const ZOOM_REST: f64 = 0.12;

/// The object under `world` within the pick aperture at `scale`, when selection preview shows it.
fn hover_object(app: &CadApp, world: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let filter = app.session.settings.previewfilter;
    let ap = app.session.settings.pickbox.max(1.0) * 1.5 / scale;
    app.session
        .pick_shown(&st.edit_space(), world, ap)
        .ok()
        .flatten()
        .filter(|h| st.doc.entity(*h).is_none_or(|e| !cadcraft_engine::select::preview_filtered(&st.doc, e, filter)))
}

/// Update the hovered object, selection-cycling badge and related keyboard state for the pointer
/// this frame (`raw_world` is the pointer in drawing units at `scale`).
fn update_hover(app: &mut CadApp, ui: &egui::Ui, inside: bool, hover_pos: Option<Pos2>, raw_world: Option<Vec2>, scale: f64) {
    sync_view_pick_filter(app);
    // The cursor picks objects (pick box, rollover highlight): "Select objects" and single-object
    // prompts, or no command with PICKFIRST on; SELECTIONPREVIEW says in which of those it shows.
    let selecting = app.session.previews_selection();
    // Nothing is drawn for model geometry outside the active viewport's installed coverage, so
    // hover must not pick what is only in the live drawing there.
    let covered = raw_world.is_none_or(|w| content_covers_model(app, w));
    // What the cursor is over also depends on the layers frozen in the active viewport, and those
    // can change while the pointer rests (VPLAYER, undo, another viewport made the active one).
    let refrozen = match app.session.state() {
        Ok(st) if st.viewport_frozen() != app.canvas.hover_frozen.as_slice() => {
            app.canvas.hover_frozen = st.viewport_frozen().to_vec();
            true
        }
        _ => false,
    };
    // So do which drawing is active and what is in it, which can change while the pointer rests too.
    let switched = match app.session.state() {
        Ok(st) if (st.uid, st.revision) != app.canvas.hover_doc => {
            app.canvas.hover_doc = (st.uid, st.revision);
            true
        }
        _ => false,
    };
    if inside && selecting && app.session.pending_window.is_none() {
        let view = raw_world.map(|w| (w, scale));
        if !covered {
            app.canvas.hover = None;
            app.canvas.hover_at = None;
            app.canvas.hover_world = None;
        } else {
            // Still zooming: the highlight stays until the wheel rests, and a frame then picks again.
            // Not once the view has panned, which brings another point under a resting pointer (a
            // zoom about it keeps the point, to within rounding).
            let rest = app.canvas.zoomed_at.map_or(0.0, |at| ZOOM_REST - (ui.input(|i| i.time) - at));
            let same_point = raw_world.zip(app.canvas.hover_world).is_some_and(|(w, (was, _))| w.dist(was) * scale < 0.5);
            let zooming = rest > 0.0 && rest <= ZOOM_REST && hover_pos == app.canvas.hover_at && same_point && !refrozen && !switched;
            if zooming && view != app.canvas.hover_world {
                ui.ctx().request_repaint_after_secs(rest as f32);
            } else if (hover_pos != app.canvas.hover_at || view != app.canvas.hover_world || refrozen || switched)
                && let Some(w) = raw_world
            {
                app.canvas.hover = hover_object(app, w, scale);
                app.canvas.hover_at = hover_pos;
                app.canvas.hover_world = view;
            }
        }
    } else {
        app.canvas.hover = None;
        app.canvas.hover_at = None;
        app.canvas.hover_world = None;
    }
    // An Esc while a shortcut is being recorded is the recorder's.
    if app.canvas.cycle.is_some() && !crate::keys::recording(ui.ctx()) && crate::framework::take_fresh_escape(ui.ctx()) {
        app.canvas.cycle = None;
    }
    // The open selection cycling list highlights the object of the row under the pointer.
    if let Some(c) = &app.canvas.cycle {
        app.canvas.hover = hover_pos.and_then(|hp| c.row_at(hp));
        app.canvas.hover_at = None;
        app.canvas.hover_world = None;
    }
    shift_space_cycle(app, ui, hover_pos.filter(|_| inside), raw_world);
    let installed = (app.canvas.list_gen, app.canvas.vp.coverage_generation());
    if inside
        && (hover_pos != app.canvas.cycle_badge_at
            || raw_world != app.canvas.cycle_badge_world
            || app.canvas.cycle_badge_installed != Some(installed)
            || refrozen
            || switched)
    {
        app.canvas.cycle_badge = covered && raw_world.is_some_and(|w| app.session.cycling_badge(w));
        app.canvas.cycle_badge_at = hover_pos;
        app.canvas.cycle_badge_world = raw_world;
        app.canvas.cycle_badge_installed = Some(installed);
    } else if !inside {
        app.canvas.cycle_badge = false;
        app.canvas.cycle_badge_at = None;
        app.canvas.cycle_badge_world = None;
        app.canvas.cycle_badge_installed = None;
    }
}

/// Refresh the pointer-derived state after paint installs geometry or adopts a projection
/// different from the one input was sampled with. Input is not replayed: clicks and keys already
/// ran against the geometry that was on screen, while the resting pointer's cursor, snap, hover
/// and cycling state belong to the installed geometry drawn now.
fn refresh_pointer_for_installed(app: &mut CadApp, ctx: &egui::Context, inside: bool, hover_pos: Option<Pos2>, xf: &Xf) -> Option<Vec2> {
    let raw_world = hover_pos.filter(|_| inside).map(|p| xf.to_world(p));
    let dyn_frame = crate::cmdline::entry_frame(app);
    let shift = ctx.input(|i| i.modifiers.shift);
    track_cursor(app, raw_world, xf, ctx, dyn_frame, shift);
    // The view changed under any open cycling list or Shift+Space highlight.
    app.canvas.cycle = None;
    app.canvas.hover_cycle = None;
    let selecting = app.session.previews_selection();
    let covered = raw_world.is_none_or(|w| content_covers_model(app, w));
    if inside && selecting && app.session.pending_window.is_none() && covered && raw_world.is_some() {
        app.canvas.hover = raw_world.and_then(|w| hover_object(app, w, xf.scale));
        app.canvas.hover_at = hover_pos;
        app.canvas.hover_world = raw_world.map(|w| (w, xf.scale));
    } else {
        app.canvas.hover = None;
        app.canvas.hover_at = None;
        app.canvas.hover_world = None;
    }
    if inside {
        app.canvas.cycle_badge = covered && raw_world.is_some_and(|w| app.session.cycling_badge(w));
        app.canvas.cycle_badge_at = hover_pos;
        app.canvas.cycle_badge_world = raw_world;
        app.canvas.cycle_badge_installed = Some((app.canvas.list_gen, app.canvas.vp.coverage_generation()));
    } else {
        app.canvas.cycle_badge = false;
        app.canvas.cycle_badge_at = None;
        app.canvas.cycle_badge_world = None;
        app.canvas.cycle_badge_installed = None;
    }
    raw_world
}

/// Whether the typed selection mode in progress would have its footprint inside the active
/// viewport's installed coverage, optionally including `extra` as the point about to be added.
/// Coverage is convex, so covered vertices keep fence and polygon edges covered too; a box checks
/// the corners of its world bounds.
pub(crate) fn select_mode_covered(app: &CadApp, extra: Option<Vec2>) -> bool {
    use cadcraft_engine::select::SelectKind;
    let Some(mode) = app.session.select_mode.as_ref() else { return true };
    let covered = |p: Vec2| content_covers_visible_model(app, p);
    match mode.kind {
        SelectKind::Window | SelectKind::Crossing | SelectKind::Box => match (mode.pts.first().copied(), mode.pts.get(1).copied().or(extra)) {
            (Some(a), Some(b)) => Bounds2::new(a, b).corners().into_iter().all(covered),
            (Some(a), None) => covered(a),
            (None, Some(b)) => covered(b),
            (None, None) => true,
        },
        SelectKind::Fence | SelectKind::WPolygon | SelectKind::CPolygon => mode.pts.iter().copied().chain(extra).all(covered),
        SelectKind::Group => true,
    }
}

/// Drop selection state whose saved footprint lies in an area of the active viewport the installed
/// list has not drawn after navigation: an open implied window whose corner is blank, or a typed
/// selection mode with undrawn vertices. Enter has no new point to reject, so this cancels keyboard
/// completion (fence/polygon vertices) before it can select live geometry outside the presented view.
pub(crate) fn discard_uncovered_selection(app: &mut CadApp) {
    let corner = app.session.pending_window.as_ref().map(|w| w.corner);
    if corner.is_some_and(|p| !content_covers_visible_model(app, p)) {
        app.session.cancel_window();
        if let Some(press) = app.canvas.press.as_mut() {
            press.retire_window();
        }
    }
    if app.session.select_mode.is_some() && !select_mode_covered(app, None) {
        app.session.select_mode = None;
    }
}

/// Retire a held press whose selection window is no longer pending: another path cancelled it or
/// opened a different window, so the old release must not complete or clear that window. A
/// transparent command holding the exact window aside in the same space keeps the press its own.
pub(crate) fn retire_unowned_window(app: &mut CadApp) {
    let current = app.session.pending_window;
    let held_aside = if current.is_none() { app.session.suspended_window() } else { None };
    if let Some(press) = app.canvas.press.as_mut()
        && press.opened_window
        && !press.owns_window(current)
        && !press.owns_window(held_aside)
    {
        press.retire_window();
    }
}

/// Report the active split viewport's installed geometry to the session, so screen-derived picks
/// cannot hit live objects or parts of objects outside what the viewport has drawn.
pub(crate) fn sync_view_pick_filter(app: &mut CadApp) {
    let filter = viewport::installed_split_viewport(app).and_then(|(_, vp)| app.canvas.vp.pick_filter(&vp));
    app.session.set_view_pick_filter(filter);
}

struct PressContext {
    rect: Rect,
    xf: Xf,
    inside: bool,
    middle_down: bool,
    mods: egui::Modifiers,
    /// Whether a press on a grip clicks it when the button comes up. Not on the second click of a
    /// double-click with no command running: that one opened the Hatch Edit dialog or did nothing,
    /// and must not also start a grip edit.
    grip_clicks: bool,
    /// Layout mode is on: it takes the pointer, so no press picks or selects (see [`crate::layout_mode`]).
    layout_mode: bool,
}

/// Clicks count when the button goes down, where it went down, however fast the mouse moves
/// (#1001, #815): each press among this frame's events places its point, picks its object or sets a
/// selection window's corner at once. What the pointer does while the button is held only decides
/// whether the press becomes a drag ([`press`]): a drag closes the window its press opened where
/// the button comes up, or far from where it went down whatever the time held ([`press::SWEEP_DISTANCE`]);
/// after a click the window waits for the next press. A press on a grip
/// (idle) clicks the grip when the button comes up near it, however long it was held (#2813).
/// Presses while ZOOM Realtime runs are left to the clicks in [`show`]. Returns whether a press
/// handled here was released this frame (its click must not count again).
fn handle_presses(app: &mut CadApp, ui: &egui::Ui, context: &PressContext) -> bool {
    let PressContext { rect, xf, inside, middle_down, mods, grip_clicks, layout_mode } = *context;
    let (steps, now, primary_down) = ui.input(|i| (press::steps(&i.events), i.time, i.pointer.primary_down()));
    sync_view_pick_filter(app);
    retire_unowned_window(app);
    let screen_pointer = app.session.set_screen_pointer(true);
    // A double-click is reported per frame, so only the last release of the frame can be its
    // second click: a slow frame can hold both clicks.
    let mut releases_left = steps.iter().filter(|s| matches!(s, press::Step::Up(_))).count();
    let mut click_used = false;
    for step in steps {
        // An earlier step (ending a transparent command) can restore a saved window whose corner
        // is now in an undrawn area; it must not complete on this step.
        discard_uncovered_selection(app);
        match step {
            press::Step::Down(pos, m) => {
                app.canvas.press = None;
                if !inside || !rect.contains(pos) || middle_down || layout_mode {
                    continue;
                }
                // A press on the Dynamic Input options menu is the menu's (picked on release);
                // elsewhere it closes the menu and counts as usual.
                if app.cmd.options.is_some() {
                    if app.cmd.option_at(pos).is_some() {
                        continue;
                    }
                    app.cmd.options = None;
                }
                // Shift+left is the zoom gesture: the press is held until the button comes up. A
                // Shift+drag Zoom Window drops it, and anything else is a Shift click placed where
                // the button went down with the modifiers of this press (Shift may be let go first;
                // see the Up step below). A press on a grip with no command running is the grip's
                // click, as without Shift.
                if m.shift && !m.ctrl && !m.alt {
                    let prompting = app.session.prompting();
                    // An open cycling list, or a Shift+Space highlight, takes the click before a
                    // grip under it.
                    let cycling = app.canvas.cycle.is_some() || app.canvas.hover_cycle.is_some();
                    let grip = !prompting && !cycling && !press_takes(app, &xf, pos);
                    app.canvas.press = Some(if grip { press::Press::on_grip(pos, m) } else { press::Press::shift_click(pos, m, prompting) });
                    continue;
                }
                // Selection cycling: the press picks a row of the open list, or opens the list over
                // overlapping objects (#1149). Its release must not count again.
                if cycle_click(app, &xf, Some(pos), Some(xf.to_world(pos)), m.shift) {
                    app.canvas.press = Some(press::Press::new(pos, false));
                    continue;
                }
                if press_takes(app, &xf, pos) {
                    let opened = press_at(app, &xf, ui.ctx(), pos, m);
                    let mut press = press::Press::new(pos, opened);
                    if opened && let Some(window) = app.session.pending_window {
                        press.remember_window(window);
                    }
                    app.canvas.press = Some(press);
                } else if !app.session.realtime_zoom_active() && !app.session.realtime_pan_active() {
                    // A grip with no command running: clicked when the button comes up. egui
                    // calls a press held longer than 0.8 s a drag, and a slow drawing's frames
                    // can make an ordinary click that long (#2813).
                    app.canvas.press = Some(press::Press::on_grip(pos, m));
                }
            }
            press::Step::Move(pos) => {
                if let Some(p) = &mut app.canvas.press {
                    p.moved(pos, now);
                }
            }
            press::Step::Up(pos) => {
                releases_left -= 1;
                let last_release = releases_left == 0;
                let Some(mut p) = app.canvas.press.take() else { continue };
                if release_shift_press(app, ui, &xf, &mut p, pos, now, last_release) {
                    click_used = true;
                    continue;
                }
                click_used = true;
                if p.is_on_grip() {
                    if grip_clicks && let Some((at, m)) = p.grip_click(pos) {
                        if let Some(g) = crate::dyngrips::at(app, &xf, Some(at)) {
                            crate::dyngrips::click(app, g);
                        } else if let Some(g) = grip_at(app, &xf, Some(at)) {
                            click_grip(app, g, m.shift);
                        } else if let Some(h) = crate::clipgrips::at(app, &xf, Some(at)) {
                            crate::clipgrips::click(app, h);
                        }
                    }
                    continue;
                }
                // PICKDRAG off: a window takes two clicks, a drag doesn't close it (#1032).
                let pending = app.session.pending_window;
                if app.session.settings.pickdrag && p.released_as_drag(pos, now) && p.owns_window(pending) {
                    let end = xf.to_world(pos);
                    let covered = content_covers_model(app, end);
                    let done = if app.session.prompting() {
                        if covered { app.session.input(Input::Point(end)) } else { app.session.input_point_empty(end) }
                    } else if covered {
                        app.session.idle_click(end, mods.shift)
                    } else {
                        app.session.idle_click_empty(end, mods.shift)
                    };
                    if let Err(e) = done {
                        app.session.echo(e.to_string());
                    }
                } else if p.may_clear(pos) && p.owns_window(pending) {
                    app.session.idle_release();
                }
            }
        }
    }
    if !primary_down {
        // The button came up where we didn't see it (outside the window, say).
        app.canvas.press = None;
    }
    app.session.set_screen_pointer(screen_pointer);
    click_used
}

/// Finish a released held Shift+left press; returns whether `press` was one. A drag, whether or not
/// it became a Zoom Window, drops it. Any other release is a Shift click where the button went
/// down, with the modifiers of the press (Shift may have been let go before the button). It is
/// dropped when a command started or ended while the button was down: the press was not meant for
/// what is there now. The second click of a Shift+double-click Zoom Previous is not delivered (the
/// first click still counts, as on main); with no command running it also closes the window that
/// first click may have opened.
fn release_shift_press(app: &mut CadApp, ui: &egui::Ui, xf: &Xf, press: &mut press::Press, pos: Pos2, now: f64, last_release: bool) -> bool {
    let Some((modifiers, prompting)) = press.shift_press() else { return false };
    let second_click = last_release && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
    let at = press.origin();
    let dragged = press.released_as_drag(pos, now);
    if !app.canvas.zoom_drag_stopped && !dragged && app.session.prompting() == prompting {
        if second_click {
            if !prompting {
                app.session.pending_window = None;
            }
        } else if prompting {
            // The command reads Shift from the session (TRIM/EXTEND pick the opposite edit with it)
            // as well as from the modifiers passed to `press_at`.
            app.session.shift_down = modifiers.shift;
            press_at(app, xf, ui.ctx(), at, modifiers);
        } else if !cycle_click(app, xf, Some(at), Some(xf.to_world(at)), modifiers.shift) {
            press_at(app, xf, ui.ctx(), at, modifiers);
        }
    }
    true
}

/// Whether a quick right-click cancels the running command instead of acting as Enter: it asks for
/// the insertion point of an INSERT the Blocks palette started. AutoCAD's Enter asks the point again,
/// and Escape (or this) is how a placement ends, so the palette's own placements get a way out
/// with the mouse.
pub(crate) fn right_click_cancels_placing(app: &CadApp) -> bool {
    app.canvas.palette_insert == Some(app.session.commands_started)
        && app.session.current_prompt().is_some_and(|p| p.message == "Specify insertion point")
}

/// A press in the drawing gives it the keyboard focus, so Tab reaches the command line. Real presses only: with the
/// drawing focused, egui makes Enter and Space clicks of it.
fn focus_on_press(resp: &egui::Response) {
    if resp.is_pointer_button_down_on() && resp.ctx.input(|i| i.pointer.any_pressed()) {
        resp.request_focus();
    }
}

/// A drawing that opens or becomes active asks for the keyboard focus, because typing goes to its command line. So does
/// the drawing while nothing is focused and its command line has work for Tab. It waits for a modal dialog, menu or
/// popup to close, and leaves the focus with a text field and with a widget of another window. Called after [`show`], so
/// a key that opened the drawing is not read again by the command line.
pub(crate) fn focus_opened(app: &mut CadApp, ctx: &egui::Context) {
    let doc = app.session.docs.get(app.session.active).map(|doc| doc.uid);
    if app.canvas.shown != doc {
        app.canvas.shown = doc;
        app.canvas.wants_focus = true;
    }
    let focused = ctx.memory(|memory| memory.focused());
    // Escape in a palette's field leaves the focus nowhere.
    let tab_work = focused.is_none() && crate::cmdline::tab_has_work(app);
    if !(app.canvas.wants_focus || tab_work) || crate::framework::overlay_open(app, ctx) {
        return;
    }
    app.canvas.wants_focus = false;
    let drawing = crate::framework::drawing_id();
    let layer = |id| ctx.read_response(id).map(|widget| widget.layer_id);
    if !ctx.text_edit_focused() && focused.is_none_or(|id| layer(id) == layer(drawing)) {
        ctx.memory_mut(|memory| memory.request_focus(drawing));
    }
}

/// The annotation view (drawing units per paper unit) of the active viewport projection embedded
/// in the installed layout list, when that list draws the active viewport (a clipped viewport
/// without a stencil buffer). Screen hit testing uses this while a quiet zoom awaits its rebuild.
fn installed_anno_view(app: &CadApp, active_vp: Option<&cadcraft_doc::Viewport>) -> Option<f64> {
    active_vp?;
    if app.session.display_only().is_some() || app.canvas.list.is_none() {
        return None;
    }
    let st = app.session.state().ok()?;
    if app.canvas.key.0 != st.uid {
        return None;
    }
    let h = st.mspace?;
    let (_, vp) = app.canvas.embedded_vps.iter().find(|(sh, _)| *sh == h)?;
    let view = vp.view_height / vp.height;
    (view.is_finite() && view > 0.0).then_some(view)
}

/// Report the interaction projection the canvas is showing to the session for screen hit testing.
fn report_view_projection(app: &mut CadApp, scale: f64, active_vp: Option<&cadcraft_doc::Viewport>) {
    let anno = installed_anno_view(app, active_vp);
    app.session.set_view_scale(scale);
    app.session.set_view_anno_view(anno);
}

/// The transform the canvas shows and interacts with this frame. The active viewport embedded
/// in the layout list is drawn with the projection that list was built for, which can lag a quiet
/// view change while its rebuild runs in the background; picks, snaps, grips and highlights follow
/// the geometry on screen, not the newer stored view. A display-only preview draws its own list
/// in the live view, so it uses the live projection instead.
fn interaction_xf(app: &CadApp, live: Xf, xf_paper: &Xf, active_vp: Option<&cadcraft_doc::Viewport>) -> Xf {
    if active_vp.is_none() || app.session.display_only().is_some() {
        return live;
    }
    let Some(st) = app.session.state().ok() else { return live };
    if app.canvas.list.is_none() || app.canvas.key.0 != st.uid {
        return live;
    }
    let Some(h) = st.mspace else { return live };
    let Some((_, vp)) = app.canvas.embedded_vps.iter().find(|(sh, _)| *sh == h) else { return live };
    projection_xf(xf_paper, vp).unwrap_or(live)
}

/// Make the fit a newly shown drawing asks for. egui can lay a window's first frame out twice,
/// and the menu bar can be a fraction of a point taller the second time, which leaves the canvas
/// that much shorter than it was fitted for. So a size that changed by the next paint fits once
/// more.
fn fit_when_due(app: &mut CadApp, size: (f64, f64)) {
    let again = app
        .canvas
        .first_fit
        .take()
        .is_some_and(|(doc, fitted_for, view)| fitted_for != size && app.session.state().is_ok_and(|st| st.uid == doc && st.view() == view));
    let due = app.canvas.zoom_pending || app.session.state().is_ok_and(|st| st.first_frame_fit_pending());
    if !(due || again) {
        return;
    }
    app.canvas.zoom_pending = false;
    // Fitting once more is the same fit, not a view of its own for ZOOM Previous.
    let history = if due { None } else { app.session.state().ok().map(|st| st.view_history.clone()) };
    let made = matches!(app.session.fit_on_first_frame(), Ok(None));
    if let (Some(history), Ok(st)) = (history, app.session.state_mut()) {
        st.view_history = history;
    }
    if due && made {
        app.canvas.first_fit = app.session.state().ok().map(|st| (st.uid, size, st.view()));
    }
}

/// Draw the drawing area and handle its input (zoom and pan, picking, the crosshair) for this
/// frame.
///
/// It also owns the cursor-visibility contract: the OS cursor is hidden only while the pointer is
/// over the drawing area *and* the canvas is the topmost layer under it, so the drawn crosshair
/// replaces the pointer over the drawing alone. A menu bar, an open menu (including its frame, not
/// just its items), a tooltip or a floating palette above the canvas keeps the normal OS cursor
/// visible (#1701), and so do the menus painted on the canvas itself (see [`over_canvas_menu`]).
pub fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let area = ui.available_rect_before_wrap();
    let full = crate::cmdline::dock(app, area);
    // Tiled model viewports (VPORTS): the current tile is the drawing area below; `draw_tiles`
    // draws the others.
    let tiles = tile_rects(app, full);
    let rect = tiles.iter().find(|(_, tile)| tile.active).map_or(full, |(r, _)| *r);
    let resp = ui.interact(full, crate::framework::drawing_id(), Sense::click_and_drag());
    focus_on_press(&resp);
    settle_before_click(app, ui, full);
    let painter = ui.painter_at(rect);
    app.canvas.rect = Some(rect);
    let size = (f64::from(rect.width()).max(1.0), f64::from(rect.height()).max(1.0));
    app.session.viewport_px = size;
    fit_when_due(app, size);
    sync_view_pick_filter(app);
    // A running IMAGEADJUST shows on its images before it is kept.
    images::set_preview(ui.ctx(), app.session.image_adjust());
    let Ok(st) = app.session.state() else { return };
    let view = st.view();
    let scale = f64::from(rect.height()) / view.height.max(1e-12);
    let xf = Xf { rect, center: view.center, scale, twist: view.twist };
    app.canvas.xf = Some(xf);

    // ---------- input ----------
    let pointer = ui.input(|i| PointerInput {
        hover_pos: i.pointer.hover_pos(),
        mods: i.modifiers,
        middle_down: i.pointer.middle_down(),
        pressed_primary: i.pointer.primary_clicked(),
        pressed_secondary: i.pointer.secondary_clicked(),
        dbl_middle: i.pointer.button_double_clicked(egui::PointerButton::Middle),
        dbl_primary: i.pointer.button_double_clicked(egui::PointerButton::Primary),
    });
    let navigation = Navigation { rect, tiles: &tiles, response: &resp, xf, pointer };
    let Some((inside, on_menu)) = navigate_canvas(app, ui, &navigation) else { return };
    // A dialog the running command waits on (QLEADER's Leader Settings, INSERT's Edit Attributes) is
    // modal: the drawing beside it takes no press, click, double-click or right-click while it is up.
    // Wheel zoom and middle-button pan above still work. A press that went down before the dialog
    // came up is dropped too, so its release is no grip click or selection window corner.
    let dialog = command_dialog_up(app);
    if dialog {
        app.canvas.press = None;
    }
    let inside = inside && !dialog;
    let PointerInput { hover_pos, mods, middle_down, pressed_primary, pressed_secondary, dbl_primary, .. } = pointer;
    // A Shift+double-click is the zoom gesture alone: Zoom Previous already ran above, and the
    // double-click must not also switch space or open a text/hatch editor.
    let shift_zoom = inside && mods.shift && !mods.ctrl && !mods.alt;
    let dbl_primary = dbl_primary && !shift_zoom;
    // Re-read the view after navigation.
    let view = app.session.state().map(|s| s.view()).unwrap_or(view);
    let scale = f64::from(rect.height()) / view.height.max(1e-12);
    let xf = Xf { rect, center: view.center, scale, twist: view.twist };
    app.canvas.xf = Some(xf);
    // The paper (display) transform; equal to `xf` except inside an MSPACE viewport.
    let (xf_paper, active_vp) = match app.session.state() {
        Ok(st) => {
            let pv = st.paper_view();
            // Paper space is never twisted.
            let xp = Xf { rect, center: pv.center, scale: f64::from(rect.height()) / pv.height.max(1e-12), twist: 0.0 };
            (if st.mspace.is_some() { xp } else { xf }, st.active_viewport().map(|(_, v)| v))
        }
        Err(_) => (xf, None),
    };
    let xf = interaction_xf(app, xf, &xf_paper, active_vp.as_ref());
    let scale = xf.scale;
    report_view_projection(app, scale, active_vp.as_ref());
    app.canvas.xf = Some(xf);
    discard_uncovered_selection(app);
    // A clipped active viewport's outline (picks and its heavy border follow it).
    let active_clip = app.session.state().ok().and_then(|st| st.active_viewport().and_then(|(h, v)| cadcraft_render::viewport_clip(&st.doc, h, &v)));
    // Layout mode takes a double-click on a rectangle (it opens the layout) before text or hatch editing could.
    let layout_on = app.canvas.layout.active(&app.session);
    let screen_pointer = app.session.set_screen_pointer(true);
    let Some(hatch_dialog) = handle_double_click(
        app,
        DoubleClickContext {
            inside,
            double: dbl_primary && !layout_on,
            hover: hover_pos,
            xf,
            xf_paper,
            scale,
            active_viewport: &active_vp,
            active_clip: &active_clip,
        },
    ) else {
        app.session.set_screen_pointer(screen_pointer);
        return;
    };

    // Selection cycling's list closes when the prompt, the drawing or the view changes.
    let key: CycleKey = (
        app.session.running.as_ref().map(|r| r.id.clone()),
        app.session.current_prompt().map(|p| p.message),
        app.session.state().map_or(0, |st| st.uid),
        app.session.state().map_or(0, |st| st.revision),
        xf.center,
        xf.scale,
    );
    if app.canvas.cycle_key.as_ref() != Some(&key) {
        app.canvas.cycle = None;
        app.canvas.hover_cycle = None;
        app.canvas.cycle_key = Some(key);
    }
    let idle_double = pointer.dbl_primary && app.session.running.is_none();
    let grip_clicks = !hatch_dialog && !idle_double;
    let click_used = handle_presses(
        app,
        ui,
        &PressContext { rect, xf, inside, middle_down, mods, grip_clicks, layout_mode: app.canvas.layout.active(&app.session) },
    );

    let (raw_world, dyn_frame) = update_canvas_cursor(app, ui, &xf, inside, hover_pos);
    // Layout mode takes the pointer: the drawing's own objects are not picked meanwhile.
    let layout_mode = crate::layout_mode::interact(app, ui, &xf, inside);

    // A click on the Dynamic Input options menu picks the keyword; elsewhere it closes the menu.
    let mut picked = false;
    if pressed_primary && app.cmd.options.is_some() {
        match hover_pos.and_then(|h| app.cmd.option_at(h)) {
            Some(k) => {
                crate::cmdline::pick_option(app, k);
                picked = true;
            }
            None => app.cmd.options = None,
        }
    }
    // A double-click with no command running (on a layout viewport, say) leaves no selection
    // window behind; while a command asks for points, every click still counts (#815).
    let idle_dbl = dbl_primary && app.session.running.is_none();
    if idle_dbl {
        app.session.pending_window = None;
        app.canvas.press = None;
    }
    let pressed_primary = pressed_primary && !picked && !hatch_dialog && !idle_dbl && !layout_mode;
    let cycled = pressed_primary && !click_used && !middle_down && cycle_click(app, &xf, hover_pos, raw_world.filter(|_| inside), mods.shift);
    // Clicks the presses above left alone: on grips, and during ZOOM Realtime.
    if inside
        && pressed_primary
        && !click_used
        && !middle_down
        && !cycled
        && let Some(p) = app.canvas.cursor
    {
        if app.session.prompting() {
            // Ctrl held while picking the point of a grip edit makes copies (the Copy option).
            if mods.ctrl && app.session.running.as_ref().is_some_and(|r| r.id == "grip") {
                let _ = app.session.input(Input::Keyword("Copy".into()));
            }
            let point = raw_world.unwrap_or(p);
            let covered = content_covers_model(app, point);
            let result = if app.session.picking_objects() && !covered {
                app.session.click_empty(p, mods.shift)
            } else {
                pick_command_point(app, p, point, mods.shift, dyn_frame, covered)
            };
            if let Err(e) = result {
                app.session.echo(e.to_string());
            }
        } else if let Some(g) = crate::dyngrips::at(app, &xf, hover_pos) {
            crate::dyngrips::click(app, g);
        } else if let Some(g) = grip_at(app, &xf, hover_pos) {
            click_grip(app, g, mods.shift);
        } else if let Some(h) = crate::clipgrips::at(app, &xf, hover_pos) {
            crate::clipgrips::click(app, h);
        } else {
            let point = raw_world.unwrap_or(p);
            let result = if content_covers_model(app, point) {
                app.session.idle_click(point, mods.shift)
            } else {
                app.session.idle_click_empty(point, mods.shift)
            };
            if let Err(e) = result {
                app.session.echo(e.to_string());
            }
        }
    }
    // A quick right-click is Enter (the classic CAD default): it enters what was typed, ends the
    // input of a running command, and between commands repeats the last one. Held, it opens the
    // command menu or the shortcut menu (Repeat, Clipboard, …). Shift/Ctrl+right-click opens the
    // object snap menu, and so does a middle click with MBUTTONPAN 0.
    let idle = !app.session.prompting();
    if inside && pressed_secondary {
        app.canvas.snap_menu = mods.shift || mods.ctrl;
    }
    let middle_clicked = inside && !app.session.settings.mbuttonpan && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle));
    crate::context_menu::middle_snap_menu(app, ui, &resp, middle_clicked);
    // Right-click on a grip with options (polyline vertex, line end…) opens the grip menu.
    let mut grip_menu_opened = false;
    if inside && pressed_secondary && idle && !app.canvas.snap_menu {
        app.canvas.grip_menu = grip_at(app, &xf, hover_pos).filter(|g| !grip_options(app, *g).is_empty());
        grip_menu_opened = app.canvas.grip_menu.is_some();
    }
    let enter = crate::context_menu::in_command(app, ui, &resp, inside, pressed_secondary);
    if enter {
        let pointer = app.session.set_screen_pointer(false);
        if right_click_cancels_placing(app) {
            crate::cmdline::escape(app);
        } else {
            // As the Enter key does: what was typed (`rec`, `@10,0`), or Enter when nothing was.
            crate::cmdline::submit(app);
        }
        app.session.set_screen_pointer(pointer);
    }
    crate::dyngrips::menu(app, ui.ctx(), &xf);
    if idle && !app.canvas.snap_menu && app.canvas.grip_menu.is_some() {
        grip_menu(app, ui, &resp, grip_menu_opened);
    } else if (idle && !enter) || app.canvas.snap_menu {
        crate::context_menu::show(app, ui, &resp);
    }

    update_hover(app, ui, inside, hover_pos, raw_world, scale);
    app.session.set_screen_pointer(screen_pointer);

    paint_canvas(CanvasPaint {
        app,
        ui,
        painter: &painter,
        tokens: t,
        full,
        tiles: &tiles,
        rect,
        xf,
        xf_paper,
        view,
        active_vp,
        active_clip,
        inside,
        on_menu,
        hover_pos,
        raw_world,
    });
}

/// Put the cursor at `raw` (world, `None` off the canvas): snaps, ortho and polar, a locked
/// Dynamic Input value and typed grip dimensions applied (`app.canvas.cursor`, `.snap`, `.track`).
fn track_cursor(app: &mut CadApp, raw: Option<Vec2>, xf: &Xf, ctx: &egui::Context, dyn_frame: Option<crate::dyninput::Frame>, shift: bool) {
    if let Some(w) = raw {
        let (mut eff, mut off_run) = effective_point(app, w, xf, ctx, shift);
        // A typed snap (`END`) at TK's "Next point" looks for its point under the pointer, not where
        // the run is: a click that misses there must not find another one on the run.
        if app.session.snap_override().is_some_and(|mode| mode != 0) && app.session.tracking_run(w).is_some() {
            eff = w;
            off_run = None;
            app.canvas.track = None;
        }
        // A locked Dynamic Input value (`40,` or `40<` typed, or a Tab-locked second value) holds the
        // cursor and overrides snaps.
        if let Some(f) = dyn_frame
            && let Some(e) = crate::dyninput::parse(&app.cmd.buffer, &f)
            && crate::dyninput::holds_cursor(&e, app.cmd.second_locked())
        {
            // At TK the lock applies to the point before the run holds it, so the free value
            // follows the pointer.
            eff = crate::dyninput::constrain(&e, &f, off_run.unwrap_or(eff), app.cmd.second_locked());
            // Enter completes the entry from the point the lock holds, as it does without a run: a
            // negative locked distance holds it on the other side of the base from the pointer.
            off_run = off_run.map(|_| eff);
            // At TK the click carries the run along its axis, whatever angle is locked.
            if app.session.snap_override().is_none_or(|mode| mode == 0) {
                eff = on_run(app, eff);
            }
            app.canvas.snap = None;
            app.canvas.track = None;
        }
        // Grip dimensional input: typed lengths and angles hold the grip and override snaps.
        let grip_held = crate::grip_dyn::constrain(app, eff);
        if let Some(q) = grip_held {
            eff = q;
            app.canvas.snap = None;
            app.canvas.track = None;
        }
        app.canvas.cursor = Some(eff);
        app.canvas.off_run = off_run.zip(app.session.tracking_run(w)).map(|(p, (from, _))| (from, eff, p));
        app.session.cursor = eff;
        app.session.cursor_deferred = app.canvas.snap.and_then(|h| h.deferred);
        // Typed or menu snap overrides (END, NON…) and Tab cycling; a locked Dynamic Input value wins.
        if dyn_frame
            .and_then(|f| crate::dyninput::parse(&app.cmd.buffer, &f))
            .is_none_or(|e| !crate::dyninput::holds_cursor(&e, app.cmd.second_locked()))
        {
            override_cursor(app, w, xf);
        }
        // Typed grip dimensions win over snap overrides too.
        if let Some(q) = grip_held {
            app.canvas.cursor = Some(q);
            app.session.cursor = q;
            app.canvas.snap = None;
            app.session.cursor_deferred = None;
        }
    } else {
        app.canvas.cursor = None;
        app.canvas.snap = None;
        app.canvas.grid = None;
        app.session.cursor_deferred = None;
    }
}

/// A left or right button going down or coming up on the drawing area `full` comes after the
/// value of an expression typed at a prompt that the frames are still working out: the value
/// answers its prompt first, so the click goes where it would go had the value been there (to
/// the command's next prompt, or to the drawing when the value ended the command). The wheel and
/// the middle button only move the view and leave the expression running.
fn settle_before_click(app: &mut CadApp, ui: &egui::Ui, full: Rect) {
    let clicks = ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, egui::Event::PointerButton { pos, button: egui::PointerButton::Primary | egui::PointerButton::Secondary, .. } if full.contains(*pos))
        })
    });
    if clicks {
        app.session.lisp_settle_answer();
    }
}

/// Whether the press at `pos` is acted on when the button goes down ([`press_at`]): at any prompt
/// and on the drawing with no command running. Grips (with no command running), ZOOM Realtime and
/// PAN keep their clicks.
fn press_takes(app: &mut CadApp, xf: &Xf, pos: Pos2) -> bool {
    if app.session.realtime_zoom_active() || app.session.realtime_pan_active() {
        return false;
    }
    if app.session.prompting() {
        return true;
    }
    crate::dyngrips::at(app, xf, Some(pos)).is_none() && crate::clipgrips::at(app, xf, Some(pos)).is_none() && grip_at(app, xf, Some(pos)).is_none()
}

/// Whether the running command is VERTEXEDIT at a prompt that offers its `Toggle` option: a
/// Shift+click there enters Toggle and picks the raw vertex under the pointer.
fn vertex_toggle_offered(app: &CadApp) -> bool {
    app.session.active_command_id() == Some("vertexedit") && app.session.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "Toggle"))
}

/// Toggle the unsnapped vertex under the pointer, or submit the normal snapped point.
fn pick_command_point(
    app: &mut CadApp,
    p: Vec2,
    raw: Vec2,
    shift: bool,
    frame: Option<crate::dyninput::Frame>,
    covered: bool,
) -> cadcraft_engine::Result<()> {
    app.session.check_click()?;
    let mut vertex = raw;
    // A locked value on a displacement prompt is a vector, as Enter makes it: the text Enter
    // sends (`#x,y` in the UCS), not the world point the boxes hold, which would carry the UCS
    // origin into the displacement.
    let mut typed = None;
    let mut held = false;
    if let Some(f) = frame.as_ref()
        && let Some(entry) = crate::dyninput::parse(&app.cmd.buffer, f)
    {
        if app.session.current_prompt().is_some_and(|q| q.displacement) {
            typed = crate::dyninput::complete(&entry, f, p, app.session.last_point);
        }
        if crate::dyninput::holds_cursor(&entry, app.cmd.second_locked()) {
            vertex = p;
            held = true;
        }
        // Clicking places the point; a value typed into the Dynamic Input boxes is used up.
        app.cmd.clear_entry();
    }
    if shift && vertex_toggle_offered(app) {
        // Toggle uses the raw pointer, consuming any one-shot NON override.
        app.session.point_mods.retain(|m| !matches!(m, cadcraft_engine::pointmod::Frame::Snap { mode: 0 }));
        app.session.input(Input::Keyword("Toggle".into()))?;
        return if !covered && !held { app.session.input_point_empty(vertex) } else { app.session.input(Input::Point(vertex)) };
    }
    if app.session.running.as_ref().is_some_and(|r| r.machine.picks_raw_vertex())
        && app.session.point_mods.iter().all(|m| matches!(m, cadcraft_engine::pointmod::Frame::Snap { mode: 0 }))
    {
        return if !covered && !held { app.session.input_point_empty(vertex) } else { app.session.input(Input::Point(vertex)) };
    }
    if let Some(text) = typed {
        return app.session.cmdline(&text);
    }
    if app.session.select_mode.is_some() && !select_mode_covered(app, Some(p)) {
        return app.session.input_point_empty(p);
    }
    match app.canvas.snap {
        Some(hit) => app.session.input_snapped(hit),
        None if !covered && !held => app.session.input_point_empty(p),
        None => app.session.input(Input::Point(p)),
    }
}

/// Whether the running command waits on a dialog of its own (QLEADER's Leader Settings, INSERT's
/// Edit Attributes with ATTDIA 1). A script, LISP routine or JSON call gets no such dialog.
pub(crate) fn command_dialog_up(app: &CadApp) -> bool {
    app.session.settings_dialog().is_some() || app.session.attribute_entry().is_some()
}

/// Act on a press at `pos`: at a prompt the point goes in (snapped as the cursor would be there);
/// with no command running it picks the object there or sets a selection window's corner.
/// Returns whether the press opened a selection window.
fn press_at(app: &mut CadApp, xf: &Xf, ctx: &egui::Context, pos: Pos2, mods: egui::Modifiers) -> bool {
    sync_view_pick_filter(app);
    let screen_pointer = app.session.set_screen_pointer(true);
    let opened = press_at_inner(app, xf, ctx, pos, mods);
    app.session.set_screen_pointer(screen_pointer);
    opened
}

fn press_at_inner(app: &mut CadApp, xf: &Xf, ctx: &egui::Context, pos: Pos2, mods: egui::Modifiers) -> bool {
    discard_uncovered_selection(app);
    let had_window = app.session.pending_window.is_some();
    let nested = app.session.suspended.is_some();
    let raw = xf.to_world(pos);
    // A point typed into the Dynamic Input boxes holds the cursor, and a click uses it up; at a
    // scale factor prompt too, which shows one box but reads a typed point the same way.
    let dyn_frame = crate::cmdline::entry_frame(app);
    // A Shift click is placed with the Shift of the press, not of this moment: Shift may have
    // been let go before the button came up, and the point still takes its ortho override.
    track_cursor(app, Some(raw), xf, ctx, dyn_frame, mods.shift);
    let Some(p) = app.canvas.cursor else { return false };
    let covered = content_covers_model(app, raw);
    if app.session.prompting() {
        // Ctrl held while picking the point of a grip edit makes copies (the Copy option).
        if mods.ctrl && app.session.running.as_ref().is_some_and(|r| r.id == "grip") {
            let _ = app.session.input(Input::Keyword("Copy".into()));
        }
        let result = if !covered && app.session.picking_objects() {
            app.session.click_empty(p, mods.shift)
        } else {
            pick_command_point(app, p, raw, mods.shift, dyn_frame, covered)
        };
        if let Err(e) = result {
            app.session.echo(e.to_string());
        }
    } else {
        let result = if covered { app.session.idle_press(raw, mods.shift) } else { app.session.idle_press_empty(raw, mods.shift) };
        if let Err(e) = result {
            app.session.echo(e.to_string());
        }
    }
    // A press that ends a transparent command brings back the window that was open before it.
    let resumed = nested && app.session.suspended.is_none();
    !had_window && !resumed && app.session.pending_window.is_some()
}

/// The selection rectangle to draw from its first corner to the cursor at `c`: that corner, and
/// whether it is a crossing area. An implied window (a click on empty space) crosses when the
/// cursor went leftwards on screen. A `W` or `C` typed at "Select objects" is a window or a
/// crossing whichever way the cursor goes, and `BOX` crosses when the cursor is left of the first
/// corner, as [`cadcraft_engine::select::SelectMode::select_in`] selects. `None` while no
/// rectangle has its first corner.
fn selection_band(session: &cadcraft_engine::Session, c: Vec2) -> Option<(Vec2, bool)> {
    use cadcraft_engine::select::SelectKind;
    if let Some(pw) = session.pending_window {
        return Some((pw.corner, session.window_is_crossing(pw.corner, c)));
    }
    let mode = session.select_mode.as_ref()?;
    let corner = mode.pts.first().copied()?;
    match mode.kind {
        SelectKind::Window => Some((corner, false)),
        SelectKind::Crossing => Some((corner, true)),
        SelectKind::Box => Some((corner, c.x < corner.x)),
        SelectKind::Fence | SelectKind::WPolygon | SelectKind::CPolygon | SelectKind::Group => None,
    }
}

/// Paint the drawing area, its contents, previews, highlights and pointer overlays for one frame.
/// Adopting a completed background build here (layout list or viewport content) refreshes
/// pointer-derived state for the geometry it installs before those overlays are drawn.
fn paint_canvas(frame: CanvasPaint<'_>) {
    let CanvasPaint {
        app,
        ui,
        painter,
        tokens: t,
        full,
        tiles,
        rect,
        xf,
        xf_paper,
        view,
        active_vp,
        active_clip,
        inside,
        on_menu,
        hover_pos,
        raw_world,
    } = frame;
    painter.rect_filled(rect, 0.0, t.canvas);
    let t0 = crate::now_ms();
    let mut views = vec![(xf_paper.world_bounds(), 1.0 / xf_paper.scale)];
    views.extend(tiles.iter().filter(|(r, tile)| !tile.active && r.width() >= 1.0 && r.height() >= 1.0).map(|(r, tile)| {
        let xf = tile_xf(*r, tile);
        (xf.world_bounds(), 1.0 / xf.scale)
    }));
    let coverage_before = app.canvas.vp.coverage_generation();
    ensure_list(app, &xf_paper, &views, ui.ctx());
    // Adopting a completed rebuild during this paint changes the projection the installed list
    // embeds; draw the frame's overlays with that same projection, not the one from before it.
    let live = active_vp.as_ref().and_then(|vp| projection_xf(&xf_paper, vp)).unwrap_or(xf);
    let adopted = interaction_xf(app, live, &xf_paper, active_vp.as_ref());
    let projection_changed = adopted.center != xf.center || adopted.scale != xf.scale || adopted.twist != xf.twist;
    let xf = adopted;
    let scale = xf.scale;
    report_view_projection(app, scale, active_vp.as_ref());
    app.canvas.xf = Some(xf);
    let sheet = app.canvas.list.as_ref().and_then(|l| l.sheet);
    // Around the sheet on a layout tab (Options ▸ Display ▸ Colors...).
    let surround = t.layout_bg;
    let base_bg = match sheet {
        Some(_) => Rgb(t.paper.r(), t.paper.g(), t.paper.b()),
        None => Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b()),
    };
    // Install the active viewport's content before refreshing pointer state so the frame's
    // pointer feedback and overlays follow the coverage just installed. The preview replaces the
    // viewport and layout lists for this frame, so a pending viewport rebuild is not needed while
    // it runs; cancel it instead of leaving capture waiting on work the preview does not use.
    let vp_frame = if app.session.display_only().is_some() {
        app.canvas.vp.cancel_build();
        None
    } else {
        ensure_vp_content(app, &xf_paper, ui.ctx(), base_bg)
    };
    sync_view_pick_filter(app);
    let coverage_changed = app.canvas.vp.coverage_generation() != coverage_before;
    let raw_world =
        if projection_changed || coverage_changed { refresh_pointer_for_installed(app, ui.ctx(), inside, hover_pos, &xf) } else { raw_world };
    let (bg, paper_rect) = match sheet {
        Some(sh) => {
            // Paper space: the surround, the sheet with a shadow, the printable area dashed.
            painter.rect_filled(rect, 0.0, surround);
            let a = xf_paper.to_screen(Vec2::new(0.0, sh.size.y));
            let b = xf_paper.to_screen(Vec2::new(sh.size.x, 0.0));
            let paper = Rect::from_two_pos(a, b);
            painter.rect_filled(paper.translate(vec2(5.0, 5.0)), 0.0, Color32::from_black_alpha(110));
            painter.rect_filled(paper, 0.0, t.paper);
            let pa = Rect::from_two_pos(
                xf_paper.to_screen(Vec2::new(sh.printable.min.x, sh.printable.max.y)),
                xf_paper.to_screen(Vec2::new(sh.printable.max.x, sh.printable.min.y)),
            );
            painter.extend(dashed_rect(painter.clip_rect(), pa, Stroke::new(1.0, Color32::from_gray(150)), 4.0, 4.0));
            (base_bg, Some(paper))
        }
        None => {
            blockedit::wash(app, painter, rect);
            draw_grid(app, painter, &xf);
            (base_bg, None)
        }
    };
    let bg = Background {
        base: bg,
        surround: paper_rect.filter(|_| surround != crate::theme::SHEET_SURROUND).map(|paper| crate::gpu::LayoutSurround { paper, color: surround }),
    };
    let sel = app.session.selection();
    // How the object under the cursor and the selected ones are highlighted (PREVIEWEFFECT,
    // HIGHLIGHT, SELECTIONEFFECT); with HIGHLIGHT off only their grips show.
    let (preview_look, selection_look) = (Look::preview(&app.session.settings), Look::selection(&app.session.settings));
    paint_content_highlights(
        &mut CanvasPaint {
            app,
            ui,
            painter,
            tokens: t,
            full,
            tiles,
            rect,
            xf,
            xf_paper,
            view,
            active_vp: active_vp.clone(),
            active_clip: active_clip.clone(),
            inside,
            on_menu,
            hover_pos,
            raw_world,
        },
        bg,
        &sel,
        preview_look,
        selection_look,
        vp_frame,
    );
    app.canvas.draw_ms = crate::now_ms() - t0;
    let aids = AidSurface::new(&t, paper_rect, compare::paint(app, ui.ctx(), painter, &xf_paper, rect));
    crate::layout_mode::paint(app, painter, &xf);
    blockedit::paint(app, ui.ctx(), painter, &xf_paper, rect);
    refedit::paint(app, ui.ctx(), rect);
    // Constraint bars and dynamic dimensional constraints (model space, or inside a viewport).
    let clip = match &active_vp {
        Some(vp) => Rect::from_two_pos(
            xf_paper.to_screen(Vec2::new(vp.center.x - vp.width / 2.0, vp.center.y + vp.height / 2.0)),
            xf_paper.to_screen(Vec2::new(vp.center.x + vp.width / 2.0, vp.center.y - vp.height / 2.0)),
        )
        .intersect(rect),
        None => rect,
    };
    if sheet.is_none() || active_vp.is_some() {
        let p = painter.with_clip_rect(clip);
        crate::parametric::draw_overlay(app, ui, &p, &xf);
    } else {
        crate::parametric::dismiss_inline(app, ui.ctx());
    }
    if let Some(running) = &app.session.running {
        let painter = painter.with_clip_rect(clip);
        for (point, selected) in running.machine.vertex_markers(&app.session) {
            let screen = xf.to_screen(point);
            if clip.contains(screen) && active_clip.as_ref().is_none_or(|c| c.contains(xf_paper.to_world(screen))) {
                let size = app.session.settings.gripsize as f32 * 2.0;
                let marker = Rect::from_center_size(screen, vec2(size, size));
                painter.rect_filled(marker, 0.0, if selected { t.grip_hot } else { t.grip });
                painter.rect_stroke(marker, 0.0, Stroke::new(1.0, t.text), egui::StrokeKind::Inside);
                if selected {
                    painter.rect_stroke(marker.shrink(2.0), 0.0, Stroke::new(1.0, t.text), egui::StrokeKind::Inside);
                }
            }
        }
    }
    draw_selection_grips(app, painter, &xf, rect, hover_pos, t);
    // Do not retain AREA validation across separate commands. The exact
    // coordinates in the cache key also cover Undo and changed selections.
    if app.session.active_command_id() != Some("area") {
        app.canvas.area_preview_cache.clear();
    }

    // Rubber band preview of the active command.
    // `xf` is the space being edited: paper space, or model space inside the active viewport.
    // While the Array window is open the pointer is over it, so fall back to the last canvas
    // cursor; every other command keeps today's behavior.
    let over_array = app.ui.dialog.as_deref() == Some("array") && app.session.cursor.is_finite();
    let cursor = app.canvas.cursor.or(if over_array { Some(app.session.cursor) } else { None });
    let drag = match (cursor, app.canvas.gpu.is_some()) {
        (Some(c), true) => app.session.drag(c),
        _ => None,
    };
    if let Some((drag, extra)) = drag {
        if let Ok(st) = app.session.state() {
            let serial = app.session.clipboard_source.as_ref().map_or(0, |c| c.serial);
            let transparency = app.session.settings.transparency_display;
            draw_drag_gpu(&mut app.canvas, painter, &xf, &st.doc, &drag, (&app.session.clipboard, serial), bg, transparency);
            let list = rebuilt_preview(&st.doc, extra.iter(), scale);
            draw_list_on_background(painter, &xf, &list, bg, Weights::Off);
        }
    } else if let (Some(c), true) = (cursor, app.session.prompting()) {
        let ents = app.session.preview(c);
        if !ents.is_empty()
            && let Ok(st) = app.session.state()
        {
            // Paint translucent AREA fill below the unchanged rubber-band outline.
            if let Some(mesh) = area_preview_fill(app.session.active_command_id(), &ents, &xf, &mut app.canvas.area_preview_cache) {
                painter.add(Shape::mesh(mesh));
            }
            let list = rebuilt_preview(&st.doc, ents.iter(), scale);
            draw_list_on_background(painter, &xf, &list, bg, Weights::Off);
        }
    }
    // After the reLative option of SCALE, grip SCALE or MOCORO's Scale, the factor prompt marks the
    // distance from the base point that gives a factor of 1.
    if let Some(p) = app.session.current_prompt()
        && let (Some(base), Some(r)) = (p.base, p.factor_unit)
    {
        let clip = painter.clip_rect();
        aids.paint(painter, &t, |p, (_, faint)| {
            p.extend(unit_circle_shapes(&xf, clip, base, r, Stroke::new(1.0, faint)));
        });
    }
    // Pending selection window: an implied one, or a typed W, C or BOX after its first corner.
    // Each is drawn to the point its closing click selects with: an implied window to the pointer
    // itself, a typed one to the cursor as snaps and the other drawing aids hold it.
    let band_to = if app.session.pending_window.is_some() { raw_world } else { app.canvas.cursor };
    if let Some(c) = band_to
        && let Some((corner, crossing)) = selection_band(&app.session, c)
    {
        // What it selects: a drag window is aligned with the screen (turned in the drawing in a twisted
        // view), a typed W, C or BOX is the world box.
        let world = if app.session.pending_window.is_some() {
            app.session.window_corners(corner, c)
        } else {
            [corner, Vec2::new(c.x, corner.y), c, Vec2::new(corner.x, c.y)]
        };
        let corners = world.map(|q| xf.to_screen(q));
        if let Some(fill) = selection_area_fill(&app.session.settings, crossing) {
            painter.add(Shape::convex_polygon(corners.to_vec(), fill, Stroke::NONE));
        }
        let st = Stroke::new(1.0, if crossing { t.crossing_stroke } else { t.window_stroke });
        if crossing {
            painter.extend(dashed_polygon(painter.clip_rect(), &corners, st, 5.0, 3.0));
        } else {
            let mut pts = corners.to_vec();
            pts.push(corners[0]);
            painter.add(Shape::line(pts, st));
        }
    }
    // The Shift+left-drag Zoom Window rubber band.
    if let Some((a, b)) = app.canvas.zoom_window {
        let r = Rect::from_two_pos(xf.to_screen(a), xf.to_screen(b));
        if let Some(fill) = selection_area_fill(&app.session.settings, false) {
            painter.rect_filled(r, 0.0, fill);
        }
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, t.window_stroke), egui::StrokeKind::Middle);
    }
    paint_pointer_overlay(
        &mut CanvasPaint {
            app,
            ui,
            painter,
            tokens: t,
            full,
            tiles,
            rect,
            xf,
            xf_paper,
            view,
            active_vp: active_vp.clone(),
            active_clip: active_clip.clone(),
            inside,
            on_menu,
            hover_pos,
            raw_world,
        },
        aids,
        sheet,
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests;

/// The Block Editor's tint, base point and bar.
mod blockedit;
/// The COMPARE overlay.
mod compare;

/// Background rebuilds of the display list for a new view.
mod images;
mod rebuild;
/// The Edit Reference bar while a reference is edited in place (REFEDIT).
mod refedit;
