use super::draw::{Look, draw_highlight};
use super::viewport::{split_viewport, stencil_clip, viewport_highlight_tolerance};
use super::{Bounds2, CadApp, DisplayList, Handle, ListKey, Rgb, Tokens, Vec2, Weights, Xf, rebuild, same_content, same_drawing};
use cadcraft_render::paper;

/// Primitives of `list` sorted by entity handle, built on the first highlight after each list
/// rebuild. Highlighting the hovered entity used to scan every primitive on every frame: ~2.5 ms
/// per frame on a 270k-entity drawing, whether or not anything changed.
#[derive(Default)]
pub(super) struct PrimIndex {
    list_gen: Option<u64>,
    by_handle: Vec<(Handle, usize)>,
}

impl PrimIndex {
    /// Indices of the primitives drawn for `handles` (in list order).
    pub(super) fn prims(&mut self, list_gen: u64, list: &DisplayList, handles: &[Handle]) -> Vec<usize> {
        if handles.is_empty() {
            return Vec::new();
        }
        if self.list_gen != Some(list_gen) {
            self.by_handle = list.prims.iter().enumerate().map(|(i, p)| (p.handle, i)).collect();
            self.by_handle.sort_unstable();
            self.list_gen = Some(list_gen);
        }
        let mut out = Vec::new();
        for h in handles {
            let from = self.by_handle.partition_point(|(k, _)| k < h);
            out.extend(self.by_handle.get(from..).unwrap_or(&[]).iter().take_while(|(k, _)| k == h).map(|(_, i)| *i));
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Indices of the primitives in `list` drawn for `handles` (a scan: the reference [`PrimIndex`]
/// is tested against).
#[cfg(test)]
pub(super) fn prims_of(list: &DisplayList, handles: &[Handle]) -> Vec<usize> {
    if handles.is_empty() {
        return Vec::new();
    }
    let set: std::collections::HashSet<Handle> = handles.iter().copied().collect();
    list.prims.iter().enumerate().filter(|(_, pr)| set.contains(&pr.handle)).map(|(i, _)| i).collect()
}

/// Build options for previews at `scale` pixels per drawing unit (opaque).
pub(super) fn preview_options(scale: f64) -> cadcraft_render::Options {
    cadcraft_render::Options { tolerance: 0.5 / scale, min_dash: 2.0 / scale, ..Default::default() }
}

/// The display list of preview entities the session builds with the current properties
/// ([`cadcraft_engine::Session::preview`], the extras of [`cadcraft_engine::Session::drag`]): the
/// command's rubber band and rebuilt copies of existing objects. They carry CLAYER's properties,
/// not the objects', so they are drawn opaque (the GPU drag of the objects themselves keeps their
/// transparency, see [`draw_drag_gpu`]).
pub(super) fn rebuilt_preview<'a>(doc: &cadcraft_doc::Drawing, ents: impl IntoIterator<Item = &'a cadcraft_doc::Entity>, scale: f64) -> DisplayList {
    cadcraft_render::build_entities(doc, ents, &preview_options(scale))
}

/// Paper units per drawing unit `space` plots at with its saved page setup; 1 in model space. It
/// sizes the drawing on the paper but not its lineweights, plain or drawn with a plot style's pen.
pub(super) fn saved_scale(doc: &cadcraft_doc::Drawing, space: &cadcraft_doc::Space) -> f64 {
    let Some(page) = space.layout().and_then(|name| doc.layout(name)).map(|l| &l.page) else { return 1.0 };
    paper::saved_plot(page).scale_on(&paper::Sheet::from_page(page, paper::page_unit_mm(doc, page)))
}

/// How lineweights show where one drawing unit is `points_per_unit` screen points (LWDISPLAY). On
/// a layout, also through its viewports, a line is as wide as it plots, so the sheet on screen
/// looks like the plot at any zoom; in model space, which has no paper size, its width on screen
/// is fixed. `points_per_unit` is then the layout's own, not that of a viewport in it.
pub(super) fn weights(session: &cadcraft_engine::Session, points_per_unit: f64) -> Weights {
    if !session.lwdisplay() {
        return Weights::Off;
    }
    let Some((st, page)) = session.state().ok().and_then(|st| Some((st, &st.doc.layout(st.space.layout()?)?.page))) else {
        return Weights::Screen;
    };
    let unit_mm = paper::Sheet::from_page(page, paper::page_unit_mm(&st.doc, page)).unit_mm;
    // Limited, or a scale close to zero would give an infinite width; a line is wider than any
    // screen long before the limit.
    Weights::Paper((points_per_unit / (unit_mm * saved_scale(&st.doc, &st.space))).min(1e6) as f32)
}

/// Rebuild the display list when needed. `xf`: the current view; `views`: every area on screen
/// that shows the list (the current view, other model tiles) with its drawing units per pixel.
///
/// A rebuild only the view asks for (a new zoom band, a pan out of the built area) runs in the
/// background while the current list is drawn (see [`rebuild`]). After an edit only the changed
/// objects are built, at once (see [`take_in_edit`]); when that can't be, or there is no list yet,
/// everything is.
/// The font set text is drawn with: TrueType fonts (font folders, rescans) and SHX fonts
/// (drawing folders, font folders, the search path) can each change what text looks like. Every
/// cache of drawn geometry keys on it.
pub(super) fn font_generation() -> u64 {
    cadcraft_fonts::ttf::generation().wrapping_add(cadcraft_fonts::shx::generation() << 32)
}

/// Hash the quiet MSPACE viewport view state that changes without bumping the drawing revision:
/// the viewport handle, view centre, view height and view twist.
fn vp_view_hash(h: Handle, vp: &cadcraft_doc::Viewport) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut s = std::collections::hash_map::DefaultHasher::new();
    (h, vp.view_center.x.to_bits(), vp.view_center.y.to_bits(), vp.view_height.to_bits(), vp.view_twist().to_bits()).hash(&mut s);
    s.finish()
}

/// Hash the view state of every viewport in the current layout that the layout's list embeds, from
/// the drawing's stored entities. `skip`: the active viewport drawn apart, whose own view the list
/// omits (other viewports still show through their views). Realtime navigation inside an unlocked
/// viewport edits its view without bumping the drawing revision, and can happen between paints (a
/// script enters, pans and leaves before the next frame); the list bakes those views in. Cached by
/// the layout entity store's content token, which every edit renews.
fn layout_vp_view_hash(st: &cadcraft_engine::DocState, skip: Option<Handle>, cache: &mut Option<(u64, Option<Handle>, u64)>) -> u64 {
    use std::hash::{Hash, Hasher};
    if !matches!(&st.space, cadcraft_doc::Space::Paper(_)) {
        return 0;
    }
    let Some(store) = st.doc.space(&st.space) else { return 0 };
    let token = store.content_token();
    if let Some((cached_token, cached_skip, cached_hash)) = *cache
        && cached_token == token
        && cached_skip == skip
    {
        return cached_hash;
    }
    let mut s = std::collections::hash_map::DefaultHasher::new();
    for e in store.iter() {
        if Some(e.handle) == skip {
            continue;
        }
        if let cadcraft_doc::EntityKind::Viewport(vp) = &e.kind {
            vp_view_hash(e.handle, vp).hash(&mut s);
        }
    }
    let hash = s.finish();
    *cache = Some((token, skip, hash));
    hash
}

/// The layout viewports the list build draws with, keyed by handle: all of them unless `skip`
/// leaves the active one out (when it is drawn apart). Their stored views are what the list
/// bakes into its paper geometry; keeping them with the installed list lets picking follow the
/// projection on screen while a quiet view change rebuilds in the background.
fn embedded_vps(st: &cadcraft_engine::DocState, skip: Option<Handle>) -> Vec<(Handle, cadcraft_doc::Viewport)> {
    if !matches!(&st.space, cadcraft_doc::Space::Paper(_)) {
        return Vec::new();
    }
    let Some(store) = st.doc.space(&st.space) else { return Vec::new() };
    store
        .iter()
        .filter_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Viewport(vp) if Some(e.handle) != skip => Some((e.handle, vp.clone())),
            _ => None,
        })
        .collect()
}

