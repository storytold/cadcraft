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
use crate::theme::Tokens;

mod area_fill;
mod cursor;
mod cycle;
mod draw;
mod dyn_boxes;
mod grid;
mod grips;
mod list;
mod pick;
mod press;
mod viewport;
mod widgets;

use area_fill::{AreaPreviewCache, area_preview_fill};
use cursor::{crosshair_spot, draw_crosshair, draw_snap_marker, draw_tracking, effective_point, override_cursor};
use cycle::{CycleList, cycle_badge, cycle_click, cycle_list, over_canvas_menu, shift_space_cycle};
use draw::{
    CLIP_MARGIN, dashed_path, dashed_polygon, dashed_rect, draw_drag_gpu, draw_highlight_gpu, draw_list_gpu, list_mesh_key, selection_area_fill,
};
pub(crate) use draw::{Look, draw_highlight, draw_list};
use dyn_boxes::dynamic_input;
pub(crate) use dyn_boxes::length_units;
use grid::draw_grid;
use grips::{click_grip, draw_selection_grips, grip_at, grip_menu, grip_options};
use list::{AnnoOthers, OnlyList, PrimIndex, draw_anno_others, ensure_list, rebuilt_preview};
#[cfg(test)]
use list::{preview_options, prims_of};
use pick::{array_at, edit_text_at, hatch_at, wheel_zoom_points};
#[cfg(test)]
use viewport::viewport_highlight_tolerance;
use viewport::{HoverPart, VpContent, VpHighlight, draw_vp_content, ensure_vp_content};
use widgets::{draw_tiles, draw_ucs_icon, draw_viewcube, tile_rects, tile_xf, viewport_label_menu};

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
    /// The camera of a 3D view (a view direction other than the plan view; it includes the
    /// twist), `None` for the plan view: the XY plane is then seen at an angle.
    pub cam: Option<cadcraft_geom::Camera3D>,
}

/// How far from the view centre an edge-on view's world box reaches each way: far enough to cull
/// nothing a drawing holds.
const EDGE_ON_REACH: f64 = 1e12;

