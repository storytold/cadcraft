use super::blocks::draws_past_box;
use super::display::{DisplayList, Kind, NO_LAYER, PlotText, VIEWPORT_CONTENT};
use super::draw::{entity, would_draw};
use super::viewports::{MAX_VIEWPORTS, viewport, viewport_clip, viewport_shown, views_model};
use super::{
    Bounds2, Builder, Color, Ctx, Cull, Drawing, Entity, EntityKind, Fade, Handle, Lineweight, MAX_DASH_ELEMENTS, MAX_DISPLAY_POINTS,
    MAX_DISPLAY_PRIMS, Mat3, Space, Vec2, paper, pen, plotstyle, point,
};

/// Build options.
#[derive(Clone, Debug)]
pub struct Options {
    /// Chord tolerance in world units (about half a pixel at the current zoom).
    pub tolerance: f64,
    /// How many times flatter than `tolerance` a hatch's arcs may be sampled, in the order tried,
    /// when its loops are otherwise too many to fill or to test for islands. Empty = never.
    pub coarser_hatches: &'static [f64],
    /// Two pixels in world units: shorter dashes are continuous and filled font text uses
    /// screen-size detail. Zero keeps full detail (plots and image/vector exports).
    pub min_dash: f64,
    /// Draw text (off for very coarse previews).
    pub text: bool,
    /// Draw lines with their linetypes. Off, every line is drawn whole and continuous, as picking
    /// sees it: a dashed line is hit across its gaps, and a small pattern on a long line makes
    /// millions of dashes.
    pub linetypes: bool,
    /// Highlighted (selected) handles are not special here; the canvas overlays them.
    pub fill: bool,
    pub lineweights: bool,
    /// Height of the visible area in world units of the space being built. Relative point
    /// sizes (`PDSIZE` <= 0) are a percentage of it; 0 = the height of the space's extents.
    pub view_height: f64,
    /// Plot style table to draw with. When `None`, [`build`] of a layout whose page setup has
    /// "Display plot styles" on uses the layout's table; [`build_plot`] uses none.
    pub plot_style_table: Option<std::sync::Arc<cadcraft_doc::PlotStyleTable>>,
    /// Paper units per drawing unit when a layout is plotted at a scale (1 = full size); on screen,
    /// the scale its page setup saves. The layout's pens are drawn for it, so they keep their width
    /// on paper.
    pub plot_scale: f64,
    /// The area being looked at (world units of the space being built): hatch patterns are only
    /// generated inside it. `None` = everywhere (non-window plots, exports, most picks; a pick near
    /// a point of a huge block reference sets it, [`build_entities_near`]). A PDF window plot passes
    /// the window grown by the reach of its widest stroke, and a model-space [`build_plot`] also
    /// leaves out what cannot reach it (#1455): plain shapes, at the top level and in blocks, and
    /// the attributes of an arrayed reference's copies.
    pub view: Option<Bounds2>,
    /// Draw objects with their transparency ([`DPrim::transparency`]). Off by default: the screen
    /// follows TRANSPARENCYDISPLAY, plots the page setup's "Plot transparency".
    pub transparency: bool,
    /// A build for the interactive canvas: objects on locked layers fade by LAYLOCKFADECTL,
    /// whatever [`Options::transparency`] says. Off by default, so plots and exports never fade.
    pub on_screen: bool,
    /// A layout viewport whose model-space contents are left out (its border is still drawn):
    /// the canvas draws the active viewport's contents itself, see [`viewport_content`].
    pub skip_viewport: Option<Handle>,
    /// Set from another thread to stop the build early (the canvas cancels a background
    /// rebuild the view no longer needs). A cancelled build returns a partial list, which the
    /// caller must discard; see [`Options::cancelled`].
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Draw every XCLIP boundary's frame, whatever XCLIPFRAME says: picking selects a clipped
    /// reference by its boundary also where the frame is hidden. Off by default.
    pub clip_frames: bool,
    /// Model-space plot only: rotate the built points by this view twist (radians,
    /// counterclockwise) about `view_center`, as a model plot shows the saved view
    /// (DXF VPORT group 51). Zero (every other build) leaves the list in plan.
    pub view_twist: f64,
    /// Centre of the view-twist rotation, in the space being built.
    pub view_center: Vec2,
    /// Plots only: draw stroke-font text (SHX too) with only the points this chord tolerance needs
    /// (world units; curves follow `tolerance`). For a picture shown at the scale it was chosen
    /// for; `None`, the default, keeps every point.
    pub thin_text: Option<f64>,
}