pub(super) fn ensure_list(app: &mut CadApp, xf: &Xf, views: &[(Bounds2, f64)], ctx: &egui::Context) {
    let px = 1.0 / xf.scale;
    let fonts = font_generation();
    if app.canvas.font_generation != fonts {
        app.canvas.font_generation = fonts;
        app.canvas.list = None;
        app.canvas.job = None;
        // The model space seen through a layout's active viewport is drawn apart: rebuilt too,
        // cancelling any background build that used the old font set.
        app.canvas.vp.invalidate();
    }
    // What the drawing area shows: LAYWALK's layers while it runs.
    let (Ok(st), Ok(doc)) = (app.session.state(), app.session.shown_doc()) else { return };
    // Rebuild when the drawing changes, the zoom moves by more than 2x (tessellation band) or a
    // view leaves the area the list was built for.
    let band = |px: f64| px.max(1e-300).log2().floor() as i32;
    // Hatch level of detail follows the finest view showing the list.
    let lod_band = views.iter().map(|v| band(v.1)).fold(band(px), i32::min);
    // The active MSPACE viewport's contents are drawn apart (see `VpContent`) when it is
    // unclipped or the canvas can stencil-clip it, so panning and zooming inside that viewport
    // leave this list alone. The list still embeds every other viewport's view, and the active
    // viewport's view when its contents stay in the list (a clipped viewport without a stencil
    // buffer): realtime navigation changes those without a new revision.
    let split = split_viewport(st, stencil_clip(app)).map(|(h, ..)| h);
    let vp_view = {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        split.hash(&mut s);
        layout_vp_view_hash(st, split, &mut app.canvas.vp_view_cache).hash(&mut s);
        s.finish()
    };
    let (lwdisplay, transparency_display) = (app.session.lwdisplay(), app.session.settings.transparency_display);
    // LAYWALK puts another drawing on show while editing the stored one: the key sees that
    // without treating a view-only copy of the same stored drawing as different content.
    let shown_override = !std::sync::Arc::ptr_eq(&doc, &st.doc);
    let key: ListKey = (st.uid, st.revision, band(px), lod_band, lwdisplay, transparency_display, vp_view, split.is_some(), shown_override);
    // What the frame wants embedded, whether or not a covering job keeps the old list: capture
    // must see the installed list is behind even while that job makes progress in the background.
    app.canvas.wanted_vp_view = (key.6, key.7);
    let visible = views.iter().fold(Bounds2::EMPTY, |acc, v| acc.union(&v.0));
    let inside = app.canvas.window.is_none_or(|w| visible.is_empty() || w.contains_box(&visible));
    let installed_current = app.canvas.list.is_some() && app.canvas.key == key && inside;
    // A background build that finished: use it unless the drawing has changed since it started
    // (or the list was dropped to force a rebuild) or the installed list already serves the
    // wanted view. A view-only change (including a clipped viewport's baked view without a
    // stencil buffer) is one frame behind, not stale drawing content; install it and let the
    // latest view build in turn.
    if let Some(job) = &app.canvas.job {
        match job.poll() {
            rebuild::Poll::Pending => {}
            rebuild::Poll::Done(built) => {
                let (job_key, opts, embedded) = (job.key, job.opts.clone(), job.embedded_vps.clone());
                let (window, of) = (opts.view, BuiltOf::of(st, &doc, opts));
                app.canvas.job = None;
                if !installed_current && app.canvas.list.is_some() && same_drawing(&job_key, &key) && job_key.7 == key.7 {
                    app.canvas.install(job_key, window, embedded, *built);
                    app.canvas.built_of = of;
                }
            }
            rebuild::Poll::Lost => {
                log::warn!("canvas: a background rebuild failed; rebuilding on the UI thread");
                app.canvas.job = None;
                app.canvas.list = None;
            }
        }
    }
    take_in_edit(&mut app.canvas, st, &doc, &key);
    // A completed job may just have replaced the window: the installed build covers the
    // current view only as far as its own window says.
    let inside = app.canvas.window.is_none_or(|w| visible.is_empty() || w.contains_box(&visible));
    if app.canvas.list.is_some() && app.canvas.key == key && inside {
        // A pending build for another view is obsolete once the installed list matches the
        // current view: drop it (cancelling the worker) instead of leaving capture to wait on it.
        if app.canvas.job.as_ref().is_some_and(|j| !j.serves(&key, &visible)) {
            app.canvas.job = None;
        }
        return;
    }
    // Only the view moved: keep drawing the current list and build the new one in the background.
    // A clipped viewport without a stencil buffer keeps its contents in this list, so its view is
    // baked into the list: changing that view is also view-only for the worker.
    let view_only = app.canvas.list.is_some()
        && (same_content(&app.canvas.key, &key) || (split.is_none() && !app.canvas.key.7 && same_drawing(&app.canvas.key, &key)));
    let job_covers = app.canvas.job.as_ref().is_some_and(|j| {
        same_drawing(&j.key, &key) && j.key.7 == key.7 && j.opts.view.is_none_or(|w| visible.is_empty() || w.contains_box(&visible))
    });
    if view_only && job_covers {
        return;
    }
    // A build for another view, or for a drawing that has since changed, is no longer wanted:
    // dropping it cancels it.
    app.canvas.job = None;
    let embedded_vps = embedded_vps(st, split);
    let t0 = crate::now_ms();
    let opts = cadcraft_render::Options {
        tolerance: 2f64.powi(band(px)) * 0.5,
        coarser_hatches: &[],
        // Two pixels at the band's finest zoom: the list serves every zoom in the band, so its
        // level of detail must hold at the finest one.
        min_dash: 2f64.powi(lod_band) * 2.0,
        text: true,
        linetypes: true,
        curves: false,
        fill: true,
        lineweights: lwdisplay,
        view_height: st.paper_view().height,
        plot_style_table: None,
        plot_scale: saved_scale(&st.doc, &st.space),
        view: build_window(views),
        transparency: app.session.settings.transparency_display,
        on_screen: true,
        skip_viewport: split,
        cancel: None,
        clip_frames: false,
        view_twist: 0.0,
        view_center: cadcraft_geom::Vec2::ZERO,
        thin_text: None,
    };
    if view_only {
        let t = Tokens::get();
        let mesh = app.canvas.gpu.is_some().then(|| rebuild::MeshRequest {
            view_center: xf.center,
            view_height: f64::from(xf.rect.height()) / xf.scale.max(1e-300),
            model_bg: Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b()),
            paper_bg: Rgb(t.paper.r(), t.paper.g(), t.paper.b()),
            weights: weights(&app.session, xf.scale),
            device: app.canvas.gpu_device.clone(),
        });
        let req = rebuild::Request { doc: doc.clone(), space: st.space.clone(), target: rebuild::BuildTarget::Space, opts: opts.clone(), mesh };
        if let Some(mut job) = rebuild::spawn(req, key, ctx) {
            job.embedded_vps = embedded_vps.clone();
            app.canvas.job = Some(job);
            return;
        }
    }
    let space = st.space.clone();
    app.canvas.list = Some(cadcraft_render::build(&doc, &space, &opts));
    app.canvas.key = key;
    app.canvas.window = opts.view;
    app.canvas.built_of = BuiltOf::of(st, &doc, opts);
    app.canvas.embedded_vps = embedded_vps;
    app.canvas.list_gen = app.canvas.list_gen.wrapping_add(1);
    app.canvas.build_ms = crate::now_ms() - t0;
}

