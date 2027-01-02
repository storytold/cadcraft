use std::collections::HashSet;
use std::sync::Arc;

use super::draw::{Background, draw_list_on_background};
use super::{Bounds2, CadApp, DisplayList, Handle, Kind, Mat3, Rect, Rgb, Vec2, Weights, Xf, rebuild};

/// The active MSPACE viewport when its contents are drawn apart from the layout's list (see
/// [`VpContent`]), with its clip outline when it is clipped. A clipped viewport is clipped with
/// the GPU's stencil buffer (`stencil`); without one its contents stay in the list.
pub(super) fn split_viewport(
    st: &cadcraft_engine::DocState,
    stencil: bool,
) -> Option<(Handle, cadcraft_doc::Viewport, Option<cadcraft_render::clip::PolyClip>)> {
    let (h, vp) = st.active_viewport()?;
    let clip = cadcraft_render::viewport_clip(&st.doc, h, &vp);
    (clip.is_none() || stencil).then_some((h, vp, clip))
}

/// The [`Xf`] drawing a viewport's model space as `vp` projects it onto the sheet, at the paper
/// transform `xf_paper`. `None` when the projection isn't usable.
pub(super) fn projection_xf(xf_paper: &Xf, vp: &cadcraft_doc::Viewport) -> Option<Xf> {
    let scale = xf_paper.scale * vp.height / vp.view_height;
    let center = vp.paper_to_model(xf_paper.center);
    let twist = vp.view_twist();
    (scale.is_finite() && scale > 0.0 && center.is_finite()).then_some(Xf { rect: xf_paper.rect, center, scale, twist })
}

/// Whether the active viewport's model point `raw` lies inside the geometry the canvas actually
/// draws for it. When the active viewport's contents are drawn apart from the layout list, the
/// installed list only has geometry inside the area it was built for; a newly exposed area is
/// still blank until its rebuild lands, so a pick there must not reach live drawing geometry.
pub(crate) fn content_covers_model(app: &CadApp, raw: Vec2) -> bool {
    let Some((_, vp)) = installed_split_viewport(app) else { return true };
    app.canvas.vp.covers(&vp, vp.model_to_paper(raw))
}

/// Whether the active viewport's installed content covers `raw`, treating a point off screen as
/// covered: only a part of the viewport visible on the canvas with no installed geometry yet is
/// uncovered. A typed coordinate or saved selection corner off screen is not a blank visible
/// area and must not be rejected by coverage.
pub(super) fn content_covers_visible_model(app: &CadApp, raw: Vec2) -> bool {
    let Some((st, vp)) = installed_split_viewport(app) else { return true };
    if !model_point_on_screen(app, st, &vp, raw) {
        return true;
    }
    app.canvas.vp.covers(&vp, vp.model_to_paper(raw))
}

/// The active split viewport whose content is installed. A viewport or document switch can
/// precede the next paint; the old list's coverage does not apply to the new viewport.
pub(super) fn installed_split_viewport(app: &CadApp) -> Option<(&cadcraft_engine::DocState, cadcraft_doc::Viewport)> {
    let st = app.session.state().ok()?;
    let key = app.canvas.vp.key?;
    if key.0 != st.uid || st.mspace != Some(key.2) {
        return None;
    }
    let (_, vp, _) = split_viewport(st, stencil_clip(app))?;
    Some((st, vp))
}

/// Whether `raw` maps inside the canvas rectangle and inside the viewport's paper rectangle at
/// the stored view. A clipped viewport keeps its boundary's extents in that rectangle. Uses the
/// stored view rather than the last painted transform so controls and pointer passes agree
/// between frames.
fn model_point_on_screen(app: &CadApp, st: &cadcraft_engine::DocState, vp: &cadcraft_doc::Viewport, raw: Vec2) -> bool {
    let Some(rect) = app.canvas.rect else { return false };
    let view = st.view();
    let scale = f64::from(rect.height()) / view.height.max(1e-12);
    if !scale.is_finite() || scale <= 0.0 {
        return false;
    }
    let xf = Xf { rect, center: view.center, scale, twist: view.twist };
    let screen = xf.to_screen(raw);
    if !screen.is_finite() || !rect.contains(screen) {
        return false;
    }
    let p = vp.model_to_paper(raw);
    (p.x - vp.center.x).abs() <= vp.width / 2.0 && (p.y - vp.center.y).abs() <= vp.height / 2.0
}

/// Whether the canvas can clip a viewport to any outline (a GPU with a stencil buffer).
pub(super) fn stencil_clip(app: &CadApp) -> bool {
    app.canvas.gpu.is_some_and(|g| g.stencil.is_some())
}

/// How long the view inside the active viewport stays still before a zoomed [`VpContent`] is
/// rebuilt at the exact view (dash lengths and curve detail follow the viewport's scale).
const VP_SETTLE_MS: f64 = 150.0;
/// Relative scale change treated as a zoom by both rebuilding and capture geometry checks.
const VP_ZOOM_EPS: f64 = 1e-9;

/// The drawing content a viewport content list was built from: drawing uid and revision,
/// viewport, tessellation band, lineweight and transparency display, the font generation and
/// whether a command shows other layers than the stored drawing (LAY WALK). The drawing's Arc
/// pointer is not part of the key: view-only navigation can copy a shared drawing while keeping
/// the same content and revision.
pub(super) type ContentKey = (u64, u64, Handle, i32, bool, bool, u64, bool);

/// Whether two content keys describe the same drawing, viewport, display options, font set and
/// shown drawing, differing only in the tessellation band.
fn same_content_except_band(a: ContentKey, b: ContentKey) -> bool {
    (a.0, a.1, a.2, a.4, a.5, a.6, a.7) == (b.0, b.1, b.2, b.4, b.5, b.6, b.7)
}

/// The exact request a background viewport build is for: content, view, twist and paper area.
#[derive(Clone, Copy, PartialEq, Eq)]
struct JobKey {
    content: ContentKey,
    view: (u64, u64, u64),
    twist: u64,
    area: (u64, u64, u64, u64),
}