impl Options {
    /// Whether [`Options::cancel`] has been set.
    pub fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            tolerance: 0.001,
            coarser_hatches: &[],
            min_dash: 0.0,
            text: true,
            linetypes: true,
            fill: true,
            lineweights: false,
            view_height: 0.0,
            plot_style_table: None,
            plot_scale: 1.0,
            view: None,
            skip_viewport: None,
            transparency: false,
            on_screen: false,
            cancel: None,
            clip_frames: false,
            view_twist: 0.0,
            view_center: Vec2::ZERO,
            thin_text: None,
        }
    }
}

/// Build the display list for a space. For a layout (paper space) this includes the model-space
/// geometry seen through each viewport, clipped to the viewport, and [`DisplayList::sheet`].
pub fn build(d: &Drawing, space: &Space, opts: &Options) -> DisplayList {
    build_space(d, space, opts, false)
}

/// Like [`build`] but for plotting: layers marked "do not plot" (such as `Defpoints`) are left out.
pub fn build_plot(d: &Drawing, space: &Space, opts: &Options) -> DisplayList {
    build_space(d, space, opts, true)
}

pub(crate) fn top_ctx<'a>(d: &'a Drawing, xf: Mat3, top: Handle, frozen: &'a [String], vp_colors: &'a [(String, Color)]) -> Ctx<'a> {
    Ctx {
        d,
        xf,
        block_color: Color::Index(7),
        block_layer: None,
        block_lw: Lineweight::Default,
        block_ltype: "Continuous".into(),
        depth: 0,
        top,
        frozen,
        selecting: false,
        vp_colors,
        lt_factor: 1.0,
        cull: None,
        block_pstyle: None,
        block_transparency: 0,
        block: None,
        dim_block: false,
        proxy: false,
    }
}