/// What the display list of model space was built of (a layout's is always built whole).
pub(super) struct BuiltOf {
    /// The drawing as it was shown ([`cadcraft_engine::Session::shown_doc`]). An edit has left a copy of it for the undo anyway, sharing all it did
    /// not change. It goes with the next list built.
    pub(super) doc: std::sync::Arc<cadcraft_doc::Drawing>,
    /// [`cadcraft_engine::DocState::regens`] then: a REGEN since asks for everything to be built.
    regens: u64,
    pub(super) opts: cadcraft_render::Options,
}

impl BuiltOf {
    /// `None` in a layout: panning inside its viewport changes the drawing in place, which holding
    /// it here would make a copy each time.
    fn of(st: &cadcraft_engine::DocState, doc: &std::sync::Arc<cadcraft_doc::Drawing>, opts: cadcraft_render::Options) -> Option<BuiltOf> {
        (st.space == cadcraft_doc::Space::Model).then(|| BuiltOf { doc: doc.clone(), regens: st.regens, opts })
    }
}

/// The drawing was edited since the list was built, or LAYWALK shows other layers of it (`doc` is
/// what the drawing area shows): build the objects that changed and put them in
/// the list, which is then the list of the drawing as it is now for the view it was built for.
/// Nothing happens when the edit needs everything built ([`cadcraft_render::rebuild_changed`]).
fn take_in_edit(c: &mut super::CanvasState, st: &cadcraft_engine::DocState, doc: &std::sync::Arc<cadcraft_doc::Drawing>, key: &ListKey) {
    // The list as it was, but of the drawing as it is.
    let to: ListKey = (key.0, key.1, c.key.2, c.key.3, key.4, key.5, key.6, key.7, key.8);
    let same_but_edited = (c.key.0, c.key.4, c.key.5, c.key.7) == (key.0, key.4, key.5, key.7) && c.key != to;
    let (true, Some(list), Some(built)) = (same_but_edited, &mut c.list, &mut c.built_of) else { return };
    if built.regens != st.regens {
        return;
    }
    let t0 = crate::now_ms();
    let view_height = st.paper_view().height;
    let updated = cadcraft_render::rebuild_changed(list, &built.doc, doc, &st.space, &built.opts, view_height);
    if updated == cadcraft_render::Updated::No {
        return;
    }
    built.doc = doc.clone();
    c.key = to;
    // A build started before the edit is of the drawing as it was.
    c.job = None;
    // With the list as it was (another layer made current, say), so is its vertex data.
    if updated == cadcraft_render::Updated::Yes {
        c.list_gen = c.list_gen.wrapping_add(1);
    }
    c.build_ms = crate::now_ms() - t0;
}