/// The key of a viewport content build for `content` at `view`, `twist` and `area`.
fn job_key(content: ContentKey, view: (Vec2, f64), twist: f64, area: Bounds2) -> JobKey {
    JobKey {
        content,
        view: (view.0.x.to_bits(), view.0.y.to_bits(), view.1.to_bits()),
        twist: twist.to_bits(),
        area: (area.min.x.to_bits(), area.min.y.to_bits(), area.max.x.to_bits(), area.max.y.to_bits()),
    }
}

impl JobKey {
    fn built_view(&self) -> (Vec2, f64) {
        (Vec2::new(f64::from_bits(self.view.0), f64::from_bits(self.view.1)), f64::from_bits(self.view.2))
    }

    fn built_twist(&self) -> f64 {
        f64::from_bits(self.twist)
    }

    fn built_area(&self) -> Bounds2 {
        Bounds2::new(
            Vec2::new(f64::from_bits(self.area.0), f64::from_bits(self.area.1)),
            Vec2::new(f64::from_bits(self.area.2), f64::from_bits(self.area.3)),
        )
    }
}

/// Whether a background build is for the current drawing content and twist, and its built area
/// still covers the viewport at `vp`'s current view.
fn job_serves(job_key: JobKey, key: ContentKey, twist: f64, vp: &cadcraft_doc::Viewport, rect: Bounds2) -> bool {
    if !same_content_except_band(job_key.content, key) || job_key.built_twist() != twist {
        return false;
    }
    vp_motion(vp, job_key.built_view()).is_some_and(|(k, b)| {
        let visible = Bounds2::new((rect.min - b) / k, (rect.max - b) / k);
        job_key.built_area().contains_box(&visible)
    })
}

/// Whether the installed list is already for `key` and `twist`, at the viewport's current scale,
/// and covers its view: a background build would replace it with the same geometry.
fn installed_serves(c: &VpContent, vp: &cadcraft_doc::Viewport, rect: Bounds2, key: ContentKey, twist: f64) -> bool {
    if c.key != Some(key) || c.twist != twist {
        return false;
    }
    vp_motion(vp, c.view).is_some_and(|(k, b)| {
        let visible = Bounds2::new((rect.min - b) / k, (rect.max - b) / k);
        (k - 1.0).abs() <= VP_ZOOM_EPS && c.area.contains_box(&visible)
    })
}

/// Model space seen through the active MSPACE viewport, drawn apart from the layout's list. It is
/// built for an area around the viewport at one view and drawn clipped to the viewport, moved
/// and scaled to the current view, so panning and zooming inside the viewport redraw without
/// rebuilding anything. It is rebuilt when the drawing changes, when the zoom has moved 2x from
/// the view it was built for, when the view leaves the area, and once a zoom comes to rest.
#[derive(Default)]
pub(super) struct VpContent {
    list: DisplayList,
    /// Top-level entity handles whose geometry the installed list draws (clipped to its build
    /// area): screen-derived picks may hit only these.
    drawn: Arc<HashSet<Handle>>,
    /// What the list was built from (see [`ContentKey`]).
    pub(super) key: Option<ContentKey>,
    /// The viewport's view (centre, height) the list was built for, and the paper area it covers.
    view: (Vec2, f64),
    /// The view twist it was built for: [`vp_motion`] moves and scales a list, it can't turn it.
    twist: f64,
    area: Bounds2,
    /// A background rebuild for a new view of the same drawing content.
    job: Option<rebuild::Job<JobKey>>,
    /// The installed list differs geometrically from the current view, or a pending background
    /// rebuild will change geometry when it lands: the viewport scale changed (scale-dependent
    /// annotative objects draw differently), the twist changed, or the built area no longer
    /// covers the viewport. Recomputed from the installed list and current view every frame,
    /// including the zoom-settle interval before a rebuild job is queued.
    geometry_stale: bool,
    /// The view on the previous frame and when it last changed (ms).
    last_view: (Vec2, f64),
    moved_at: f64,
    /// Scale and offset drawing the list at the viewport's current view (see [`vp_motion`]).
    motion: Option<(f64, Vec2)>,
    /// Bumped on each rebuild.
    pub(super) builds: u64,
    /// Bumped whenever the installed coverage may change (a build installed, invalidated or
    /// dropped), so pointer-derived caches keyed on coverage see the change.
    coverage_gen: u64,
    pub(super) mesh_key: Option<u64>,
    mesh_slot: crate::gpu::MeshSlot,
    pub(super) mesh_origin: Vec2,
    /// A clipped viewport's outline on the GPU (see [`draw_vp_mask`]).
    mask_key: Option<u64>,
    mask_slot: crate::gpu::MeshSlot,
    mask_origin: Vec2,
}

/// What polling a background viewport build found.
struct Polled {
    /// A background build that serves the current view is still running.
    pending: bool,
    /// Time of a list build that was just installed.
    build_ms: Option<f64>,
}

impl VpContent {
    /// Forget what was drawn, cancel a pending build and free GPU resources.
    pub(super) fn clear(&mut self) {
        if self.key.is_none()
            && self.job.is_none()
            && !self.geometry_stale
            && self.list.prims.is_empty()
            && self.drawn.is_empty()
            && self.mesh_key.is_none()
            && self.mask_key.is_none()
        {
            return;
        }
        self.key = None;
        self.job = None;
        self.geometry_stale = false;
        self.list = DisplayList::default();
        self.drawn = Arc::new(HashSet::new());
        self.motion = None;
        self.coverage_gen = self.coverage_gen.wrapping_add(1);
        (self.mesh_key, self.mask_key) = (None, None);
        for slot in [&self.mesh_slot, &self.mask_slot] {
            if let Ok(mut slot) = slot.lock() {
                *slot = None;
            }
        }
    }
    /// Where the contents are on paper at the viewport's current view.
    pub(super) fn paper_bounds(&self) -> Option<Bounds2> {
        let (k, b) = self.motion?;
        (!self.list.bounds.is_empty()).then(|| Bounds2::new(self.list.bounds.min * k + b, self.list.bounds.max * k + b))
    }