fn build_space(d: &Drawing, space: &Space, opts: &Options, plotting: bool) -> DisplayList {
    build_space_within(d, space, opts, plotting, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
}

/// The layers frozen in a layout's paper-space viewport (id 1), which hide the layout's own
/// objects; empty when the layout has no such viewport.
pub(crate) fn main_viewport_frozen(store: &cadcraft_doc::EntityStore) -> Vec<String> {
    store
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Viewport(vp) if vp.id == 1 => Some(vp.frozen_layers.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// [`build_space`] holding at most `max_points` points and `max_prims` primitives, and laying out
/// at most `max_dashes` dash pattern elements.
pub(crate) fn build_space_within(
    d: &Drawing,
    space: &Space,
    opts: &Options,
    plotting: bool,
    max_points: usize,
    max_prims: usize,
    max_dashes: usize,
) -> DisplayList {
    let sheet = match space {
        Space::Paper(name) => paper::sheet(d, name),
        Space::Model => None,
    };
    // For a sheet plot without a supplied view height, size the layout's own relative
    // POINTs from the sheet rather than from the extents of its contents. The separate
    // options leave the model geometry inside floating viewports on its own sizing path.
    let paper_point_opts = sheet
        .filter(|_| plotting && !(opts.view_height.is_finite() && opts.view_height > 0.0))
        .map(|sheet| Options { view_height: sheet.size.y * 0.5, ..opts.clone() });
    let opts = &with_point_view(d, space, opts);
    let styler = style_table(d, space, opts, plotting).map(|t| plotstyle::Styler::new(d, t));
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let thinned = std::sync::atomic::AtomicUsize::new(0);
    let loops = std::sync::OnceLock::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting,
        straight: false,
        styles: styler.as_ref(),
        named: None,
        shared_budget: None,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        thinned: &thinned,
        max_points,
        prims: &prims,
        max_prims,
        dashes: &dashes,
        max_dashes,
        loops: &loops,
        fade: fade.as_ref(),
        ole_keys: Default::default(),
        bounds_context: None,
    };
    b.list.sheet = sheet;
    if let Some(store) = d.space(space) {
        let paper = matches!(space, Space::Paper(_));
        // A layout's paper-space viewport (id 1) freezes layers for the layout's own objects, as
        // a floating viewport freezes them for the model it shows.
        let paper_frozen = if paper { main_viewport_frozen(store) } else { Vec::new() };
        // Worked out once per windowed screen build (model space, or a layout and the
        // viewports in it) for the large blocks culled against the window.
        if !plotting && opts.view.is_some() {
            b.bounds_context = Some(bounds_context(d));
        }
        let shown = on_screen(d, store, opts, paper || plotting);
        let shown_at = |i: usize| shown.as_ref().is_none_or(|s| s.get(i).copied().unwrap_or(true));
        #[cfg(not(target_arch = "wasm32"))]
        if !paper && !plotting && b.styles.is_none() && store.len() >= 2 * PARALLEL_CHUNK {
            let ents: Vec<_> = store.iter().enumerate().filter(|(i, _)| shown_at(*i)).map(|(_, e)| e).collect();
            build_parallel(&mut b, d, &ents);
            b.list.dash_elements = dashes.load(std::sync::atomic::Ordering::Relaxed);
            return b.list;
        }
        // The window of a model-space plot. Its margin is for a view that is the bare window and for
        // rounding; the caller adds the reach of its strokes. A layout builds all its own objects,
        // and each of its viewports has a window of its own.
        let cull = opts.view.filter(|_| plotting && !paper).map(|view| {
            let window = view.expand(view.width().max(view.height()) * PLOT_MARGIN);
            Cull::with(d, window, &Mat3::IDENTITY, d.linetypes.iter().any(crate::decorated))
        });
        let mut viewports = 0usize;
        for (i, e) in store.iter().enumerate() {
            if !shown_at(i) {
                continue;
            }
            if paper && let EntityKind::Viewport(vp) = &e.kind {
                if viewports < MAX_VIEWPORTS {
                    viewports += 1;
                    viewport(&mut b, d, e, vp);
                    if plotting {
                        take_viewport_layers(&mut b.list);
                    }
                } else if viewport_shown(d, e, vp) {
                    // Past the limit neither its model space nor its border is drawn. A clipped
                    // viewport has no border of its own: the clip boundary draws itself.
                    let border = top_ctx(d, Mat3::IDENTITY, e.handle, &[], &[]);
                    let lost = (vp.on && views_model(vp)) || (viewport_clip(d, e.handle, vp).is_none() && would_draw(&border, e, &b));
                    b.list.truncated |= lost;
                    b.list.left_out |= lost;
                }
                continue;
            }
            let ctx = Ctx { cull: cull.as_ref(), ..top_ctx(d, Mat3::IDENTITY, e.handle, &paper_frozen, &[]) };
            // As for the objects in a block: what may draw past its box is built and clipped later.
            if cull.as_ref().is_some_and(|c| !c.reaches(e, &ctx.xf, ctx.depth)) && !draws_past_box(&b, &ctx, e) {
                continue;
            }
            b.opts = paper_point_opts.as_ref().unwrap_or(opts);
            entity(&mut b, &ctx, e);
            b.opts = opts;
        }
    }
    // A layout is drawn in paper units, so its pens become geometry now.
    if let Some(sheet) = b.list.sheet {
        pen::apply_within(&mut b.list, sheet.unit_mm * opts.plot_scale, b.max_points);
    }
    twist_view(&mut b.list, opts);
    b.list.thinned = thinned.load(std::sync::atomic::Ordering::Relaxed) > 0;
    if *space == Space::Model {
        b.list.dash_elements = dashes.load(std::sync::atomic::Ordering::Relaxed);
    }
    b.list
}

/// Margin around a plot's view, as a fraction of its larger side, within which objects are built.
const PLOT_MARGIN: f64 = 0.02;

/// Rotate a model-space plot by the saved view twist, as AutoCAD plots the model
/// tab in its current view: display point = centre + R(twist)(point - centre)
/// (the DXF display-coordinate convention, `dcs_center_to_model`'s inverse).
fn twist_view(list: &mut DisplayList, opts: &Options) {
    let t = opts.view_twist;
    if t == 0.0 || !t.is_finite() || !opts.view_center.is_finite() {
        return;
    }
    let c = opts.view_center;
    // An infinite line keeps two entries: its base point and its unit direction. The direction
    // turns as a vector, and neither entry is in the bounds (the builder never adds them).
    let mut role = vec![VertRole::Point; list.verts.len()];
    for prim in &list.prims {
        if matches!(prim.kind, Kind::Infinite { .. }) {
            let start = prim.start as usize;
            if let Some(r) = role.get_mut(start) {
                *r = VertRole::InfiniteBase;
            }
            if let Some(r) = role.get_mut(start + 1) {
                *r = VertRole::InfiniteDir;
            }
        }
    }
    for (p, role) in list.verts.iter_mut().zip(&role) {
        *p = match role {
            VertRole::InfiniteDir => p.rotate(t),
            _ => c + (*p - c).rotate(t),
        };
    }
    for p in list.tris.iter_mut() {
        *p = c + (*p - c).rotate(t);
    }
    for img in &mut list.images {
        img.origin = c + (img.origin - c).rotate(t);
        img.right = img.right.rotate(t);
        img.down = img.down.rotate(t);
        for clip in &mut img.clips {
            for p in clip.iter_mut() {
                *p = c + (*p - c).rotate(t);
            }
        }
    }
    for text in &mut list.texts {
        text.glyph.origin = c + (text.glyph.origin - c).rotate(t);
        text.glyph.x = text.glyph.x.rotate(t);
        text.glyph.y = text.glyph.y.rotate(t);
        text.bounds = Bounds2::from_points(text.bounds.corners().map(|p| c + (p - c).rotate(t)));
    }
    let counted = list.verts.iter().zip(&role).filter(|(_, r)| matches!(r, VertRole::Point)).map(|(p, _)| *p);
    list.bounds = Bounds2::from_points(counted.chain(list.tris.iter().copied()));
}

/// What a display-list vertex is, for turning a plot.
#[derive(Clone, Copy)]
enum VertRole {
    Point,
    /// The base point of an infinite line (not part of the bounds).
    InfiniteBase,
    /// The unit direction of an infinite line (a vector, not part of the bounds).
    InfiniteDir,
}

/// Which top-level entities of a model-space screen build lie near enough to the
/// build window (`opts.view`, the visible area with its pan margin) to be drawn; `None` draws
/// everything (no window, a layout, a plot). The canvas rebuilds when the view leaves the window,
/// so what is left out comes back as soon as it can be seen. Each box is widened by a tenth of its size;
/// an entity with no bounds is kept, and so is one that may draw outside them (see [`super::reach`]).
/// On a 300 MB site plan the list no longer holds every primitive of the drawing at every zoom.
fn on_screen(d: &Drawing, store: &cadcraft_doc::EntityStore, opts: &Options, everything: bool) -> Option<Vec<bool>> {
    let window = build_window(opts).filter(|_| !everything)?;
    Some(model_bounds(d, store).iter().map(|b| near(*b, &window)).collect())
}

/// The window a screen build leaves out what is off, if it has one.
fn build_window(opts: &Options) -> Option<Bounds2> {
    opts.view.filter(|w| !w.is_empty() && w.width().is_finite() && w.height().is_finite())
}

/// Whether an entity with these bounds (and whether they are only an estimate) is drawn in `window`.
fn near((b, estimated): (Bounds2, bool), window: &Bounds2) -> bool {
    let size = b.width().max(b.height());
    estimated || b.is_empty() || !size.is_finite() || b.expand(size * 0.1).intersects(window)
}

/// Those of `ents`, objects of model space, that a build with `opts` draws ([`on_screen`]); `None`
/// when it draws all.
pub(crate) fn near_window<'a>(d: &Drawing, ents: &[&'a std::sync::Arc<Entity>], opts: &Options) -> Option<Vec<&'a std::sync::Arc<Entity>>> {
    let window = build_window(opts)?;
    let mut measure = Measure::new(d, bounds_context(d));
    Some(ents.iter().filter(|e| near(measure.bounds(e), &window)).copied().collect())
}