/// The selected annotative objects at their other scales (SELECTIONANNODISPLAY), tessellated in
/// model units from [`cadcraft_engine::Session::selection_anno_others`]; rebuilt only when the
/// drawing, the selection, the setting, the active viewport or the zoom band change.
#[derive(Default)]
pub(super) struct AnnoOthers {
    pub(super) key: Option<u64>,
    list: DisplayList,
}

impl AnnoOthers {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = DisplayList::default();
    }
    pub(super) fn update(&mut self, session: &cadcraft_engine::Session, sel: &[Handle], scale: f64) -> &DisplayList {
        let tolerance = viewport_highlight_tolerance(scale);
        let doc = session.shown_doc().ok();
        let key = session.state().ok().zip(doc.as_ref()).map(|(st, doc)| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let on = session.settings.selectionannodisplay;
            // An unlocked viewport's zoom changes its scale without a new revision.
            let vp_scale = st.anno_view().map(f64::to_bits);
            (st.uid, st.revision, std::sync::Arc::as_ptr(doc) as usize, tolerance.to_bits(), sel, on, st.mspace, vp_scale).hash(&mut h);
            h.finish()
        });
        if self.key != key {
            let others = session.selection_anno_others();
            self.list = match &doc {
                Some(doc) if !others.is_empty() => {
                    cadcraft_render::build_entities(doc, others.iter(), &cadcraft_render::Options { tolerance, ..Default::default() })
                }
                _ => DisplayList::default(),
            };
            self.key = key;
        }
        &self.list
    }
}