    /// Whether a background rebuild of the viewport's contents is in flight.
    pub(super) fn building(&self) -> bool {
        self.job.is_some()
    }

    /// Whether the installed viewport geometry differs from the current view or a pending
    /// background rebuild will change it when it lands, including a zoom-settle interval before
    /// the rebuild job is queued.
    pub(super) fn geometry_pending(&self) -> bool {
        self.geometry_stale
    }

    /// Counter bumped whenever the installed viewport coverage may change.
    pub(super) fn coverage_generation(&self) -> u64 {
        self.coverage_gen
    }

    /// The installed geometry restriction for screen-derived picks: the handles the list drew
    /// plus its blank MTEXT pick targets, and the built area mapped into drawing coordinates.
    /// `None` when no installed coverage restricts picking (the key is absent, so every point is
    /// covered), and an empty handle set when the view twist no longer matches what was built.
    pub(super) fn pick_filter(&self, vp: &cadcraft_doc::Viewport) -> Option<Arc<cadcraft_engine::ViewPickFilter>> {
        self.key?;
        let no_handles = || Arc::new(cadcraft_engine::ViewPickFilter { handles: Arc::new(HashSet::new()), coverage: None });
        if self.twist != vp.view_twist() {
            return Some(no_handles());
        }
        let Some((k, b)) = vp_motion(vp, self.view) else { return Some(no_handles()) };
        let coverage = self.area.corners().map(|p| vp.paper_to_model(p * k + b));
        if !coverage.iter().all(|p| p.is_finite()) {
            return Some(no_handles());
        }
        Some(Arc::new(cadcraft_engine::ViewPickFilter { handles: self.drawn.clone(), coverage: Some(coverage) }))
    }

    /// Drop the list key and cancel any background build for it, forcing a synchronous rebuild.
    pub(super) fn invalidate(&mut self) {
        if self.key.take().is_some() {
            self.coverage_gen = self.coverage_gen.wrapping_add(1);
        }
        self.job = None;
        self.geometry_stale = false;
    }

    /// Cancel any background rebuild while another view (a display-only preview) draws the frame.
    pub(super) fn cancel_build(&mut self) {
        self.job = None;
        self.geometry_stale = false;
    }

    /// Whether the installed list has geometry at sheet point `paper` for `vp`'s current view:
    /// the point maps inside the area the list was built for, at the same twist. False in a part
    /// of a newly exposed view the list omitted until its rebuild lands.
    fn covers(&self, vp: &cadcraft_doc::Viewport, paper: Vec2) -> bool {
        if self.key.is_none() {
            return true;
        }
        if self.twist != vp.view_twist() {
            return false;
        }
        vp_motion(vp, self.view).is_some_and(|(k, b)| {
            let built = (paper - b) / k;
            built.is_finite() && self.area.contains(built)
        })
    }

    /// Install a finished viewport content build, keeping its GPU vertex data when it has some;
    /// returns how long its list build took. The mesh key records the background the worker
    /// actually coloured it for, so a background change makes the draw path rebuild it.
    fn install_build(&mut self, key: ContentKey, view: (Vec2, f64), twist: f64, area: Bounds2, built: rebuild::Built) -> f64 {
        let drawn = built.list.prims.iter().map(|p| p.handle).chain(built.pick_handles.iter().copied()).collect();
        self.list = built.list;
        self.drawn = Arc::new(drawn);
        self.key = Some(key);
        self.view = view;
        self.twist = twist;
        self.area = area;
        self.geometry_stale = false;
        self.builds = self.builds.wrapping_add(1);
        self.coverage_gen = self.coverage_gen.wrapping_add(1);
        if let Some(m) = built.mesh {
            if let Ok(mut slot) = self.mesh_slot.lock() {
                *slot = Some(m.data);
            }
            self.mesh_key = Some(vp_mesh_key(self.builds, m.origin, m.bg, m.weights));
            self.mesh_origin = m.origin;
        }
        built.build_ms
    }

    /// Poll a background viewport build: install a finished build for the same content and twist
    /// whose area still covers the current view, keep waiting while such a build runs and the
    /// installed list still needs replacing, or discard it once the drawing content or twist
    /// changed, its area no longer covers the viewport, or the installed list already serves the
    /// view. A worker that died is reported and the list key dropped so the caller rebuilds it
    /// synchronously.
    fn poll_build(&mut self, vp: &cadcraft_doc::Viewport, rect: Bounds2, key: ContentKey, twist: f64) -> Polled {
        let Some(job) = &self.job else { return Polled { pending: false, build_ms: None } };
        let job_key = job.key;
        match job.poll() {
            rebuild::Poll::Pending if !job_serves(job_key, key, twist, vp, rect) || installed_serves(self, vp, rect, key, twist) => {
                self.job = None;
                self.geometry_stale = false;
                Polled { pending: false, build_ms: None }
            }
            rebuild::Poll::Pending => Polled { pending: true, build_ms: None },
            rebuild::Poll::Done(built) => {
                let built = *built;
                // A finished build for a view the user has left must not replace a list that still
                // covers it: the build was clipped to its own area, which motion reprojection
                // cannot fill back in. Nor may it replace a list that already serves the current
                // view: its details are baked at the worker's scale, not the view's.
                let serves = job_serves(job_key, key, twist, vp, rect) && !installed_serves(self, vp, rect, key, twist);
                self.job = None;
                self.geometry_stale = false;
                let build_ms =
                    serves.then(|| self.install_build(job_key.content, job_key.built_view(), job_key.built_twist(), job_key.built_area(), built));
                Polled { pending: false, build_ms }
            }
            rebuild::Poll::Lost => {
                log::warn!("canvas: a background viewport rebuild failed; rebuilding on the UI thread");
                self.job = None;
                self.geometry_stale = false;
                self.key = None;
                Polled { pending: false, build_ms: None }
            }
        }
    }
}