/// The bounds measured for the last drawing built, kept between builds: the canvas rebuilds its
/// list at every zoom step and after every edit, and measuring a site plan's every insert anew
/// costs more than the build it saves. Each entry refers to its entity, so an edited entity's
/// new allocation can never take the address of one still listed here, but doesn't keep it: a
/// closed drawing is freed.
struct BoundsMemo {
    /// What the bounds of an unchanged entity also depend on: the block definitions (compared
    /// by address), and a hash of layer visibility and annotation scale.
    blocks: Vec<std::sync::Weak<cadcraft_doc::Block>>,
    context: u64,
    /// Each entity's bounds, and whether they are only an estimate that can fall short of what
    /// is drawn (see [`super::reach`]).
    by_entity: std::collections::HashMap<usize, (std::sync::Weak<Entity>, Bounds2, bool)>,
}

impl BoundsMemo {
    /// Whether the block definitions of `d` are those the bounds were measured with.
    fn same_blocks(&self, d: &Drawing) -> bool {
        self.blocks.len() == d.blocks.len()
            && self.blocks.iter().zip(d.blocks.values()).all(|(a, b)| std::ptr::eq(a.as_ptr(), std::sync::Arc::as_ptr(b)))
    }
}

/// Shared and never taken out: screen builds run in the background while the pointer picks, and
/// a pick that found the memo missing would measure a site plan's huge block reference from
/// scratch (about 0.9 s per mouse move on a 330 MB drawing).
static BOUNDS_MEMO: std::sync::Mutex<Option<std::sync::Arc<BoundsMemo>>> = std::sync::Mutex::new(None);