impl Xf {
    /// The transform showing `view` in `rect`.
    pub fn of_view(rect: Rect, view: &cadcraft_engine::View) -> Xf {
        let scale = f64::from(rect.height()) / view.height.max(1e-12);
        let cam = (!view.is_plan()).then(|| view.camera());
        Xf { rect, center: view.center, scale, twist: view.twist, cam }
    }
    /// A world offset from `center` in the screen's frame (y up): turned by the twist, or
    /// projected by the 3D camera.
    fn turn(&self, v: Vec2) -> Vec2 {
        if let Some(cam) = &self.cam {
            return cam.project_xy(v, Vec2::ZERO);
        }
        if self.twist == 0.0 { v } else { v.rotate(self.twist) }
    }
    /// True when the view looks at the XY plane edge-on (a screen point has no point on it).
    pub fn is_edge_on(&self) -> bool {
        self.cam.is_some_and(|c| c.is_edge_on_xy())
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
        if let Some(cam) = &self.cam {
            return cam.xy_unprojection().apply_vec(q);
        }
        if self.twist == 0.0 { q } else { q.rotate(-self.twist) }
    }
    /// The world box holding everything on screen: the box of the rect's four corners on the XY
    /// plane (a parallel projection maps that plane affinely, so the corners bound exactly what
    /// shows, however far a shallow 3D view reaches toward the horizon). A view that sees the plane
    /// edge-on shows a whole strip of it running away from the viewer: nothing is culled then.
    pub fn world_bounds(&self) -> Bounds2 {
        let r = self.rect;
        let corners = [r.left_bottom(), r.right_top(), r.left_top(), r.right_bottom()];
        if self.is_edge_on() {
            let far = Vec2::new(EDGE_ON_REACH, EDGE_ON_REACH);
            return Bounds2::new(self.center - far, self.center + far);
        }
        Bounds2::from_points(corners.map(|p| self.to_world(p)))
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

/// What a display list was built from: drawing uid, revision, tessellation band, hatch level of
/// detail band, lineweight display, document and active viewport view (see [`ensure_list`]).
type ListKey = (u64, u64, i32, i32, bool, bool, usize, u64);

/// Whether two list keys are for the same drawing content (they may differ only in the view).
fn same_content(a: &ListKey, b: &ListKey) -> bool {
    (a.0, a.1, a.4, a.5, a.6, a.7) == (b.0, b.1, b.4, b.5, b.6, b.7)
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
    /// The area `list` was built for (hatch patterns exist only inside it); a view leaving it
    /// rebuilds the list.
    window: Option<Bounds2>,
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
    /// The polar or object snap tracking path(s) the cursor is on.
    pub track: Option<snap::tracking::Track>,
    /// The grid point snap mode holds the cursor on at a point prompt: where the crosshair is
    /// drawn (object snaps, tracking and ortho move the rubber band, not the crosshair).
    pub grid: Option<Vec2>,
    pan_last: Option<Pos2>,
    /// Where a Shift + middle-button orbit started, and the view's camera then.
    orbit_start: Option<(Pos2, cadcraft_geom::Camera3D)>,
    /// Where a left-button drag in realtime 3DORBIT started, and the view's camera then.
    realtime_orbit_start: Option<(Pos2, cadcraft_geom::Camera3D)>,
    /// Where a drag on the navigation cube started, the camera then, and whether it started on
    /// the compass ring.
    pub(crate) viewcube_drag: Option<(Pos2, cadcraft_geom::Camera3D, bool)>,
    /// True when the latest scroll came from a trackpad (or other precise-scrolling device):
    /// scrolling then pans and pinch zooms. A notched mouse wheel clears it so the wheel zooms.
    scroll_pans: bool,
    /// Hot grips (object, grip index): the ones Shift+clicked while idle, then the ones the
    /// running GRIP edit works on (the engine's grip modes take them from there).
    pub hot_grips: Vec<(Handle, usize)>,
    /// Grip dimensional input: the value fields of the grip being stretched.
    pub grip_dyn: crate::grip_dyn::GripDyn,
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
    /// This pass's Esc closed the selection cycling list or a list grip's choices. Both close
    /// before the command line reads the key, so it can't see them open (#3830).
    pub(crate) esc_used: bool,
    /// Zoom to extents once the canvas size is known (after opening a drawing).
    pub zoom_pending: bool,
    pub build_ms: f64,
    pub draw_ms: f64,
    hover_at: Option<Pos2>,
    /// The layers frozen in the active viewport when the object and the cycling badge under the
    /// cursor were last worked out ([`cadcraft_engine::DocState::viewport_frozen`]).
    hover_frozen: Vec<String>,
    /// Constraint glyphs for the parametric overlay (cached per drawing revision).
    pub param: crate::parametric::Cache,
    /// The primary-button press being held, when it was acted on (see [`press`]).
    press: Option<press::Press>,
    /// The right-click that opened the shortcut menu held Shift or Ctrl: it is the object snap
    /// menu ([`crate::context_menu`]).
    pub snap_menu: bool,
    /// The number (in the session's count of commands) of the INSERT the Blocks palette started
    /// and is placing: a quick right-click at its insertion point cancels it
    /// ([`right_click_cancels_placing`]).
    pub palette_insert: Option<u64>,
    /// Tab was pressed over a snap marker: show the next candidate ([`SnapCycle`]).
    pub snap_tab: bool,
    pub snap_cycle: Option<SnapCycle>,
    /// The selection cycling list a click over overlapping objects opened (SELECTIONCYCLING 2).
    cycle: Option<CycleList>,
    /// Selection cycling's badge shows beside the cursor, and where it was last worked out.
    cycle_badge: bool,
    cycle_badge_at: Option<Pos2>,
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
    /// The active MSPACE viewport's contents when they are drawn apart from the layout's list
    /// (see [`VpContent`]): where they are on paper at the viewport's current view, and how many
    /// times they have been built.
    pub fn viewport_content(&self) -> Option<(Bounds2, u64)> {
        self.vp.key.and(self.vp.paper_bounds()).map(|b| (b, self.vp.builds))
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

    /// Whether a rebuild for the current view is still running in the background (the canvas
    /// shows the previous list until it lands).
    pub fn building(&self) -> bool {
        self.job.is_some()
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

    /// Put a finished background build in place, with its GPU vertex data when it has some.
    fn install(&mut self, key: ListKey, window: Option<Bounds2>, built: rebuild::Built) {
        self.list_gen = self.list_gen.wrapping_add(1);
        if let Some(m) = built.mesh {
            if let Ok(mut slot) = self.mesh_slot.lock() {
                *slot = Some(m.data);
            }
            self.mesh_key = Some(list_mesh_key(&key, self.list_gen, m.origin, m.bg, m.lwdisplay));
            self.mesh_origin = m.origin;
            self.mesh_ms = m.ms;
            self.infinite = m.infinite;
        }
        self.list = Some(built.list);
        self.key = key;
        self.window = window;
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
    scroll: egui::Vec2,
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
    let inside = p.hover_pos.is_some_and(|at| nav.rect.contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id()) && nav.response.hovered());
    let on_menu = p.hover_pos.is_some_and(|at| over_canvas_menu(app, at));
    // Zoom, pan and orbit only need the pointer over the drawing area's own layer: the UCS icon,
    // the navigation cube and the view label drawn on it take clicks, but the wheel and the middle
    // button pass through them to the view. A menu or panel on top (another layer) still keeps them.
    let nav_inside = p.hover_pos.is_some_and(|at| nav.rect.contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id()));
    if p.mods.shift != app.session.shift_down || p.mods.ctrl != app.session.ctrl_down {
        ui.ctx().request_repaint();
    }
    app.session.ctrl_down = p.mods.ctrl;
    app.session.shift_down = p.mods.shift;
    ui.input(|i| {
        for event in &i.raw.events {
            if let egui::Event::MouseWheel { unit, .. } = event {
                app.canvas.scroll_pans = cfg!(target_os = "macos") && *unit == egui::MouseWheelUnit::Point;
            }
        }
    });
    handle_scroll_zoom(app, ui, nav, nav_inside);
    handle_button_navigation(app, nav, nav_inside);
    if nav.response.dragged_by(egui::PointerButton::Primary) && app.session.realtime_zoom_active() {
        let _ = app.session.realtime_zoom(f64::from(nav.response.drag_delta().y));
    }
    // PAN (realtime): the drawing follows a left-button drag. Only a drag that started on the
    // current tile pans it: the canvas response covers every tile, and a drag from another one
    // would move this one's view.
    let pressed_here = ui.input(|i| i.pointer.press_origin()).is_some_and(|at| nav.rect.contains(at));
    if pressed_here && nav.response.dragged_by(egui::PointerButton::Primary) && app.session.realtime_pan_active() {
        let d = nav.response.drag_delta();
        let _ = app.session.realtime_pan(f64::from(d.x), f64::from(d.y));
    }
    // 3DORBIT (realtime): a left-button drag turns the view, from the camera the drag started with.
    if app.session.realtime_orbit_active() && !p.middle_down {
        if pressed_here
            && nav.response.dragged_by(egui::PointerButton::Primary)
            && let Some(at) = p.hover_pos
        {
            let cam = nav.xf.cam.unwrap_or_else(|| cadcraft_geom::Camera3D::from_view(cadcraft_geom::PLAN_DIR, nav.xf.twist));
            let (start, cam0) = *app.canvas.realtime_orbit_start.get_or_insert((at, cam));
            let total = at - start;
            orbit_view(app, &cam0.orbit(f64::from(total.x) * ORBIT_DEG_PER_POINT, -f64::from(total.y) * ORBIT_DEG_PER_POINT, true));
        } else {
            app.canvas.realtime_orbit_start = None;
        }
    } else {
        // The mode ended (Escape, Enter) with the button still down: no drag is left to anchor.
        app.canvas.realtime_orbit_start = None;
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
    if inside
        && app.canvas.scroll_pans
        && p.scroll != egui::Vec2::ZERO
        && let Ok(st) = app.session.state_mut()
    {
        let view = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: view.center - nav.xf.screen_delta_to_world(p.scroll), ..view });
    }
    let opts = ui.ctx().options(|o| o.input_options);
    let wheel = ui.input(|i| wheel_zoom_points(&i.raw.events, &opts, nav.rect.height()));
    let pinch = ui.input(|i| crate::animation::zoom_delta(i, &opts, app.shows_animations()));
    // Inside a locked layout viewport the wheel and a pinch zoom nothing: not the viewport (it is
    // locked) and not the sheet around it either. The command line says why, once per gesture.
    let locked = app.session.state().ok().and_then(|st| st.active_viewport()).is_some_and(|(_, v)| v.locked);
    if locked {
        if inside && (wheel != 0.0 || (pinch - 1.0).abs() > 1e-4) {
            let told = crate::tl!("The viewport is locked.");
            if app.session.log.last().map(String::as_str) != Some(told) {
                app.session.echo(told.to_string());
            }
        }
        return;
    }
    if inside
        && !app.canvas.scroll_pans
        && wheel != 0.0
        && let Some(at) = p.hover_pos
    {
        let factor = app.session.wheel_zoom_factor(f64::from(wheel));
        let about = nav.xf.to_world(at);
        let _ = app.session.zoom_about(factor, about);
    }
    if inside
        && (pinch - 1.0).abs() > 1e-4
        && let Some(at) = p.hover_pos
    {
        let _ = app.session.zoom_about(f64::from(pinch), nav.xf.to_world(at));
    }
}

fn handle_button_navigation(app: &mut CadApp, nav: &Navigation<'_>, inside: bool) {
    let p = nav.pointer;
    let middle_pressed = nav.response.ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle));
    let focused = nav.response.ctx.input(|i| i.focused);
    if p.middle_down
        && focused
        && (app.canvas.pan_last.is_some() || (middle_pressed && inside))
        && let Some(at) = p.hover_pos
    {
        if p.mods.shift && !app.session.state().is_ok_and(|st| st.space != cadcraft_doc::Space::Model && st.mspace.is_none()) {
            // Shift + middle button orbits, from the camera the drag started with (the turn
            // follows the whole stroke, so the horizon never drifts).
            let cam = nav.xf.cam.unwrap_or_else(|| cadcraft_geom::Camera3D::from_view(cadcraft_geom::PLAN_DIR, nav.xf.twist));
            let (start, cam0) = *app.canvas.orbit_start.get_or_insert((at, cam));
            let total = at - start;
            orbit_view(app, &cam0.orbit(f64::from(total.x) * ORBIT_DEG_PER_POINT, -f64::from(total.y) * ORBIT_DEG_PER_POINT, true));
        } else {
            app.canvas.orbit_start = None;
            if let Some(last) = app.canvas.pan_last {
                let delta = at - last;
                if let Ok(st) = app.session.state_mut() {
                    let view = st.view();
                    st.set_view_quiet(cadcraft_engine::View { center: view.center - nav.xf.screen_delta_to_world(delta), ..view });
                }
            }
        }
        app.canvas.pan_last = Some(at);
    } else {
        app.canvas.pan_last = None;
        app.canvas.orbit_start = None;
    }
    if p.dbl_middle && inside {
        let _ = app.session.zoom_extents();
    }
}