/// How a list built for view `built` (centre, height) of viewport `vp` maps to its current
/// view, as `p = k·p0 + b` on paper. A model point m is at p0 = c + s0 R(m − c0) in the list and
/// belongs at p = c + s R(m − vc), with c the viewport's centre, R its view twist and s, s0 paper
/// units per model unit, so k = s / s0 and b = c (1 − k) + s R(c0 − vc).
fn vp_motion(vp: &cadcraft_doc::Viewport, built: (Vec2, f64)) -> Option<(f64, Vec2)> {
    let (s, k) = (vp.height / vp.view_height, built.1 / vp.view_height);
    let b = vp.center.xy() * (1.0 - k) + (built.0 - vp.view_center).rotate(vp.view_twist()) * s;
    (k.is_finite() && k > 0.0 && b.is_finite()).then_some((k, b))
}

/// Whether the installed viewport content list draws different geometry from `vp`'s current
/// view: a zoom beyond the rebuild threshold (annotative objects draw differently) or another
/// twist, or a built area that no longer covers the viewport. A covered pan at the same scale and
/// twist only moves the built geometry.
fn vp_geometry_stale(c: &VpContent, vp: &cadcraft_doc::Viewport, rect: Bounds2) -> bool {
    c.twist != vp.view_twist()
        || vp_motion(vp, c.view).is_none_or(|(k, b)| {
            let visible = Bounds2::new((rect.min - b) / k, (rect.max - b) / k);
            (k - 1.0).abs() > VP_ZOOM_EPS || !c.area.contains_box(&visible)
        })
}

/// How to draw the active viewport's [`VpContent`] this frame.
pub(super) struct VpFrame {
    /// Draws the list at the viewport's current view.
    xf: Xf,
    /// The viewport's rectangle (a clipped one's outline bounds) on screen.
    pub(super) on_screen: Rect,
    /// A clipped viewport's outline on paper, masked with the stencil buffer.
    pub(super) outline: Option<Vec<Vec2>>,
}

/// Whether the active viewport's list needs rebuilding for its current view, requesting a
/// repaint until a zoom settles.
fn vp_needs_rebuild(c: &VpContent, vp: &cadcraft_doc::Viewport, rect: Bounds2, key: ContentKey, twist: f64, now: f64, ctx: &egui::Context) -> bool {
    let same_content = c.key.is_some_and(|built| same_content_except_band(built, key));
    match vp_motion(vp, c.view).filter(|_| same_content && c.twist == twist) {
        Some((k, b)) => {
            // The viewport in the list's own coordinates.
            let visible = Bounds2::new((rect.min - b) / k, (rect.max - b) / k);
            let zoomed = (k - 1.0).abs() > VP_ZOOM_EPS;
            let still = now - c.moved_at;
            if zoomed && still < VP_SETTLE_MS {
                ctx.request_repaint_after(std::time::Duration::from_millis((VP_SETTLE_MS - still).max(1.0) as u64));
            }
            c.key != Some(key) || !(0.5..2.0).contains(&k) || !c.area.contains_box(&visible) || (zoomed && still >= VP_SETTLE_MS)
        }
        None => true,
    }
}

/// The render options for a viewport content build at tessellation band `band` in a layout
/// plotted at `plot_scale` paper units per drawing unit.
fn vp_options(band: i32, lwdisplay: bool, paper_height: f64, plot_scale: f64, area: Bounds2, transparency: bool) -> cadcraft_render::Options {
    cadcraft_render::Options {
        tolerance: 2f64.powi(band) * 0.5,
        coarser_hatches: &[],
        min_dash: 2f64.powi(band) * 2.0,
        text: true,
        linetypes: true,
        curves: false,
        fill: true,
        lineweights: lwdisplay,
        view_height: paper_height,
        plot_style_table: None,
        plot_scale,
        view: Some(area),
        skip_viewport: None,
        transparency,
        on_screen: true,
        cancel: None,
        clip_frames: false,
        view_twist: 0.0,
        view_center: cadcraft_geom::Vec2::ZERO,
        thin_text: None,
    }
}

/// The drawing side of one active viewport content build.
struct VpBuild {
    doc: std::sync::Arc<cadcraft_doc::Drawing>,
    space: cadcraft_doc::Space,
    handle: Handle,
    area: Bounds2,
    key: ContentKey,
    view: (Vec2, f64),
    twist: f64,
}

/// Build the active viewport's contents on the calling thread (first build, changed drawing,
/// twist change, or no worker).
fn rebuild_vp_content_on_ui(c: &mut VpContent, build: &VpBuild, opts: &cadcraft_render::Options) -> f64 {
    let t0 = crate::now_ms();
    let content = cadcraft_render::viewport_content_with_handles(&build.doc, &build.space, build.handle, build.area, opts);
    c.drawn = Arc::new(content.list.prims.iter().map(|p| p.handle).chain(content.pick_handles.iter().copied()).collect());
    c.list = content.list;
    c.key = Some(build.key);
    c.view = build.view;
    c.twist = build.twist;
    c.area = build.area;
    c.geometry_stale = false;
    c.builds = c.builds.wrapping_add(1);
    c.coverage_gen = c.coverage_gen.wrapping_add(1);
    crate::now_ms() - t0
}