pub(crate) fn bounds_context(d: &Drawing) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for l in &d.layers {
        (&l.name, l.on, l.frozen, &l.linetype).hash(&mut h);
    }
    d.current_anno_scale().factor().to_bits().hash(&mut h);
    d.anno_all_visible().hash(&mut h);
    d.header.f64("DIMSCALE", 1.0).to_bits().hash(&mut h);
    // The size of text without a height of its own, and which attributes count.
    d.header.f64("TEXTSIZE", 2.5).to_bits().hash(&mut h);
    d.header.i64("ATTMODE", 1).hash(&mut h);
    // Whether points draw as a sized figure decides whether they may be left out.
    d.header.i64("PDMODE", 0).hash(&mut h);
    d.header.f64("PDSIZE", 0.0).to_bits().hash(&mut h);
    // Dimensions and text are measured with their styles, so an edited style changes the bounds
    // of entities that did not change themselves: hash every style's content, not their count.
    d.dim_styles.len().hash(&mut h);
    d.text_styles.len().hash(&mut h);
    {
        use std::fmt::Write;
        let mut w = HashWrite(&mut h);
        for s in &d.dim_styles {
            let _ = write!(w, "{s:?}");
        }
        for s in &d.text_styles {
            let _ = write!(w, "{s:?}");
        }
        // The text and shapes of a linetype are drawn beside the line.
        for lt in &d.linetypes {
            let _ = write!(w, "{lt:?}");
        }
    }
    // The block definitions by address: a block's bounds include those of the blocks it
    // references, so an edited nested block (a new allocation) must not reuse them. Whoever keeps
    // bounds made in this state also holds these blocks, so no new block can take their addresses.
    d.blocks.len().hash(&mut h);
    for b in d.blocks.values() {
        (std::sync::Arc::as_ptr(b) as usize).hash(&mut h);
    }
    h.finish()
}

/// Feeds formatted text to a hasher without building a string.
struct HashWrite<'a, H: std::hash::Hasher>(&'a mut H);

impl<H: std::hash::Hasher> std::fmt::Write for HashWrite<'_, H> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}

/// The bounds the last screen build measured for `e` (a model-space entity of this
/// drawing state), if it measured them: picking an insert of a site-plan block then needs no new
/// pass over the block. `None` when unknown (another drawing, or `e` not built yet).
pub fn known_bounds(d: &Drawing, e: &Entity) -> Option<Bounds2> {
    known_bounds_of(d)?.get(e)
}

/// The bounds the last screen build measured, checked against the drawing state
/// once, for looking up many entities (the pick index measures every entity of model space on
/// its first use: 1.2 s on a 330 MB drawing whose screen build had just measured them all).
pub struct KnownBounds(std::sync::Arc<BoundsMemo>);

impl KnownBounds {
    /// The bounds measured for `e`, if the last screen build measured them.
    pub fn get(&self, e: &Entity) -> Option<Bounds2> {
        self.0.by_entity.get(&(e as *const Entity as usize)).map(|(_, b, _)| *b)
    }
}

/// [`KnownBounds`] for this drawing state, `None` when the last screen build was of another.
pub fn known_bounds_of(d: &Drawing) -> Option<KnownBounds> {
    let context = bounds_context(d);
    let m = BOUNDS_MEMO.lock().ok()?.clone()?;
    (m.context == context && m.same_blocks(d)).then_some(KnownBounds(m))
}

/// Measures entities of model space, taking what the last screen build of the same drawing state
/// measured ([`BoundsMemo`]) from there.
struct Measure<'d> {
    known: Option<std::sync::Arc<BoundsMemo>>,
    reach: super::reach::Reach<'d>,
}