/// Whether a drag is moving the view: a middle-button pan or orbit, a drag on the navigation cube,
/// or a left-button drag in realtime 3DORBIT. Picking and display list rebuilds wait for its end.
pub(super) fn navigating(app: &CadApp) -> bool {
    let c = &app.canvas;
    c.pan_last.is_some() || c.orbit_start.is_some() || c.viewcube_drag.is_some() || c.realtime_orbit_start.is_some()
}

/// Degrees of orbit per point of a Shift + middle-button drag.
const ORBIT_DEG_PER_POINT: f64 = 0.45;

/// Show the current view from `cam` (its direction and twist), keeping centre and zoom, without
/// a view history entry: one frame of an orbit drag, as a realtime pan moves the view.
pub(crate) fn orbit_view(app: &mut CadApp, cam: &cadcraft_geom::Camera3D) {
    if let Ok(st) = app.session.state_mut() {
        let v = st.view();
        st.set_view_quiet(v.with_camera(cam));
    }
}

/// Whether a click at a point prompt must be refused: the view sees the XY plane edge-on and no
/// object snap gives the point. Tells the user.
fn refuse_edge_on_point(app: &mut CadApp, xf: &Xf) -> bool {
    let refuse = xf.is_edge_on() && app.canvas.snap.is_none();
    if refuse {
        app.session.echo(
            crate::tl!(
                "This view looks at the XY plane edge-on, so a click has no point on it: snap to an object, type the coordinates, or turn the view."
            )
            .to_string(),
        );
    }
    refuse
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

fn paint_content_highlights(frame: &mut CanvasPaint<'_>, bg: Rgb, sel: &[Handle], preview_look: Look, selection_look: Option<Look>) {
    let app = &mut *frame.app;
    let painter = frame.painter;
    let xf_paper = frame.xf_paper;
    let rect = frame.rect;
    let xf = frame.xf;
    let t = frame.tokens;
    let ui = &mut *frame.ui;
    let active_vp = &frame.active_vp;
    let active_clip = &frame.active_clip;
    let scale = frame.xf.scale;
    let (hover, cursor) = (app.canvas.hover, app.canvas.cursor);
    app.canvas.hover_part.update(&app.session, hover, cursor, scale);
    // The active viewport's contents, drawn apart from the layout's list, under its own objects.
    // `masked`: its outline is in the stencil buffer this frame.
    let mut masked = false;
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
        draw_list(&painter.with_clip_rect(clip), &xf, &app.canvas.only.list, bg, app.session.settings.lwdisplay);
    } else {
        if let Some(f) = ensure_vp_content(app, &xf_paper, ui.ctx()) {
            let gpu = app.canvas.gpu.is_some();
            let clipped = painter.with_clip_rect(f.on_screen.intersect(rect));
            draw_vp_content(&mut app.canvas.vp, gpu, &clipped, &f, &xf_paper, bg, app.session.settings.lwdisplay);
            masked = gpu && f.outline.is_some();
        }
        if app.canvas.gpu.is_some() {
            draw_list_gpu(&mut app.canvas, painter, &xf_paper, bg, app.session.settings.lwdisplay);
        } else if let Some(list) = &app.canvas.list {
            draw_list(painter, &xf_paper, list, bg, app.session.settings.lwdisplay);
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
        if let Ok(st) = app.session.state() {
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
                c.vp_hover.update(st, &[h], scale);
                let list = &c.vp_hover.list;
                draw_highlight(&clipped, &xf, list, &(0..list.prims.len()).collect::<Vec<_>>(), t.hover, preview_look);
            }
            if let Some(look) = selection_look
                && !sel.is_empty()
            {
                draw_anno_others(&mut c.anno_others, &app.session, &clipped, &xf, sel, look);
                c.vp_sel.update(st, sel, scale);
                let list = &c.vp_sel.list;
                let all = || (0..list.prims.len()).collect::<Vec<_>>();
                if c.gpu.is_some() {
                    // Shares the GPU highlight layer with the layout's own selection; the high bit
                    // keeps this list's generations apart from the layout list's.
                    let list_id = c.vp_sel.list_gen | 1 << 63;
                    let stencil = if masked { crate::gpu::Stencil::Inside } else { crate::gpu::Stencil::Off };
                    let hl = (&mut c.hl_key, &c.hl_slot, &mut c.hl_origin, &mut c.hl_infinite);
                    draw_highlight_gpu(&clipped, &xf, list, list_id, all, sel, t.selection, look, hl, stencil);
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
        anno_others,
        ..
    } = &mut app.canvas
    {
        if let Some(part) = &hover_part.list {
            draw_hover_part(painter, &xf, part, t.hover, preview_look);
        } else if let Some(h) = *hover
            && !sel.contains(&h)
        {
            draw_highlight(painter, &xf, list, &prim_index.prims(*list_gen, list, &[h]), t.hover, preview_look);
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
                );
                draw_highlight(painter, &xf, list, hl_infinite, t.selection, look);
            } else {
                draw_highlight(painter, &xf, list, &prim_index.prims(*list_gen, list, sel), t.selection, look);
            }
        }
    }
}

fn paint_pointer_overlay(frame: &mut CanvasPaint<'_>, paper_rect: Option<Rect>, surround: Color32, sheet: Option<cadcraft_render::Sheet>) {
    let app = &mut *frame.app;
    let ui = &mut *frame.ui;
    let painter = frame.painter;
    let t = frame.tokens;
    let rect = frame.rect;
    let full = frame.full;
    let tiles = frame.tiles;
    let xf = frame.xf;
    let inside = frame.inside;
    let on_menu = frame.on_menu;
    let hover_pos = frame.hover_pos;
    let view = frame.view;
    // Acquired tracking points and the polar / tracking paths under the cursor.
    if app.canvas.cursor.is_some() {
        draw_tracking(painter, &xf, &app.session.tracking.acquired, app.canvas.track.as_ref(), view.height * 4.0, app.session.input_ucs().rotation());
    }
    if let (Some(hit), Some(_)) = (app.canvas.snap, app.canvas.cursor) {
        draw_snap_marker(painter, xf.to_screen(hit.point), &hit);
    }
    draw_tiles(app, ui, tiles);
    // UCS icon, ViewCube and viewport label.
    // The view area the cube and the icon belong to: the drawing area (or current tile), or on a
    // layout the active viewport as the sheet shows it; a bare layout sheet has no cube.
    let view_area = match (&sheet, &frame.active_vp) {
        (None, _) => Some(rect),
        (Some(_), Some(vp)) => {
            let xp = frame.xf_paper;
            let (c, hw, hh) = (vp.center.xy(), vp.width / 2.0, vp.height / 2.0);
            let r = Rect::from_two_pos(xp.to_screen(c - cadcraft_geom::Vec2::new(hw, hh)), xp.to_screen(c + cadcraft_geom::Vec2::new(hw, hh)))
                .intersect(rect);
            (r.width() >= 1.0 && r.height() >= 1.0).then_some(r)
        }
        (Some(_), None) => None,
    };
    let icon_area = view_area.unwrap_or(rect);
    // What the cube and the label sit on: a layout's paper, or the model background.
    let area_bg = if sheet.is_some() { t.paper } else { t.canvas };
    // A bare layout sheet shows no UCS icon; a layout viewport double-clicked into shows its own.
    if app.session.ucsicon_bits() & 1 != 0 && view_area.is_some() {
        let place = crate::viewcube::IconPlace::of(app, icon_area, xf.twist, xf.cam.as_ref(), |p| xf.to_screen(p));
        draw_ucs_icon(painter, &place, area_bg);
        // Clickable only at the Command prompt: while a command runs, a pick or a snap at the UCS
        // origin (where the icon may sit) reaches the drawing.
        if app.session.running.is_none() && app.session.pending_window.is_none() {
            crate::viewcube::ucs_icon(app, ui, icon_area, &place);
        }
    }
    if app.ui.show_viewcube
        && let Some(area) = view_area
    {
        let cam = xf.cam.unwrap_or_else(|| cadcraft_geom::Camera3D::from_view(cadcraft_geom::PLAN_DIR, xf.twist));
        draw_viewcube(app, ui, area, cam, area_bg);
    }
    // The label (with its view menu) sits in the same view area as the cube: on a layout, in the
    // corner of the active viewport; on a bare sheet, in the drawing area's corner.
    viewport_label_menu(app, ui, view_area.unwrap_or(rect), view_name(&xf), area_bg);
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
        }
    }
    if inside
        && app.session.settings.dynmode
        && let Some(hp) = hover_pos
    {
        // A stretched grip shows its dimensions instead of the pointer boxes; a prompt asking for
        // a distance shows its one field and keeps the prompt and its options.
        let fields = crate::grip_dyn::draw(app, painter);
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

/// The dashed unit circle ([`unit_circle`]) as shapes, its dashes running on unbroken round the
/// whole of it.
fn unit_circle_shapes(xf: &Xf, clip: Rect, base: Vec2, r: f64, stroke: Stroke) -> Vec<Shape> {
    unit_circle(xf, base, r).map_or_else(Vec::new, |arc| dashed_path(clip, &arc.pts, arc.along, stroke, 5.0, 3.0))
}

/// The unit circle is drawn from this radius on screen (points); a larger one is drawn as far as
/// the view shows it.
const UNIT_CIRCLE_MIN_PX: f64 = 2.0;

struct DoubleClickContext<'a> {
    ui_ctx: &'a egui::Context,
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
    let DoubleClickContext { ui_ctx, inside, double, hover, xf, xf_paper, scale, active_viewport, active_clip } = ctx;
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
        if !in_active {
            app.canvas.hot_grips.clear();
            app.session.pending_window = None;
            app.canvas.press = None;
            // Into the viewport under the pointer; off every viewport (the sheet's margin, the grey
            // around it), out of the active one, or nothing at all: no MSPACE that can only fail.
            match app.session.layout_viewport_at(pp) {
                Some(h) => {
                    let _ = app.run("mspace", serde_json::json!({"handle": h.hex()}));
                }
                None if active_viewport.is_some() => {
                    let _ = app.run("pspace", serde_json::json!({}));
                }
                None => {}
            }
            app.session.pending_window = None;
            app.canvas.press = None;
            app.canvas.list = None;
            // This pass stops before the drawing is painted: lay the frame out again instead of
            // showing it, so entering or leaving a viewport never shows an empty (black) frame.
            ui_ctx.request_discard("entered or left a layout viewport");
            return None;
        }
    }
    // Double-click text to edit it, as in AutoCAD: TEXTEDIT with that object already picked.
    if inside
        && double
        && app.session.running.is_none()
        && let Some(hp) = hover
        && edit_text_at(app, xf.to_world(hp))
    {
        return None;
    }

    let mut hatch_dialog = false;
    // Double-click a hatch (no command running) to edit it in the Hatch Edit dialog. The click is
    // used up: it must not also start a grip edit on the hatch's centre grip below.
    if inside
        && double
        && app.session.running.is_none()
        && let Some(hp) = hover
        && let Some(h) = hatch_at(app, xf.to_world(hp), scale)
    {
        app.session.set_selection(vec![h]);
        crate::hatchdlg::open_edit(app);
        hatch_dialog = true;
    }
    // Double-click an array (no command running) to edit it in the live Array window. The click is
    // used up: it must not also start a grip edit on the array's grips below.
    if inside
        && double
        && app.session.running.is_none()
        && let Some(hp) = hover
        && let Some(h) = array_at(app, xf.to_world(hp), scale)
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
    track_cursor(app, raw_world, xf, ui.ctx(), dyn_frame);

    (raw_world, dyn_frame)
}