/// Build or reuse the active viewport's [`VpContent`] for this frame.
pub(super) fn ensure_vp_content(app: &mut CadApp, xf_paper: &Xf, ctx: &egui::Context, bg: Rgb) -> Option<VpFrame> {
    let (lwdisplay, transparency) = (app.session.lwdisplay(), app.session.settings.transparency_display);
    let stencil = stencil_clip(app);
    let prepared = app.session.state().ok().zip(app.session.shown_doc().ok()).and_then(|(st, doc)| {
        let (h, vp, clip) = split_viewport(st, stencil)?;
        let half = Vec2::new(vp.width / 2.0, vp.height / 2.0);
        let rect = match &clip {
            Some(p) => p.bounds(),
            None => Bounds2::new(vp.center.xy() - half, vp.center.xy() + half),
        };
        let px = 1.0 / xf_paper.scale.max(1e-300);
        let band = px.max(1e-300).log2().floor() as i32;
        let font = super::list::font_generation();
        let shown_override = !std::sync::Arc::ptr_eq(&doc, &st.doc);
        let key: ContentKey = (st.uid, st.revision, h, band, lwdisplay, transparency, font, shown_override);
        // The viewport with half its larger side of margin all round: panning by up to that much
        // only moves the geometry.
        let area = rect.expand(rect.width().max(rect.height()) * 0.5);
        let plot_scale = super::list::saved_scale(&doc, &st.space);
        Some((doc, st.space.clone(), st.paper_view().height, plot_scale, h, vp, clip, band, key, rect, area))
    });
    let Some((doc, space, paper_height, plot_scale, h, vp, clip, band, key, rect, area)) = prepared else {
        // Not working in a viewport drawn apart: let the geometry go.
        let c = &mut app.canvas.vp;
        if c.key.is_some() || c.job.is_some() || c.geometry_stale {
            let coverage_gen = c.coverage_gen.wrapping_add(1);
            *c = VpContent { coverage_gen, ..VpContent::default() };
        }
        return None;
    };
    let now = crate::now_ms();
    let build = VpBuild { doc, space, handle: h, area, key, view: (vp.view_center, vp.view_height), twist: vp.view_twist() };
    let request = job_key(build.key, build.view, build.twist, build.area);
    let gpu = app.canvas.gpu.is_some();
    let device = app.canvas.gpu_device.clone();
    let weights = super::list::weights(&app.session, xf_paper.scale);
    let c = &mut app.canvas.vp;
    if build.view != c.last_view {
        c.last_view = build.view;
        c.moved_at = now;
    }
    let polled = c.poll_build(&vp, rect, build.key, build.twist);
    let mut build_ms = polled.build_ms;
    if !polled.pending && vp_needs_rebuild(c, &vp, rect, build.key, build.twist, now, ctx) {
        let opts = vp_options(band, lwdisplay, paper_height, plot_scale, build.area, transparency);
        let spawned = c.key.is_some_and(|built| same_content_except_band(built, build.key)) && c.twist == build.twist && {
            let mesh = gpu.then(|| rebuild::MeshRequest {
                view_center: xf_paper.center,
                view_height: f64::from(xf_paper.rect.height()) / xf_paper.scale.max(1e-300),
                model_bg: bg,
                paper_bg: bg,
                weights,
                device: device.clone(),
            });
            let req = rebuild::Request {
                doc: build.doc.clone(),
                space: build.space.clone(),
                target: rebuild::BuildTarget::Viewport { handle: build.handle, area: build.area },
                opts: opts.clone(),
                mesh,
            };
            if let Some(job) = rebuild::spawn(req, request, ctx) {
                c.job = Some(job);
                true
            } else {
                false
            }
        };
        if !spawned {
            build_ms = Some(rebuild_vp_content_on_ui(c, &build, &opts));
        }
    }
    if let Some(ms) = build_ms {
        app.canvas.build_ms = ms;
    }
    let c = &mut app.canvas.vp;
    let geometry_stale = vp_geometry_stale(c, &vp, rect);
    c.geometry_stale = geometry_stale;
    let (k, b) = vp_motion(&vp, c.view)?;
    c.motion = Some((k, b));
    // Paper p = k·p0 + b, so the list is drawn by the paper transform scaled by k about b.
    let xf = Xf { rect: xf_paper.rect, center: (xf_paper.center - b) / k, scale: xf_paper.scale * k, twist: xf_paper.twist };
    let on_screen = Rect::from_two_pos(xf_paper.to_screen(Vec2::new(rect.min.x, rect.max.y)), xf_paper.to_screen(Vec2::new(rect.max.x, rect.min.y)));
    Some(VpFrame { xf, on_screen, outline: clip.map(|p| p.polygon().to_vec()) })
}

/// The GPU mesh key of the active viewport's contents: build serialization, vertex origin,
/// background and lineweight weights.
fn vp_mesh_key(builds: u64, origin: Vec2, bg: Rgb, weights: Weights) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (builds, origin.x.to_bits(), origin.y.to_bits(), bg.0, bg.1, bg.2, weights.mesh_key()).hash(&mut h);
    h.finish()
}

/// Draw the active viewport's contents (see [`VpContent`]) as [`ensure_vp_content`] set out;
/// `p` clips them to the viewport's rectangle, and a clipped viewport's outline is masked with
/// the stencil buffer first.
pub(super) fn draw_vp_content(c: &mut VpContent, gpu: bool, p: &egui::Painter, f: &VpFrame, xf_paper: &Xf, bg: Background, weights: Weights) {
    let xf = &f.xf;
    if !gpu {
        draw_list_on_background(p, xf, &c.list, bg, weights);
        return;
    }
    // Images first, under the lines, as in `draw_list_gpu` (`p` clips them to the viewport's
    // rectangle; a clipped viewport's outline masks the GPU geometry only).
    super::images::draw(p, xf, &c.list);
    let mut stencil = crate::gpu::Stencil::Off;
    if let Some(outline) = &f.outline {
        draw_vp_mask(c, p, outline, xf_paper);
        stencil = crate::gpu::Stencil::Inside;
    }
    let mesh_hash = |o: Vec2| vp_mesh_key(c.builds, o, bg.base, weights);
    let view_height = f64::from(xf.rect.height()) / xf.scale.max(1e-300);
    let reuse = c.mesh_key == Some(mesh_hash(c.mesh_origin)) && crate::gpu::origin_usable(c.mesh_origin, &c.list.bounds, xf.center, view_height);
    let origin = if reuse { c.mesh_origin } else { crate::gpu::choose_origin(&c.list.bounds, xf.center, view_height) };
    let key = mesh_hash(origin);
    if c.mesh_key != Some(key) {
        let mesh = crate::gpu::build_mesh(&c.list, origin, bg.base, weights);
        if let Ok(mut slot) = c.mesh_slot.lock() {
            *slot = Some(mesh);
        }
        c.mesh_key = Some(key);
        c.mesh_origin = origin;
    }
    let center = xf.rect.center();
    p.add(
        crate::gpu::CanvasCallback {
            key,
            slot: c.mesh_slot.clone(),
            offset: [(c.mesh_origin.x - xf.center.x) as f32, (c.mesh_origin.y - xf.center.y) as f32],
            scale: xf.scale as f32,
            center: [center.x, center.y],
            layer: crate::gpu::LAYER_VIEWPORT,
            xform: xf.gpu_xform(c.mesh_origin, Mat3::IDENTITY),
            dash: 0.0,
            points_per_mm: weights.points_per_mm(),
            stencil,
        }
        .paint_callback(xf.rect, bg.surround),
    );
}