impl<'d> Measure<'d> {
    /// `context`: the [`bounds_context`] of `d`.
    fn new(d: &'d Drawing, context: u64) -> Self {
        let known = BOUNDS_MEMO.lock().ok().and_then(|m| m.clone()).filter(|m| m.context == context && m.same_blocks(d));
        Measure { known, reach: super::reach::Reach::new(d) }
    }

    /// The bounds of `e`, and whether they are only an estimate.
    fn bounds(&mut self, e: &std::sync::Arc<Entity>) -> (Bounds2, bool) {
        let known = self.known.as_ref().and_then(|m| m.by_entity.get(&(std::sync::Arc::as_ptr(e) as usize)));
        known.map_or_else(|| self.reach.of(e, 0), |(_, b, est)| (*b, *est))
    }
}

/// Bounds of model space's entities in store order, with whether each is only an estimate,
/// measuring only those not measured for the previous build of the same drawing state
/// ([`BoundsMemo`]).
fn model_bounds(d: &Drawing, store: &cadcraft_doc::EntityStore) -> Vec<(Bounds2, bool)> {
    let context = bounds_context(d);
    let mut measure = Measure::new(d, context);
    let mut by_entity = std::collections::HashMap::with_capacity(store.len());
    let mut out = Vec::with_capacity(store.len());
    for e in store.iter() {
        let (b, est) = measure.bounds(e);
        by_entity.insert(std::sync::Arc::as_ptr(e) as usize, (std::sync::Arc::downgrade(e), b, est));
        out.push((b, est));
    }
    drop(measure);
    if let Ok(mut m) = BOUNDS_MEMO.lock() {
        *m = Some(std::sync::Arc::new(BoundsMemo { blocks: d.blocks.values().map(std::sync::Arc::downgrade).collect(), context, by_entity }));
    }
    out
}

/// Top-level entities per task when a display list is built on all cores.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_CHUNK: usize = 256;

/// Build model space for the screen on all cores: the entities are split into chunks built
/// side by side, then joined in drawing order, so the list is the same as a one-thread build.
/// The canvas rebuilds the whole list at every 2x zoom step (in the background since zooming
/// stopped blocking the UI) and after an edit that reaches past the objects it changed (see
/// [`crate::rebuild_changed`]); one core made both slow on real drawings. Plots, layouts and plot
/// styles keep the one-thread path (they run once, and their pens and per-primitive layers are
/// built along the way).
#[cfg(not(target_arch = "wasm32"))]
fn build_parallel(b: &mut Builder, d: &Drawing, ents: &[&std::sync::Arc<Entity>]) {
    use rayon::prelude::*;
    let budget = std::sync::atomic::AtomicUsize::new(0);
    let (opts, plotting, bounds_context, straight, points, thinned, max_points, prims, max_prims, dashes, max_dashes, loops, fade) = (
        b.opts,
        b.plotting,
        b.bounds_context,
        b.straight,
        b.points,
        b.thinned,
        b.max_points,
        b.prims,
        b.max_prims,
        b.dashes,
        b.max_dashes,
        b.loops,
        b.fade,
    );
    // Left to the entities near the view, a site plan's heavy block references sit
    // side by side and a few 256-entity chunks would hold nearly all the work; chunks of about a
    // sixteenth of each core's share let the cores even it out between them.
    let chunk = (ents.len() / rayon::current_num_threads().max(1).saturating_mul(16)).clamp(1, PARALLEL_CHUNK);
    let parts: Vec<DisplayList> = ents
        .par_chunks(chunk)
        .map(|chunk| {
            let mut part = Builder {
                list: DisplayList::default(),
                opts,
                plotting,
                straight,
                styles: None,
                named: None,
                shared_budget: Some(&budget),
                transparency: 0,
                own_transparency: 0,
                points,
                thinned,
                max_points,
                prims,
                max_prims,
                dashes,
                max_dashes,
                loops,
                fade,
                ole_keys: Default::default(),
                bounds_context,
            };
            for e in chunk {
                entity(&mut part, &top_ctx(d, Mat3::IDENTITY, e.handle, &[], &[]), e);
            }
            part.list
        })
        .collect();
    // One allocation per array for the joined list, within what it may hold.
    b.list.prims.reserve(parts.iter().map(|p| p.prims.len()).sum::<usize>().min(b.max_prims));
    b.list.verts.reserve(parts.iter().map(|p| p.verts.len()).sum::<usize>().min(b.max_points));
    b.list.tris.reserve(parts.iter().map(|p| p.tris.len()).sum::<usize>().min(b.max_points));
    b.join(parts);
}

