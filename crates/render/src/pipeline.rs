use super::display::{DisplayList, Kind, NO_LAYER, PlotText, VIEWPORT_CONTENT};
use super::draw::entity;
use super::viewports::{MAX_VIEWPORTS, viewport};
use super::{
    Bounds2, Builder, Color, Ctx, Drawing, Entity, EntityKind, Fade, Handle, Lineweight, MAX_DASH_ELEMENTS, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS,
    Mat3, Space, Vec2, paper, pen, plotstyle, point,
};

/// Build options.
#[derive(Clone, Debug)]
pub struct Options {
    /// Chord tolerance in world units (about half a pixel at the current zoom).
    pub tolerance: f64,
    /// Two pixels in world units: shorter dashes are continuous and filled font text uses
    /// screen-size detail. Zero keeps full detail (plots and image/vector exports).
    pub min_dash: f64,
    /// Draw text (off for very coarse previews).
    pub text: bool,
    /// Draw raster pixels and their frames. Hit geometry uses the image's clipped edges instead
    /// of the display rectangles, so it leaves these out without changing IMAGEFRAME.
    pub images: bool,
    /// Draw only an image's frame and missing-pixel diagonals (the lines the renderer strokes
    /// around a picture), without its pixel rectangle. `images` implies them. A hit build asks
    /// for these alone so the drawn frame of an unlocked picture stays a target.
    pub image_frames: bool,
    /// Leave out the frame and diagonals of a picture whose position is locked: selection
    /// supplies that picture's painted boundary itself, and a frame line away from it must not
    /// become an image-only target.
    pub skip_locked_images: bool,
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
    /// The area being looked at (world units of the space being built), for on-screen builds:
    /// hatch patterns are only generated inside it. `None` = everywhere (plots, exports, picks).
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
    /// Model-space plot only: rotate the built points by this view twist (radians,
    /// counterclockwise) about `view_center`, as a model plot shows the saved view
    /// (DXF VPORT group 51). Zero (every other build) leaves the list in plan.
    pub view_twist: f64,
    /// Centre of the view-twist rotation, in the space being built.
    pub view_center: Vec2,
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
            min_dash: 0.0,
            text: true,
            images: true,
            image_frames: false,
            skip_locked_images: false,
            linetypes: true,
            fill: true,
            lineweights: false,
            view_height: 0.0,
            plot_style_table: None,
            view: None,
            skip_viewport: None,
            transparency: false,
            on_screen: false,
            cancel: None,
            view_twist: 0.0,
            view_center: Vec2::ZERO,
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
    }
}

fn build_space(d: &Drawing, space: &Space, opts: &Options, plotting: bool) -> DisplayList {
    build_space_within(d, space, opts, plotting, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, MAX_DASH_ELEMENTS)
}

/// The layers frozen in a layout's paper-space viewport (id 1), which hide the layout's own
/// objects; empty when the layout has no such viewport.
fn main_viewport_frozen(store: &cadcraft_doc::EntityStore) -> Vec<String> {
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
    let opts = &with_point_view(d, space, opts);
    let styler = style_table(d, space, opts, plotting).map(|t| plotstyle::Styler::new(d, t));
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let loops = crate::loops::BlockLoops::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting,
        straight: false,
        styles: styler.as_ref(),
        named: None,
        shared_budget: None,
        work: None,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        max_points,
        prims: &prims,
        max_prims,
        dashes: &dashes,
        max_dashes,
        loops: &loops,
        fade: fade.as_ref(),
        ole_keys: Default::default(),
    };
    if let Space::Paper(name) = space {
        b.list.sheet = paper::sheet(d, name);
    }
    if let Some(store) = d.space(space) {
        let paper = matches!(space, Space::Paper(_));
        // A layout's paper-space viewport (id 1) freezes layers for the layout's own objects, as
        // a floating viewport freezes them for the model it shows.
        let paper_frozen = if paper { main_viewport_frozen(store) } else { Vec::new() };
        #[cfg(not(target_arch = "wasm32"))]
        if !paper && !plotting && b.styles.is_none() && store.len() >= 2 * PARALLEL_CHUNK {
            build_parallel(&mut b, d, store);
            return b.list;
        }
        let mut viewports = 0usize;
        for e in store.iter() {
            if paper && let EntityKind::Viewport(vp) = &e.kind {
                if viewports < MAX_VIEWPORTS {
                    viewports += 1;
                    viewport(&mut b, d, e, vp);
                    if plotting {
                        take_viewport_layers(&mut b.list);
                    }
                }
                continue;
            }
            entity(&mut b, &top_ctx(d, Mat3::IDENTITY, e.handle, &paper_frozen, &[]), e);
        }
    }
    // A layout is drawn in paper units, so its pens become geometry now.
    if let Some(sheet) = b.list.sheet {
        pen::apply_within(&mut b.list, sheet.unit_mm, b.max_points);
    }
    twist_view(&mut b.list, opts);
    b.list
}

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