/// Mask a clipped viewport's `outline` (paper units) in the stencil buffer: a triangle fan from
/// its first point, each triangle flipping the stencil bit, leaves the bit set inside the outline
/// (even-odd, concave or not), with no triangulation.
fn draw_vp_mask(c: &mut VpContent, p: &egui::Painter, outline: &[Vec2], xf_paper: &Xf) {
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        outline.iter().for_each(|q| (q.x.to_bits(), q.y.to_bits()).hash(&mut h));
        h.finish()
    };
    if c.mask_key != Some(key) {
        let mut fan = DisplayList::default();
        if let Some((&first, rest)) = outline.split_first() {
            for w in rest.windows(2) {
                if let [a, b] = w {
                    fan.tris.extend_from_slice(&[first, *a, *b]);
                }
            }
        }
        fan.bounds = Bounds2::from_points(outline.iter().copied());
        let len = u32::try_from(fan.tris.len()).unwrap_or(0);
        fan.prims.push(cadcraft_render::DPrim {
            handle: Handle(0),
            color: Rgb(0, 0, 0),
            aci7: false,
            lw: 0.0,
            transparency: 0,
            kind: Kind::Tris,
            start: 0,
            len,
        });
        let origin = if fan.bounds.is_empty() { Vec2::ZERO } else { fan.bounds.center() };
        if let Ok(mut slot) = c.mask_slot.lock() {
            *slot = Some(crate::gpu::build_mesh(&fan, origin, Rgb(0, 0, 0), Weights::Off));
        }
        c.mask_key = Some(key);
        c.mask_origin = origin;
    }
    let center = xf_paper.rect.center();
    p.add(egui_wgpu::Callback::new_paint_callback(
        xf_paper.rect,
        crate::gpu::CanvasCallback {
            key,
            slot: c.mask_slot.clone(),
            offset: [(c.mask_origin.x - xf_paper.center.x) as f32, (c.mask_origin.y - xf_paper.center.y) as f32],
            scale: xf_paper.scale as f32,
            center: [center.x, center.y],
            layer: crate::gpu::LAYER_MASK,
            xform: xf_paper.gpu_xform(c.mask_origin, Mat3::IDENTITY),
            dash: 0.0,
            points_per_mm: 0.0,
            stencil: crate::gpu::Stencil::Mask,
        },
    ));
}

/// Tessellation tolerance for the highlights inside the active viewport: `scale` (pixels per
/// drawing unit) snapped to its 2x zoom band, as in [`ensure_list`], so zooming and panning
/// inside the band doesn't rebuild the geometry.
pub(super) fn viewport_highlight_tolerance(scale: f64) -> f64 {
    2f64.powi((1.0 / scale.max(1e-300)).log2().floor() as i32) * 0.5
}

/// The selected or the hovered objects tessellated in model units for the active MSPACE
/// viewport, whose contents can't be looked up by handle in the layout's lists. The selection and
/// the hover are kept apart, so moving the cursor over objects doesn't tessellate the selection
/// again; each is rebuilt only when the drawing, the objects, the zoom band or the layers frozen
/// in the viewport change. An object on one of those layers is not drawn in the viewport, so it
/// is not highlighted there either, and neither are the parts of a block reference on them. The
/// highlight is built as a selection through the viewport sees the objects, so a point on the
/// layer Defpoints in a block stays in it, as the definition points of a dimension are
/// ([`cadcraft_render::build_entities_in_viewport`]).
#[derive(Default)]
pub(super) struct VpHighlight {
    key: Option<u64>,
    pub(super) list: DisplayList,
    /// Bumped on each rebuild (identifies `list` for [`draw_highlight_gpu`]).
    pub(super) list_gen: u64,
}

impl VpHighlight {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = DisplayList::default();
    }

    /// The objects are drawn as `doc` has them: the drawing on show, which a running command may
    /// put in place of the one being edited ([`cadcraft_engine::Session::shown_doc`]).
    pub(super) fn update(&mut self, st: &cadcraft_engine::DocState, doc: &std::sync::Arc<cadcraft_doc::Drawing>, handles: &[Handle], scale: f64) {
        let tolerance = viewport_highlight_tolerance(scale);
        // Entering another viewport changes what is drawn without changing the drawing.
        let frozen = st.viewport_frozen();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (st.uid, st.revision, std::sync::Arc::as_ptr(doc) as usize, tolerance.to_bits(), handles, frozen, super::list::font_generation())
                .hash(&mut h);
            h.finish()
        };
        if self.key != Some(key) {
            let ents = handles.iter().filter_map(|h| doc.model.get(*h)).filter(|e| !st.hidden_in_viewport(e)).map(|e| e.as_ref());
            self.list = cadcraft_render::build_entities_in_viewport(doc, ents, &cadcraft_render::Options { tolerance, ..Default::default() }, frozen);
            self.key = Some(key);
            self.list_gen = self.list_gen.wrapping_add(1);
        }
    }
}