/// Build `ents`, objects of model space, for the screen as [`build`] builds each of them, in the
/// order given.
pub(crate) fn build_model_objects(d: &Drawing, ents: &[&std::sync::Arc<Entity>], opts: &Options) -> DisplayList {
    let opts = &with_point_view(d, &Space::Model, opts);
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let thinned = std::sync::atomic::AtomicUsize::new(0);
    let loops = std::sync::OnceLock::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight: false,
        styles: None,
        named: None,
        shared_budget: None,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        thinned: &thinned,
        max_points: MAX_DISPLAY_POINTS,
        prims: &prims,
        max_prims: MAX_DISPLAY_PRIMS,
        dashes: &dashes,
        max_dashes: MAX_DASH_ELEMENTS,
        loops: &loops,
        fade: fade.as_ref(),
        ole_keys: Default::default(),
        bounds_context: opts.view.map(|_| bounds_context(d)),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let parallel = ents.len() >= 2 * PARALLEL_CHUNK;
    #[cfg(target_arch = "wasm32")]
    let parallel = false;
    if parallel {
        #[cfg(not(target_arch = "wasm32"))]
        build_parallel(&mut b, d, ents);
    } else {
        for e in ents {
            entity(&mut b, &top_ctx(d, Mat3::IDENTITY, e.handle, &[], &[]), e);
        }
    }
    b.list.dash_elements = dashes.load(std::sync::atomic::Ordering::Relaxed);
    b.list
}

/// The plot style table a build draws with: the one in `opts`, else (on screen) the layout's
/// when its page setup has "Display plot styles" on.
pub(crate) fn style_table(d: &Drawing, space: &Space, opts: &Options, plotting: bool) -> Option<std::sync::Arc<cadcraft_doc::PlotStyleTable>> {
    opts.plot_style_table.clone().or_else(|| match space {
        Space::Paper(n) if !plotting => d
            .layout(n)
            .filter(|l| l.page.show_plot_styles)
            .and_then(|l| cadcraft_doc::plot_style_table(d, &l.page.plot_style_table))
            .map(std::sync::Arc::new),
        _ => None,
    })
}

/// `opts` with a view height for relative point sizes: the extents height when none is given
/// and points draw as figures sized relative to the view.
pub(crate) fn with_point_view(d: &Drawing, space: &Space, opts: &Options) -> Options {
    let mut o = opts.clone();
    let relative = d.header.f64("PDSIZE", 0.0) <= 0.0 && point::sized(d.header.i64("PDMODE", 0));
    if !(o.view_height.is_finite() && o.view_height > 0.0) && relative {
        let ext = d.extents(space);
        o.view_height = if ext.is_empty() { 0.0 } else { ext.height().max(ext.width() * 1e-3) };
    }
    o
}

/// Build the display list for a set of loose entities (previews, rubber bands).
pub fn build_entities<'a, I: IntoIterator<Item = &'a Entity>>(d: &Drawing, ents: I, opts: &Options) -> DisplayList {
    build_entities_in_viewport(d, ents, opts, &[])
}

/// [`build_entities`] as a selection through a layout viewport that freezes the layers in
/// `frozen` sees them: what is on one of those layers is left out, as the viewport does not draw
/// it, the parts of a block reference too. Only a point on the layer Defpoints that is a part of
/// a block is kept, as the definition points of a dimension are in its block: a selection counts
/// it whatever the viewport freezes ([`cadcraft_doc::point_on_defpoints`]). Picking through the
/// viewport tests objects against this, so a part the viewport does not draw is not hit, and the
/// highlight of an object seen through the viewport is built from it.
pub fn build_entities_in_viewport<'a, I: IntoIterator<Item = &'a Entity>>(d: &Drawing, ents: I, opts: &Options, frozen: &[String]) -> DisplayList {
    build_entities_with(d, ents, opts, frozen, false, None)
}