/// Top-level entities per task when a display list is built on all cores.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PARALLEL_CHUNK: usize = 256;

/// Build model space for the screen on all cores: the entities are split into chunks built
/// side by side, then joined in drawing order, so the list is the same as a one-thread build.
/// The canvas rebuilds the whole list at every 2x zoom step (in the background since zooming
/// stopped blocking the UI) and after every edit; one core made both slow on real drawings. Plots, layouts and plot styles keep the one-thread
/// path (they run once, and their pens and per-primitive layers are built along the way).
#[cfg(not(target_arch = "wasm32"))]
fn build_parallel(b: &mut Builder, d: &Drawing, store: &cadcraft_doc::EntityStore) {
    use rayon::prelude::*;
    let ents: Vec<&std::sync::Arc<Entity>> = store.iter().collect();
    let budget = std::sync::atomic::AtomicUsize::new(0);
    let (opts, plotting, straight, points, max_points, prims, max_prims, dashes, max_dashes, loops, fade) =
        (b.opts, b.plotting, b.straight, b.points, b.max_points, b.prims, b.max_prims, b.dashes, b.max_dashes, b.loops, b.fade);
    let parts: Vec<DisplayList> = ents
        .par_chunks(PARALLEL_CHUNK)
        .map(|chunk| {
            let mut part = Builder {
                list: DisplayList::default(),
                opts,
                plotting,
                straight,
                styles: None,
                named: None,
                shared_budget: Some(&budget),
                work: None,
                transparency: 0,
                own_transparency: 0,
                points,
                max_points,
                prims,
                max_prims,
                dashes,
                max_dashes,
                loops,
                fade,
                ole_keys: Default::default(),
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
    build_entities_in_viewport_work(d, ents, opts, frozen, None, false)
}

/// [`build_entities_in_viewport`] on an exact-selection allowance: the same list, but every object
/// visit, block copy, primitive point, clipped append, XCLIP region and text placement is charged
/// to `remaining` before the work it stands for. The list comes back truncated when the allowance
/// refused any part of it, and `remaining` is updated to what the build left, so a probe's later
/// work sees the debit. A whole-window or whole-polygon proof must refuse a truncated list.
pub fn build_entities_in_viewport_within<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
    remaining: &mut usize,
) -> DisplayList {
    let work = crate::work::ExactWork::new(*remaining);
    let list = build_entities_in_viewport_work(d, ents, opts, frozen, Some(&work), false);
    *remaining = work.left();
    list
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
    build_entities_in_viewport_work(d, ents, &opts, frozen, None, true)
}

/// [`build_straight_entities_in_viewport`] on an exact-selection allowance: the same straight
/// pieces, with every object visit, block visit and primitive charged to `remaining` before it
/// runs. A refused build is marked truncated and supplies no partial list as a proof.
pub fn build_straight_entities_in_viewport_within<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
    remaining: &mut usize,
) -> DisplayList {
    let opts = Options { text: false, linetypes: false, ..opts.clone() };
    let work = crate::work::ExactWork::new(*remaining);
    let list = build_entities_in_viewport_work(d, ents, &opts, frozen, Some(&work), true);
    *remaining = work.left();
    list
}

/// Whether relative point sizing needs the model's extents (no supplied view height and a
/// relative `PDSIZE` with a sized point mode).
fn point_view_needs_extents(d: &Drawing, opts: &Options) -> bool {
    let relative = d.header.f64("PDSIZE", 0.0) <= 0.0 && point::sized(d.header.i64("PDMODE", 0));
    relative && !(opts.view_height.is_finite() && opts.view_height > 0.0)
}

/// The payload an entity can make `Drawing::extents` copy or scan: its vertex, edge, text and
/// block-record lists. This only reads lengths; the budget is charged before the extents walk
/// reads or measures an entity.
fn extents_entity_payload(e: &Entity) -> usize {
    let mut work = match &e.kind {
        EntityKind::LwPolyline(p) => p.vertices.len().saturating_mul(8),
        EntityKind::Polyline3d(p) => p.points.len().saturating_mul(8),
        EntityKind::Spline(s) => s.control.len().saturating_add(s.knots.len()).saturating_mul(4),
        EntityKind::Hatch(h) => {
            h.loops.iter().fold(h.pattern_lines.len().saturating_mul(4), |n, l| n.saturating_add(l.vertices.len().saturating_mul(4)))
        }
        EntityKind::Wipeout(w) => w.boundary.len().saturating_mul(4),
        EntityKind::Text(t) => t.value.len().saturating_mul(2),
        EntityKind::MText(t) => t.contents.len().saturating_mul(2),
        EntityKind::AttDef(a) => a.tag.len().saturating_add(a.text.value.len()),
        EntityKind::Insert(i) => {
            let attribs =
                i.attribs.iter().fold(i.attribs.len().saturating_mul(16), |n, a| n.saturating_add(a.text.value.len()).saturating_add(a.tag.len()));
            attribs.saturating_add(i.block.len())
        }
        EntityKind::Dimension(dm) => dm.text.len().saturating_add(dm.overrides.len().saturating_mul(16)),
        EntityKind::MLeader(m) => {
            let leaders = m.leaders.iter().fold(0usize, |n, l| n.saturating_add(l.len().saturating_mul(4)));
            leaders.saturating_add(m.text.as_ref().map_or(0, |t| t.contents.len()))
        }
        EntityKind::Table(t) => t.col_widths.len().saturating_add(t.row_heights.len()).saturating_mul(4),
        EntityKind::Image(i) => i.clip.len().saturating_mul(4).saturating_add(i.path.len()),
        EntityKind::Unknown(u) => {
            let tags = u.tags.iter().fold(u.tags.len().saturating_mul(8), |n, t| n.saturating_add(t.value.len()));
            tags.saturating_add(u.graphics.len().saturating_mul(16))
        }
        _ => 0,
    };
    work = work.max(1);
    work
}

/// Charge the extents measurement of the space and every block definition as it is scanned.
/// A block definition's entities can be measured at each depth, so their payload is charged at
/// that bound; a huge polyline or block table is refused before `Drawing::extents` scans it.
fn point_extents_fits(d: &Drawing, space: &Space, work: &crate::work::ExactWork) -> bool {
    let depth_bound = cadcraft_doc::MAX_BLOCK_DEPTH.saturating_add(1);
    let charge = |e: &Entity| -> bool {
        let payload = extents_entity_payload(e).saturating_mul(depth_bound);
        work.spend(crate::WORK_PER_OBJECT.saturating_add(payload))
    };
    if let Some(store) = d.space(space) {
        for e in store.iter() {
            if !work.spend(crate::WORK_PER_OBJECT) || !charge(e) {
                return false;
            }
        }
    }
    for b in d.blocks.values() {
        if !work.spend(crate::WORK_PER_OBJECT) {
            return false;
        }
        for e in b.entities.iter() {
            if !work.spend(crate::WORK_PER_OBJECT) || !charge(e) {
                return false;
            }
        }
    }
    true
}

fn build_entities_in_viewport_work<'a, I: IntoIterator<Item = &'a Entity>>(
    d: &Drawing,
    ents: I,
    opts: &Options,
    frozen: &[String],
    work: Option<&crate::work::ExactWork>,
    straight: bool,
) -> DisplayList {
    // On the bounded route, pay for each candidate before retaining or inspecting it. With no
    // allowance left the iterator stops immediately instead of collecting and scanning the whole
    // space first. The unrestricted route keeps its ordinary preparation.
    let mut retained: Vec<&Entity> = Vec::new();
    let mut has_point = false;
    let mut truncated = false;
    if let Some(work) = work {
        for e in ents {
            if !work.spend(crate::WORK_PER_OBJECT) {
                truncated = true;
                break;
            }
            has_point |= matches!(e.kind, EntityKind::Point(_));
            retained.push(e);
        }
    } else {
        for e in ents {
            has_point |= matches!(e.kind, EntityKind::Point(_));
            retained.push(e);
        }
    }
    // Only previews holding points need the model extents for relative point sizes.
    let with_view;
    let opts = if has_point {
        if let Some(work) = work
            && point_view_needs_extents(d, opts)
            && !point_extents_fits(d, &Space::Model, work)
        {
            return DisplayList { truncated: true, ..Default::default() };
        }
        with_view = with_point_view(d, &Space::Model, opts);
        &with_view
    } else {
        opts
    };
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let loops = crate::loops::BlockLoops::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight,
        styles: None,
        named: None,
        shared_budget: None,
        work,
        transparency: 0,
        own_transparency: 0,
        points: &points,
        max_points: MAX_DISPLAY_POINTS,
        prims: &prims,
        max_prims: MAX_DISPLAY_PRIMS,
        dashes: &dashes,
        max_dashes: MAX_DASH_ELEMENTS,
        loops: &loops,
        fade: fade.as_ref(),
        ole_keys: Default::default(),
    };
    for e in retained {
        entity(&mut b, &Ctx { selecting: true, ..top_ctx(d, Mat3::IDENTITY, e.handle, frozen, &[]) }, e);
    }
    if truncated {
        b.list.truncated = true;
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