fn update_hover(app: &mut CadApp, ui: &egui::Ui, inside: bool, hover_pos: Option<Pos2>, raw_world: Option<Vec2>, scale: f64) {
    // The cursor picks objects (pick box, rollover highlight): "Select objects" and single-object
    // prompts, or no command with PICKFIRST on; SELECTIONPREVIEW says in which of those it shows.
    let selecting = app.session.previews_selection();
    // What the cursor is over also depends on the layers frozen in the active viewport, and those
    // can change while the pointer rests (VPLAYER, undo, another viewport made the active one).
    let refrozen = match app.session.state() {
        Ok(st) if st.viewport_frozen() != app.canvas.hover_frozen.as_slice() => {
            app.canvas.hover_frozen = st.viewport_frozen().to_vec();
            true
        }
        _ => false,
    };
    // No rollover picking while the view is dragged: the pointer moves, but nothing is picked
    // until it ends (then the pointer's object is found again).
    if inside && selecting && app.session.pending_window.is_none() && !navigating(app) {
        if (hover_pos != app.canvas.hover_at || refrozen)
            && let (Some(w), Ok(st)) = (raw_world, app.session.state())
        {
            let filter = app.session.settings.previewfilter;
            let ap = app.session.settings.pickbox.max(1.0) * 1.5 / scale;
            app.canvas.hover = cadcraft_engine::select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), w, ap)
                .filter(|h| st.doc.entity(*h).is_none_or(|e| !cadcraft_engine::select::preview_filtered(&st.doc, e, filter)));
            app.canvas.hover_at = hover_pos;
        }
    } else {
        app.canvas.hover = None;
        app.canvas.hover_at = None;
    }
    // An Esc while a shortcut is being recorded is the recorder's.
    if app.canvas.cycle.is_some() && !crate::keys::recording(ui.ctx()) && crate::framework::escape_pressed(ui.ctx()) {
        app.canvas.cycle = None;
        app.canvas.esc_used = true;
    }
    // The open selection cycling list highlights the object of the row under the pointer.
    if let Some(c) = &app.canvas.cycle {
        app.canvas.hover = hover_pos.and_then(|hp| c.row_at(hp));
        app.canvas.hover_at = None;
    }
    shift_space_cycle(app, ui, hover_pos.filter(|_| inside), raw_world);
    if inside && (hover_pos != app.canvas.cycle_badge_at || refrozen) {
        app.canvas.cycle_badge = raw_world.is_some_and(|w| app.session.cycling_badge(w));
        app.canvas.cycle_badge_at = hover_pos;
    } else if !inside {
        app.canvas.cycle_badge = false;
        app.canvas.cycle_badge_at = None;
    }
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
/// the button comes up; after a click the window waits for the next press. A press on a grip
/// (idle) clicks the grip when the button comes up near it, however long it was held (#2813).
/// Presses while ZOOM Realtime runs are left to the clicks in [`show`]. Returns whether a press
/// handled here was released this frame (its click must not count again).
fn handle_presses(app: &mut CadApp, ui: &egui::Ui, context: &PressContext) -> bool {
    let PressContext { rect, xf, inside, middle_down, mods, grip_clicks, layout_mode } = *context;
    let (steps, now, primary_down) = ui.input(|i| (press::steps(&i.events), i.time, i.pointer.primary_down()));
    let mut click_used = false;
    for step in steps {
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
                // Selection cycling: the press picks a row of the open list, or opens the list over
                // overlapping objects (#1149). Its release must not count again.
                if cycle_click(app, &xf, Some(pos), Some(xf.to_world(pos)), m.shift) {
                    app.canvas.press = Some(press::Press::new(pos, false));
                    continue;
                }
                if press_takes(app, &xf, pos) {
                    let opened = press_at(app, &xf, ui.ctx(), pos, m);
                    app.canvas.press = Some(press::Press::new(pos, opened));
                } else if !app.session.realtime_zoom_active() && !app.session.realtime_pan_active() && !app.session.realtime_orbit_active() {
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
                let Some(mut p) = app.canvas.press.take() else { continue };
                click_used = true;
                if p.is_on_grip() {
                    if grip_clicks && let Some((at, m)) = p.grip_click(pos) {
                        if let Some(g) = crate::dyngrips::at(app, &xf, Some(at)) {
                            crate::dyngrips::click(app, g);
                        } else if let Some(g) = grip_at(app, &xf, Some(at)) {
                            click_grip(app, g, m.shift);
                        }
                    }
                    continue;
                }
                // PICKDRAG off: a window takes two clicks, a drag doesn't close it (#1032).
                if app.session.settings.pickdrag && p.released_as_drag(pos, now) && p.opened_window && app.session.pending_window.is_some() {
                    let end = xf.to_world(pos);
                    let done = if app.session.prompting() { app.session.input(Input::Point(end)) } else { app.session.idle_click(end, mods.shift) };
                    if let Err(e) = done {
                        app.session.echo(e.to_string());
                    }
                }
            }
        }
    }
    if !primary_down {
        // The button came up where we didn't see it (outside the window, say).
        app.canvas.press = None;
    }
    click_used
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
    let full = ui.available_rect_before_wrap();
    // Tiled model viewports (VPORTS): the current tile is the drawing area below; `draw_tiles`
    // draws the others.
    let tiles = tile_rects(app, full);
    let rect = tiles.iter().find(|(_, tile)| tile.active).map_or(full, |(r, _)| *r);
    let resp = ui.interact(full, crate::framework::drawing_id(), Sense::click_and_drag());
    focus_on_press(&resp);
    settle_before_click(app, ui, full);
    let painter = ui.painter_at(rect);
    app.canvas.rect = Some(rect);
    app.session.viewport_px = (f64::from(rect.width()).max(1.0), f64::from(rect.height()).max(1.0));
    if app.canvas.zoom_pending {
        app.canvas.zoom_pending = false;
        let _ = app.session.zoom_extents();
    }
    let Ok(st) = app.session.state() else { return };
    let view = st.view();
    let xf = Xf::of_view(rect, &view);
    app.canvas.xf = Some(xf);

    // ---------- input ----------
    let pointer = ui.input(|i| PointerInput {
        hover_pos: i.pointer.hover_pos(),
        scroll: i.smooth_scroll_delta,
        mods: i.modifiers,
        middle_down: i.pointer.middle_down(),
        pressed_primary: i.pointer.primary_clicked(),
        pressed_secondary: i.pointer.secondary_clicked(),
        dbl_middle: i.pointer.button_double_clicked(egui::PointerButton::Middle),
        dbl_primary: i.pointer.button_double_clicked(egui::PointerButton::Primary),
    });
    let navigation = Navigation { rect, tiles: &tiles, response: &resp, xf, pointer };
    let Some((inside, on_menu)) = navigate_canvas(app, ui, &navigation) else { return };
    let PointerInput { hover_pos, mods, middle_down, pressed_primary, pressed_secondary, dbl_primary, .. } = pointer;
    // Re-read the view after navigation.
    let view = app.session.state().map(|s| s.view()).unwrap_or(view);
    let xf = Xf::of_view(rect, &view);
    let scale = xf.scale;
    app.canvas.xf = Some(xf);
    // The paper (display) transform; equal to `xf` except inside an MSPACE viewport.
    let (xf_paper, active_vp) = match app.session.state() {
        Ok(st) => {
            let pv = st.paper_view();
            // Paper space is never twisted.
            let xp = Xf { rect, center: pv.center, scale: f64::from(rect.height()) / pv.height.max(1e-12), twist: 0.0, cam: None };
            (if st.mspace.is_some() { xp } else { xf }, st.active_viewport().map(|(_, v)| v))
        }
        Err(_) => (xf, None),
    };
    // A clipped active viewport's outline (picks and its heavy border follow it).
    let active_clip = app.session.state().ok().and_then(|st| st.active_viewport().and_then(|(h, v)| cadcraft_render::viewport_clip(&st.doc, h, &v)));
    // Layout mode takes a double-click on a rectangle (it opens the layout) before text or hatch editing could.
    let layout_on = app.canvas.layout.active(&app.session);
    let Some(hatch_dialog) = handle_double_click(
        app,
        DoubleClickContext {
            ui_ctx: ui.ctx(),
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
    let idle_double = dbl_primary && app.session.running.is_none();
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
            let result = pick_command_point(app, &xf, p, raw_world.unwrap_or(p), mods.shift, dyn_frame);
            if let Err(e) = result {
                app.session.echo(e.to_string());
            }
        } else if let Some(g) = crate::dyngrips::at(app, &xf, hover_pos) {
            crate::dyngrips::click(app, g);
        } else if let Some(g) = grip_at(app, &xf, hover_pos) {
            click_grip(app, g, mods.shift);
        } else if let Err(e) = app.session.idle_click(raw_world.unwrap_or(p), mods.shift) {
            app.session.echo(e.to_string());
        }
    }
    // A quick right-click is Enter (the classic CAD default): it enters what was typed, ends the
    // input of a running command, and between commands repeats the last one. Held, it opens the
    // command menu or the shortcut menu (Repeat, Clipboard, …). Shift/Ctrl+right-click opens the
    // object snap menu.
    let idle = !app.session.prompting();
    if inside && pressed_secondary {
        app.canvas.snap_menu = mods.shift || mods.ctrl;
    }
    // Right-click on a grip with options (polyline vertex, line end…) opens the grip menu.
    if inside && pressed_secondary && idle && !app.canvas.snap_menu {
        app.canvas.grip_menu = grip_at(app, &xf, hover_pos).filter(|g| !grip_options(app, *g).is_empty());
    }
    let enter = crate::context_menu::in_command(app, ui, inside, pressed_secondary);
    if enter {
        if right_click_cancels_placing(app) {
            crate::cmdline::escape(app);
        } else {
            // As the Enter key does: what was typed (`rec`, `@10,0`), or Enter when nothing was.
            crate::cmdline::submit(app);
        }
    }
    crate::dyngrips::menu(app, ui.ctx(), &xf);
    if idle && !app.canvas.snap_menu && app.canvas.grip_menu.is_some() {
        grip_menu(app, &resp);
    } else if (idle && !enter) || app.canvas.snap_menu {
        crate::context_menu::show(app, &resp);
    }

    update_hover(app, ui, inside, hover_pos, raw_world, scale);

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
fn track_cursor(app: &mut CadApp, raw: Option<Vec2>, xf: &Xf, ctx: &egui::Context, dyn_frame: Option<crate::dyninput::Frame>) {
    if let Some(w) = raw {
        let mut eff = effective_point(app, w, xf, ctx);
        // A locked Dynamic Input value (`40,` or `40<` typed, or a Tab-locked second value) holds the
        // cursor and overrides snaps.
        if let Some(f) = dyn_frame
            && let Some(e) = crate::dyninput::parse(&app.cmd.buffer, &f)
            && crate::dyninput::holds_cursor(&e, app.cmd.second_locked())
        {
            eff = crate::dyninput::constrain(&e, &f, eff, app.cmd.second_locked());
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
    if app.session.realtime_zoom_active() || app.session.realtime_pan_active() || app.session.realtime_orbit_active() {
        return false;
    }
    if app.session.prompting() {
        return true;
    }
    crate::dyngrips::at(app, xf, Some(pos)).is_none() && grip_at(app, xf, Some(pos)).is_none()
}

/// Toggle the unsnapped vertex under the pointer, or submit the normal snapped point.
fn pick_command_point(app: &mut CadApp, xf: &Xf, p: Vec2, raw: Vec2, shift: bool, frame: Option<crate::dyninput::Frame>) -> cadcraft_engine::Result<()> {
    let second_locked = app.cmd.second_locked();
    // Whether anything is typed, whether it is a point typed in full (both values locked: a point
    // even where a click has none, as in an edge-on view), and whether it holds the cursor.
    let (had_entry, typed, holds) = frame.and_then(|f| crate::dyninput::parse(&app.cmd.buffer, &f)).map_or((false, false, false), |e| {
        (true, e.first_locked().is_some() && second_locked && e.second_value().is_some(), crate::dyninput::holds_cursor(&e, second_locked))
    });
    let refused = !typed && refuse_edge_on_point(app, xf);
    let vertex = if holds { p } else { raw };
    // A refused click keeps what was typed.
    if had_entry && !refused {
        app.cmd.clear_entry();
    }
    if refused {
        return Ok(());
    }
    if shift
        && app.session.active_command_id() == Some("vertexedit")
        && app.session.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "Toggle"))
    {
        // Toggle uses the raw pointer, consuming any one-shot NON override.
        app.session.point_mods.retain(|m| !matches!(m, cadcraft_engine::pointmod::Frame::Snap { mode: 0 }));
        app.session.input(Input::Keyword("Toggle".into()))?;
        return app.session.input(Input::Point(vertex));
    }
    if app.session.running.as_ref().is_some_and(|r| r.machine.picks_raw_vertex())
        && app.session.point_mods.iter().all(|m| matches!(m, cadcraft_engine::pointmod::Frame::Snap { mode: 0 }))
    {
        return app.session.input(Input::Point(vertex));
    }
    match app.canvas.snap {
        Some(hit) => app.session.input_snapped(hit),
        None => app.session.input(Input::Point(p)),
    }
}