/// Draw the selected annotative objects' other scales faded (SELECTIONANNODISPLAY), under the
/// selection highlight; `xf` maps model units to the screen.
pub(super) fn draw_anno_others(others: &mut AnnoOthers, session: &cadcraft_engine::Session, p: &egui::Painter, xf: &Xf, sel: &[Handle], look: Look) {
    let list = others.update(session, sel, xf.scale);
    if !list.prims.is_empty() {
        let all: Vec<usize> = (0..list.prims.len()).collect();
        draw_highlight(p, xf, list, &all, Tokens::get().selection_faded, Look { width: 1.0, ..look });
    }
}

/// The display list of what a running command shows in place of the drawing
/// ([`cadcraft_engine::Session::display_only`]: DVIEW's preview set), rebuilt when the drawing,
/// the set or the 2x zoom band changes.
#[derive(Default)]
pub(super) struct OnlyList {
    key: Option<u64>,
    pub(super) list: DisplayList,
}

impl OnlyList {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = DisplayList::default();
    }
    /// `outline`: a clipped viewport's outline (model units) the preview is clipped to.
    pub(super) fn update(&mut self, st: &cadcraft_engine::DocState, only: &cadcraft_engine::DisplayOnly, scale: f64, outline: Option<&[Vec2]>) {
        let band = (1.0 / scale.max(1e-300)).log2().floor() as i32;
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (st.uid, st.revision, std::sync::Arc::as_ptr(&st.doc) as usize, band, &only.handles, format!("{:?}", only.extra), font_generation())
                .hash(&mut h);
            outline.into_iter().flatten().for_each(|q| (q.x.to_bits(), q.y.to_bits()).hash(&mut h));
            h.finish()
        };
        if self.key != Some(key) {
            let ents = only.handles.iter().filter_map(|h| st.doc.entity(*h)).map(|e| e.as_ref()).chain(only.extra.iter());
            let list = rebuilt_preview(&st.doc, ents, 2f64.powi(-band));
            self.list = match outline.and_then(cadcraft_render::clip::PolyClip::new) {
                Some(c) => cadcraft_render::clip_list(&list, &c),
                None => list,
            };
            self.key = Some(key);
        }
    }
}

/// The area a display list is built for: each view with half its larger side of margin all
/// round (panning by up to that much doesn't rebuild), joined. `None` (everything) when a view
/// isn't usable.
fn build_window(views: &[(Bounds2, f64)]) -> Option<Bounds2> {
    let mut w = Bounds2::EMPTY;
    for (v, _) in views {
        let side = v.width().max(v.height());
        if v.is_empty() || !side.is_finite() {
            return None;
        }
        w = w.union(&v.expand(side * 0.5));
    }
    (!w.is_empty()).then_some(w)
}