/// [`build_entities_in_viewport`] of what can come inside `win` (drawing coordinates): the
/// objects in a block whose box can't reach `win` are left out, as for model space seen through
/// a layout viewport (#1719), while each object that is drawn is drawn whole. Inside `win` it is
/// the whole build: a test of what lies there (a pick near a point) reads only the part of a
/// huge block around it. The objects passed in are drawn whatever their box. `kept` holds the
/// boxes measured of block objects for the next call ([`crate::BlockBoxes`], which says how
/// long it may be kept).
pub fn build_entities_near<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
    win: Bounds2,
    kept: &mut crate::BlockBoxes,
) -> DisplayList {
    kept.builds += 1;
    build_entities_with(d, ents, opts, frozen, false, Some((win, kept)))
}

/// [`build_entities_in_viewport`] for a selection that asks which objects draw straight pieces
/// along a fence: curves are left out rather than drawn as their chords, and lines are taken whole
/// as picking sees them, so every polyline in the list is a run of drawn straight segments. Text is
/// left out: its strokes are not an object's edges. The object's transform, block contents, frozen
/// layers, clips and budgets are those of the selection build. Not for drawing or plotting: it
/// leaves out what those show.
pub fn build_straight_entities_in_viewport<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
) -> DisplayList {
    let opts = Options { text: false, linetypes: false, ..opts.clone() };
    build_entities_with(d, ents, &opts, frozen, true, None)
}

fn build_entities_with<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
    straight: bool,
    near: Option<(Bounds2, &mut crate::BlockBoxes)>,
) -> DisplayList {
    let ents: Vec<&Entity> = ents.into_iter().collect();
    // Only previews holding points need the model extents for relative point sizes.
    let with_view;
    let opts = if ents.iter().any(|e| matches!(e.kind, EntityKind::Point(_))) {
        with_view = with_point_view(d, &Space::Model, opts);
        &with_view
    } else {
        opts
    };
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let thinned = std::sync::atomic::AtomicUsize::new(0);
    let loops = std::sync::OnceLock::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight,
        styles: None,
        named: None,
        shared_budget: None,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        thinned: &thinned,
        max_points: MAX_DISPLAY_POINTS,
        prims: &prims,
        max_prims: MAX_DISPLAY_PRIMS,
        dashes: &dashes,
        max_dashes: MAX_DASH_ELEMENTS,
        loops: &loops,
        fade: fade.as_ref(),
        ole_keys: Default::default(),
        bounds_context: None,
    };
    let cull = near.map(|(win, kept)| crate::Cull {
        kept: Some(std::cell::RefCell::new(kept)),
        ..crate::Cull::with(d, win, &Mat3::IDENTITY, d.linetypes.iter().any(crate::decorated))
    });
    for e in ents {
        entity(&mut b, &Ctx { selecting: true, cull: cull.as_ref(), ..top_ctx(d, Mat3::IDENTITY, e.handle, frozen, &[]) }, e);
    }
    b.list
}

/// After a viewport is appended to a plot: the layers its contents carry in their handles
/// (see [`entity`]) go to [`DisplayList::prim_layers`], and the handles back to
/// [`VIEWPORT_CONTENT`]. The viewport's border was tagged when it was drawn.
///
/// Text glyphs seen through the viewport (marked in the handles' high half) keep their outline
/// primitive when it came through the clip whole; a glyph cut by the viewport edge stays
/// geometry.
fn take_viewport_layers(list: &mut DisplayList) {
    let start = list.prim_layers.len();
    for i in start..list.prims.len() {
        let Some(p) = list.prims.get(i).copied() else { break };
        list.prim_layers.push(u32::try_from(p.handle.0 & 0xFFFF_FFFF).unwrap_or(NO_LAYER));
        let bounds = Bounds2::from_points(list.points(&p).iter().copied());
        if let Some(t) = (p.handle.0 >> 32).checked_sub(1).and_then(|k| list.texts.get_mut(k as usize)) {
            let same = |a: Vec2, b: Vec2| a.dist(b) <= 1e-9 * (1.0 + a.len());
            let whole = t.prim == PlotText::NONE
                && p.kind == Kind::Tris
                && p.len == t.verts
                && same(bounds.min, t.bounds.min)
                && same(bounds.max, t.bounds.max);
            // A second piece (or a cut one) means the clip changed the glyph.
            t.prim = if whole { u32::try_from(i).unwrap_or(PlotText::NONE) } else { PlotText::CLIPPED };
        }
        if let Some(p) = list.prims.get_mut(i) {
            p.handle = VIEWPORT_CONTENT;
        }
    }
}