/// Act on a press at `pos`: at a prompt the point goes in (snapped as the cursor would be there);
/// with no command running it picks the object there or sets a selection window's corner.
/// Returns whether the press opened a selection window.
fn press_at(app: &mut CadApp, xf: &Xf, ctx: &egui::Context, pos: Pos2, mods: egui::Modifiers) -> bool {
    let had_window = app.session.pending_window.is_some();
    let raw = xf.to_world(pos);
    // A point typed into the Dynamic Input boxes holds the cursor, and a click uses it up; at a
    // scale factor prompt too, which shows one box but reads a typed point the same way.
    let dyn_frame = crate::cmdline::entry_frame(app);
    track_cursor(app, Some(raw), xf, ctx, dyn_frame);
    let Some(p) = app.canvas.cursor else { return false };
    if app.session.prompting() {
        // Ctrl held while picking the point of a grip edit makes copies (the Copy option).
        if mods.ctrl && app.session.running.as_ref().is_some_and(|r| r.id == "grip") {
            let _ = app.session.input(Input::Keyword("Copy".into()));
        }
        let result = pick_command_point(app, xf, p, raw, mods.shift, dyn_frame);
        if let Err(e) = result {
            app.session.echo(e.to_string());
        }
    } else if let Err(e) = app.session.idle_click(raw, mods.shift) {
        app.session.echo(e.to_string());
    }
    !had_window && app.session.pending_window.is_some()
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
    let scale = xf.scale;
    painter.rect_filled(rect, 0.0, t.canvas);
    let t0 = crate::now_ms();
    let mut views = vec![(xf_paper.world_bounds(), 1.0 / xf_paper.scale)];
    views.extend(tiles.iter().filter(|(r, tile)| !tile.active && r.width() >= 1.0 && r.height() >= 1.0).map(|(r, tile)| {
        let xf = tile_xf(*r, tile);
        (xf.world_bounds(), 1.0 / xf.scale)
    }));
    ensure_list(app, &xf_paper, &views, ui.ctx());
    let sheet = app.canvas.list.as_ref().and_then(|l| l.sheet);
    let surround = Color32::from_rgb(0x50, 0x57, 0x63);
    let (bg, paper_rect) = match sheet {
        Some(sh) => {
            // Paper space: grey surround, the sheet with a shadow, the printable area dashed.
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
            (Rgb(t.paper.r(), t.paper.g(), t.paper.b()), Some(paper))
        }
        None => {
            blockedit::wash(app, painter, rect);
            draw_grid(app, painter, &xf);
            (Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b()), None)
        }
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
    );
    app.canvas.draw_ms = crate::now_ms() - t0;
    compare::paint(app, ui.ctx(), painter, &xf_paper, rect);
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
            draw_list(painter, &xf, &list, bg, false);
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
            draw_list(painter, &xf, &list, bg, false);
        }
    }
    // After the reLative option of SCALE, grip SCALE or MOCORO's Scale, the factor prompt marks the
    // distance from the base point that gives a factor of 1.
    if let Some(p) = app.session.current_prompt()
        && let (Some(base), Some(r)) = (p.base, p.factor_unit)
    {
        painter.extend(unit_circle_shapes(&xf, painter.clip_rect(), base, r, Stroke::new(1.0, t.text_faint)));
    }
    // Pending selection window: an implied one, or a typed W, C or BOX after its first corner.
    // Each is drawn to the point its closing click selects with: an implied window to the pointer
    // itself, a typed one to the cursor as snaps and the other drawing aids hold it.
    let band_to = if app.session.pending_window.is_some() { raw_world } else { app.canvas.cursor };
    if let Some(c) = band_to
        && let Some((corner, crossing)) = selection_band(&app.session, c)
    {
        // The world box it selects (turned in a twisted view).
        let corners = [corner, Vec2::new(c.x, corner.y), c, Vec2::new(corner.x, c.y)].map(|q| xf.to_screen(q));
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
        paper_rect,
        surround,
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

/// The name of the view `xf` shows, for the viewport label: Top for a plan view (any twist).
fn view_name(xf: &Xf) -> &'static str {
    xf.cam.map_or("Top", |c| c.view_name())
}