/// The part of the object under the cursor that the running command highlights instead of all of
/// it (TRIM: the piece a click there removes; EXTEND: what it adds; see
/// [`cadcraft_engine::Session::highlight`]). Worked out again only when the object, the cursor,
/// the zoom, the drawing or the prompt changed, not on every frame with the cursor at rest.
#[derive(Default)]
pub(super) struct HoverPart {
    key: Option<u64>,
    pub(super) list: Option<DisplayList>,
    /// Bumped on each computation.
    pub(super) list_gen: u64,
}

impl HoverPart {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = None;
    }
    /// What a running command will change wherever the cursor is (TRIM's Fence and Crossing,
    /// [`cadcraft_engine::Session::highlight_all`]) comes first; otherwise the part of the object
    /// under the cursor ([`cadcraft_engine::Session::highlight`]).
    pub(super) fn update(&mut self, session: &cadcraft_engine::Session, hover: Option<Handle>, cursor: Option<Vec2>, scale: f64) {
        let (Some(c), Ok(st)) = (cursor, session.state()) else {
            self.key = None;
            self.list = None;
            return;
        };
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            let doc = (st.uid, st.revision, std::sync::Arc::as_ptr(&st.doc) as usize);
            // Every answer the running command is given counts, not only those that change the
            // prompt: a fence point taken back with Undo leaves the same prompt but a shorter fence.
            let answers = (session.commands_started, session.inputs);
            (
                hover,
                c.x.to_bits(),
                c.y.to_bits(),
                scale.to_bits(),
                doc,
                answers,
                session.shift_down,
                session.ctrl_down,
                session.prompt_text(),
                super::list::font_generation(),
            )
                .hash(&mut hs);
            hs.finish()
        };
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let ents = session.highlight_all(c).or_else(|| hover.and_then(|h| session.highlight(h, c)));
        self.list = ents.map(|ents| super::list::rebuilt_preview(&st.doc, ents.iter(), scale));
        self.list_gen = self.list_gen.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn invalidating_drops_and_cancels_a_background_build() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let view = (Vec2::new(10.0, 20.0), 40.0);
        let area = Bounds2::new(Vec2::ZERO, Vec2::new(8.0, 6.0));
        let mut c = VpContent { key: Some(key), ..Default::default() };
        let (job, cancel) = rebuild::Job::detached(job_key(key, view, 0.0, area), Default::default());
        c.job = Some(job);
        c.invalidate();
        assert!(c.key.is_none());
        assert!(!c.building());
        assert!(cancel.load(Ordering::Relaxed), "the background build was cancelled");
    }

    #[test]
    fn a_sub_threshold_zoom_does_not_leave_viewport_geometry_pending() {
        let vp = |view_height: f64| -> cadcraft_doc::Viewport {
            serde_json::from_value(serde_json::json!({
                "center": [5.0, 4.0, 0.0],
                "width": 8.0,
                "height": 6.0,
                "viewCenter": [10.0, 0.0],
                "viewHeight": view_height,
                "id": 2,
            }))
            .unwrap()
        };
        let c =
            VpContent { view: (Vec2::new(10.0, 0.0), 40.0), area: Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0)), ..Default::default() };
        let rect = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0));
        assert!(!vp_geometry_stale(&c, &vp(40.0 * (1.0 + 5e-10)), rect), "below the rebuild zoom threshold");
        assert!(vp_geometry_stale(&c, &vp(40.0 * (1.0 + 2e-9)), rect), "above the rebuild zoom threshold");
    }

    #[test]
    fn content_identity_sees_font_changes_and_ignores_the_band() {
        let base: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let band: ContentKey = (1, 2, Handle(3), 1, false, false, 7, false);
        let font: ContentKey = (1, 2, Handle(3), 0, false, false, 8, false);
        assert!(same_content_except_band(base, band));
        assert!(!same_content_except_band(base, font));
    }

    fn viewport(view_center: Vec2, view_height: f64) -> cadcraft_doc::Viewport {
        serde_json::from_value(serde_json::json!({
            "center": [5.0, 4.0, 0.0],
            "width": 8.0,
            "height": 6.0,
            "viewCenter": [view_center.x, view_center.y],
            "viewHeight": view_height,
            "id": 2,
        }))
        .unwrap()
    }

    #[test]
    fn a_finished_build_installs_with_its_own_view_area_and_band() {
        let key = |band| -> ContentKey { (1, 2, Handle(3), band, false, false, 7, false) };
        let built_key = key(0);
        let current_key = key(1);
        let built_view = (Vec2::new(10.0, 0.0), 40.0);
        let built_area = Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0));
        let (job, tx, _) = rebuild::Job::pending(job_key(built_key, built_view, 0.0, built_area), Default::default());
        let mut c = VpContent { job: Some(job), ..Default::default() };
        tx.send(rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 12.0, mesh: None }).unwrap();
        let polled = c.poll_build(&viewport(Vec2::new(12.0, 0.0), 40.0), Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0)), current_key, 0.0);
        assert_eq!(polled.build_ms, Some(12.0));
        assert!(!polled.pending && !c.building());
        assert_eq!(c.key, Some(built_key));
        assert_eq!(c.view, built_view);
        assert_eq!(c.area, built_area);
        assert_eq!(c.builds, 1);
    }

    #[test]
    fn a_pending_build_is_kept_while_its_area_covers_the_view_and_cancelled_outside_it() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let built_view = (Vec2::new(11.0, 0.0), 40.0);
        let area = Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0));
        let (job, _tx, cancel) = rebuild::Job::pending(job_key(key, built_view, 0.0, area), Default::default());
        let mut c = VpContent { job: Some(job), ..Default::default() };
        let rect = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0));
        let near = viewport(Vec2::new(10.0, 0.0), 40.0);
        assert!(c.poll_build(&near, rect, key, 0.0).pending);
        assert!(c.building(), "the pending build still covers the viewport");
        assert!(!cancel.load(Ordering::Relaxed));
        let far = viewport(Vec2::new(-20.0, 0.0), 40.0);
        assert!(!c.poll_build(&far, rect, key, 0.0).pending);
        assert!(!c.building(), "a pending build outside its area is cancelled");
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn a_pending_build_is_cancelled_once_the_installed_list_serves_the_view() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let installed_view = (Vec2::new(10.0, 0.0), 40.0);
        let installed_area = Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0));
        let job_view = (Vec2::new(12.0, 0.0), 40.0);
        let job_area = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(17.0, 13.0));
        let pending_key = job_key(key, job_view, 0.0, job_area);
        let (job, _tx, cancel) = rebuild::Job::pending(pending_key, Default::default());
        let mut c = VpContent { key: Some(key), view: installed_view, area: installed_area, job: Some(job), ..Default::default() };
        let rect = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0));
        let vp = viewport(Vec2::new(10.0, 0.0), 40.0);
        assert!(job_serves(pending_key, key, 0.0, &vp, rect), "the job covers the view too, so only the installed list can cancel it");
        let polled = c.poll_build(&vp, rect, key, 0.0);
        assert!(!polled.pending);
        assert!(!c.building(), "the installed list already serves the view");
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn a_finished_build_outside_the_current_view_is_discarded() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let installed_view = (Vec2::new(10.0, 0.0), 40.0);
        let installed_area = Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0));
        let far_view = (Vec2::new(-100.0, 0.0), 40.0);
        let far_area = Bounds2::new(Vec2::new(-113.0, -3.0), Vec2::new(-87.0, 11.0));
        let (job, tx, _) = rebuild::Job::pending(job_key(key, far_view, 0.0, far_area), Default::default());
        let mut c = VpContent { key: Some(key), view: installed_view, area: installed_area, job: Some(job), ..Default::default() };
        tx.send(rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 12.0, mesh: None }).unwrap();
        let rect = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0));
        let polled = c.poll_build(&viewport(Vec2::new(10.0, 0.0), 40.0), rect, key, 0.0);
        assert_eq!(polled.build_ms, None, "the late result for another view is not installed");
        assert!(!c.building());
        assert_eq!(c.key, Some(key));
        assert_eq!(c.view, installed_view);
        assert_eq!(c.area, installed_area);
        assert_eq!(c.builds, 0);
    }

    #[test]
    fn a_finished_build_does_not_replace_an_installed_list_that_serves_the_view() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let installed_view = (Vec2::new(10.0, 0.0), 40.0);
        let installed_area = Bounds2::new(Vec2::new(-3.0, -3.0), Vec2::new(13.0, 11.0));
        let job_view = (Vec2::new(12.0, 0.0), 40.0);
        let job_area = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(17.0, 13.0));
        let (job, tx, _) = rebuild::Job::pending(job_key(key, job_view, 0.0, job_area), Default::default());
        let mut c = VpContent { key: Some(key), view: installed_view, area: installed_area, job: Some(job), ..Default::default() };
        tx.send(rebuild::Built { list: DisplayList::default(), pick_handles: Vec::new(), build_ms: 12.0, mesh: None }).unwrap();
        let rect = Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0));
        let vp = viewport(Vec2::new(10.0, 0.0), 40.0);
        assert!(job_serves(job_key(key, job_view, 0.0, job_area), key, 0.0, &vp, rect), "the result covers the view");
        let polled = c.poll_build(&vp, rect, key, 0.0);
        assert_eq!(polled.build_ms, None, "the installed list already serves the view");
        assert!(!c.building());
        assert_eq!(c.key, Some(key));
        assert_eq!(c.view, installed_view);
        assert_eq!(c.area, installed_area);
        assert_eq!(c.builds, 0);
    }

    /// A finished background build carries its blank MTEXT pick targets into the installed filter.
    #[test]
    fn installing_a_background_build_keeps_blank_mtext_pick_targets() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let blank = Handle(9);
        let built = rebuild::Built { list: DisplayList::default(), pick_handles: vec![blank], build_ms: 1.0, mesh: None };
        let mut c = VpContent::default();
        c.install_build(key, (Vec2::new(10.0, 0.0), 40.0), 0.0, Bounds2::new(Vec2::new(1.0, 1.0), Vec2::new(9.0, 7.0)), built);
        let filter = c.pick_filter(&viewport(Vec2::new(10.0, 0.0), 40.0)).expect("installed coverage restricts picks");
        assert!(filter.handles.contains(&blank), "a blank MTEXT pick target from a background build is installed");
        assert!(filter.coverage.is_some(), "the installed coverage travels with the handles");
    }

    #[test]
    fn installed_mesh_keeps_the_background_it_was_built_for() {
        let key: ContentKey = (1, 2, Handle(3), 0, false, false, 7, false);
        let origin = Vec2::new(4.0, 5.0);
        let old_bg = Rgb(10, 20, 30);
        let new_bg = Rgb(40, 50, 60);
        let built = rebuild::Built {
            list: DisplayList::default(),
            pick_handles: Vec::new(),
            build_ms: 1.0,
            mesh: Some(rebuild::BuiltMesh {
                data: crate::gpu::MeshData::default(),
                origin,
                bg: old_bg,
                weights: Weights::Off,
                infinite: Vec::new(),
                ms: 0.0,
            }),
        };
        let mut c = VpContent::default();
        c.install_build(key, (Vec2::ZERO, 10.0), 0.0, Bounds2::new(Vec2::ZERO, Vec2::new(8.0, 6.0)), built);
        assert_eq!(c.mesh_key, Some(vp_mesh_key(1, origin, old_bg, Weights::Off)));
        assert_ne!(c.mesh_key, Some(vp_mesh_key(1, origin, new_bg, Weights::Off)));
    }
}
