use super::display::{DImage, DPrim, DisplayList, Kind, NO_LAYER, PlotText, VIEWPORT_CONTENT};
use super::draw::entity;
#[cfg(not(target_arch = "wasm32"))]
use super::pipeline::PARALLEL_CHUNK;
use super::pipeline::{Options, style_table, top_ctx, with_point_view};
use super::{
    Bounds2, Builder, Ctx, Cull, Drawing, Entity, EntityKind, Fade, Handle, MAX_BLOCK_EXPANSION, MAX_DASH_ELEMENTS, MAX_DISPLAY_POINTS,
    MAX_DISPLAY_PRIMS, Mat3, Pen, Space, Vec2, clip, paper, pen, plotstyle,
};

/// Upper bound on viewports drawn per layout (hostile files). One past it that would have drawn
/// something marks the list ([`DisplayList::left_out`]).
pub const MAX_VIEWPORTS: usize = 256;

/// A paper-space viewport: its border (as an ordinary entity) and model space seen through it.
/// Viewport id 1 is the paper-space view itself and is not drawn. A clipped viewport shows
/// model space through its clip boundary's outline (the boundary entity draws itself, so the
/// rectangle is not drawn); a viewport turned off shows only its border.
pub(crate) fn viewport(b: &mut Builder, d: &Drawing, e: &Entity, vp: &cadcraft_doc::Viewport) {
    if !viewport_shown(d, e, vp) {
        return;
    }
    let poly = viewport_clip(d, e.handle, vp);
    // Border (on the viewport's layer; that layer off or frozen hides only the border).
    if poly.is_none() {
        entity(b, &top_ctx(d, Mat3::IDENTITY, e.handle, &[], &[]), e);
    }
    if b.opts.skip_viewport == Some(e.handle) {
        return;
    }
    let unit_mm = paper::unit_mm_of(d, e.handle);
    match &poly {
        Some(p) => {
            contents(b, d, (e.handle, vp), p.bounds(), &Clip::Poly(p), unit_mm, false);
        }
        None => {
            if let Some(rect) = viewport_rect(vp) {
                contents(b, d, (e.handle, vp), rect, &Clip::Rect(rect), unit_mm, false);
            }
        }
    }
}

/// Whether a viewport draws anything: id 1 is the paper-space view itself, and a hidden viewport
/// shows neither its border nor its contents, unless a drawing view names it: then it shows its
/// contents, without the border ([`Drawing::viewport_displays`]). A viewport whose own layer is frozen still shows
/// model space (#4610): freezing the viewports' layer is how sheets hide the borders.
pub(crate) fn viewport_shown(d: &Drawing, e: &Entity, vp: &cadcraft_doc::Viewport) -> bool {
    vp.id != 1 && !d.is_hidden_object(e.handle) && d.viewport_displays(e)
}

/// A viewport's rectangle on paper; `None` for an unusable size or centre.
fn viewport_rect(vp: &cadcraft_doc::Viewport) -> Option<Bounds2> {
    let center = vp.center.xy();
    let ok = |v: f64| v.is_finite() && v > 0.0;
    (ok(vp.width) && ok(vp.height) && center.is_finite()).then(|| {
        let half = Vec2::new(vp.width / 2.0, vp.height / 2.0);
        Bounds2::new(center - half, center + half)
    })
}

/// Whether a viewport's size, centre, view and scale are usable: without them it shows no model space.
pub(crate) fn views_model(vp: &cadcraft_doc::Viewport) -> bool {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    ok(vp.width) && ok(vp.height) && ok(vp.view_height) && vp.center.xy().is_finite() && vp.view_center.is_finite() && ok(vp.scale())
}

/// Model space seen through the layout viewport `handle` of `space`, in paper units, clipped to
/// `area` (paper units) instead of to the viewport: what [`build`] draws inside that viewport,
/// over an area the caller chooses. The canvas builds the active viewport this way for an area
/// around it and draws it clipped to the viewport, so panning and zooming inside it moves the
/// geometry instead of rebuilding the layout (see [`Options::skip_viewport`]). Empty when the
/// viewport shows nothing.
pub fn viewport_content(d: &Drawing, space: &Space, handle: Handle, area: Bounds2, opts: &Options) -> DisplayList {
    build_viewport_content(d, space, handle, area, opts, false).list
}

/// A viewport's model-space display list with the extra pick targets that draw nothing of their
/// own: blank MTEXT pick frames that are covered by the built area (#2810).
#[derive(Default)]
pub struct ViewportContent {
    /// The model-space content in paper units, clipped to the requested area.
    pub list: DisplayList,
    /// Blank MTEXT handles whose width-by-height pick frames lie in the requested area (#2810).
    pub pick_handles: Vec<Handle>,
}

/// [`viewport_content`] with every primitive carrying the handle of the model entity that drew
/// it, plus the handles of blank MTEXT pick frames in the built area, for the canvas to constrain
/// screen-derived picks to installed geometry.
pub fn viewport_content_with_handles(d: &Drawing, space: &Space, handle: Handle, area: Bounds2, opts: &Options) -> ViewportContent {
    build_viewport_content(d, space, handle, area, opts, true)
}

/// Build viewport `handle`'s model-space content over `area`, tagging primitives and collecting
/// blank MTEXT pick frames when `by_entity` is set.
fn build_viewport_content(d: &Drawing, space: &Space, handle: Handle, area: Bounds2, opts: &Options, by_entity: bool) -> ViewportContent {
    let Some(e) = d.space(space).and_then(|s| s.get(handle)) else { return ViewportContent::default() };
    let EntityKind::Viewport(vp) = &e.kind else { return ViewportContent::default() };
    if !viewport_shown(d, e, vp) || area.is_empty() || !(area.min.is_finite() && area.max.is_finite()) {
        return ViewportContent::default();
    }
    let opts = &with_point_view(d, space, opts);
    let styler = style_table(d, space, opts, false).map(|t| plotstyle::Styler::new(d, t));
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
        styles: styler.as_ref(),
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
    };
    let pick_handles = contents(&mut b, d, (handle, vp), area, &Clip::Rect(area), paper::unit_mm_of(d, handle), by_entity);
    ViewportContent { list: b.list, pick_handles }
}

/// Model space seen through viewport `handle` (`vp`), in paper units, appended to `b`'s list
/// clipped to `clip`; `area` (the clip's bounds on paper) picks the model objects to draw, and the
/// objects inside blocks: those that cannot reach it are not built (#1719).
pub(crate) fn contents(
    b: &mut Builder,
    d: &Drawing,
    (handle, vp): (Handle, &cadcraft_doc::Viewport),
    area: Bounds2,
    clip: &Clip,
    unit_mm: f64,
    by_entity: bool,
) -> Vec<Handle> {
    if !vp.on || b.opts.cancelled() {
        return Vec::new();
    }
    // A spent build draws nothing more: once its list says objects are left out, the model is not
    // scanned (and its objects' bounds worked out) for nothing. A build spent by a list filled
    // exactly has left nothing out yet, and a list truncated only by the dash budget has not
    // either (its runs were drawn continuous): the scan still marks the list for the contents it
    // can't draw.
    if b.spent() && b.list.left_out {
        return Vec::new();
    }
    // The block budget is spent and the list says so: nothing is left to mark, so the later
    // viewports return before working out their per-viewport copy of the drawing.
    if b.list.expanded >= MAX_BLOCK_EXPANSION && b.list.left_out {
        return Vec::new();
    }
    if !views_model(vp) {
        return Vec::new();
    }
    let s = vp.scale();
    // A viewport some drawing view names shows only its own views; one that none names, such as
    // a viewport made or copied later, shows them all.
    let views_of = d.viewport_has_views(handle).then_some(handle);
    // The layers with the properties AutoCAD's VP overrides give them in this viewport.
    let seen_through = cadcraft_doc::vp_layers::seen_through(d, handle);
    let d = seen_through.as_ref().unwrap_or(d);
    // Model space scaled onto the sheet and turned by the viewport's view twist.
    let xf = vp.model_to_paper_matrix();
    let mut pick_handles: Vec<Handle> = Vec::new();
    // The model box the area covers (turned, with a twist), with slack: entity bounds are
    // approximate (text, dimensions).
    let mbox = Bounds2::from_points(area.corners().map(|p| vp.paper_to_model(p)));
    let win = mbox.expand(mbox.width().max(mbox.height()) * 0.05);
    // Block contents are culled to the same window, on paper: the model box of a viewport far from
    // the origin can lose its size to rounding (both x edges of a 1 x 1 area at 1e16 are 1e16), and
    // the window mapped back then misses what the clip would keep. A window that does not cover
    // the area when mapped back culls nothing.
    let cull_win = if Bounds2::from_points(win.corners().map(|c| xf.apply(c))).contains_box(&area) { win } else { Bounds2::EMPTY };
    // The annotation scale model space is drawn at here, as `draw` takes it from the transform.
    let view = 1.0 / xf.scale_factor().max(1e-12);
    // Whether any linetype of the drawing is decorated: the same for every chunk of the build.
    let decorated = d.linetypes.iter().any(crate::decorated);
    // The block budget is spent: nothing more is built. A viewport with model objects in its window
    // marks the list, as a visit past the budget would have (a budget used up exactly has not
    // yet); one that shows none of them leaves nothing out. Objects are matched by their box, so a
    // viewport whose only objects are hidden (their visibility flag, HIDEOBJECTS or ISOLATEOBJECTS,
    // or an off, frozen or viewport-frozen layer) or not drawn anyway (see `would_draw`) leaves
    // nothing out. Once the list says so the later viewports do not scan again (they return at the
    // top, before the drawing is copied for the viewport): the scan could only set what is already
    // set. The checks that read no geometry go first, and a cancelled build (its list is
    // discarded) stops the scan.
    if b.list.expanded >= MAX_BLOCK_EXPANSION {
        let cull = Cull::with(d, cull_win, &xf, decorated);
        let c = content_ctx(d, vp, xf, 1.0, &cull);
        let mut model = d.model.iter().take_while(|_| !b.opts.cancelled());
        if model.any(|me| !d.is_hidden_object(me.handle) && crate::draw::would_draw(&c, me, b) && seen(&cull, me, &win, view)) {
            b.list.truncated = true;
            b.list.left_out = true;
        }
        return Vec::new();
    }
    // PSLTSCALE on: model-space dashes are scaled so they measure the same on paper as in
    // paper space, whatever the viewport scale.
    let lt_factor = if d.header.i64("PSLTSCALE", 1) != 0 { 1.0 / s } else { 1.0 };
    // One expansion budget for the whole build: seed it with what the enclosing list has already
    // spent so a viewport's contents cannot start over with a fresh allowance and exceed the
    // documented limit (CWE-400). Both the serial sub-builder and the parallel chunks share it.
    let budget = std::sync::atomic::AtomicUsize::new(b.list.expanded);
    // In a plotted viewport, relative POINT diameters use half its paper height as
    // their percentage basis (#4382), not the layout's extents. POINT drawing already
    // compensates for the model-to-paper transform. Leave on-screen sizing alone.
    let plot_opts = b.plotting.then(|| Options { view_height: vp.height * 0.5, ..b.opts.clone() });
    let mut sub = Builder {
        list: DisplayList::default(),
        opts: plot_opts.as_ref().unwrap_or(b.opts),
        plotting: b.plotting,
        straight: b.straight,
        styles: b.styles,
        named: None,
        shared_budget: Some(&budget),
        transparency: 0,
        own_transparency: 0,
        points: b.points,
        thinned: b.thinned,
        max_points: b.max_points,
        prims: b.prims,
        max_prims: b.max_prims,
        dashes: b.dashes,
        max_dashes: b.max_dashes,
        loops: b.loops,
        fade: b.fade,
        ole_keys: b.ole_keys.clone(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let parallel = !b.plotting && b.styles.is_none() && d.model.len() >= 2 * PARALLEL_CHUNK;
    #[cfg(target_arch = "wasm32")]
    let parallel = false;
    if parallel {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // As `build_parallel`: chunks built side by side, joined in drawing order.
            use rayon::prelude::*;
            let ents: Vec<&std::sync::Arc<Entity>> = d.model.iter().collect();
            let (opts, straight, points, thinned, max_points, prims, max_prims, dashes, max_dashes, loops, fade) =
                (b.opts, b.straight, b.points, b.thinned, b.max_points, b.prims, b.max_prims, b.dashes, b.max_dashes, b.loops, b.fade);
            let parts: Vec<(DisplayList, Vec<Handle>)> = ents
                .par_chunks(PARALLEL_CHUNK)
                .map(|chunk| {
                    let mut part = Builder {
                        list: DisplayList::default(),
                        opts,
                        plotting: false,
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
                    };
                    let mut picks = Vec::new();
                    // Each thread culls to the same window with block bounds of its own.
                    let cull = Cull::with(d, cull_win, &xf, decorated);
                    let c = Ctx { views_of, ..content_ctx(d, vp, xf, lt_factor, &cull) };
                    for me in chunk {
                        if opts.cancelled() {
                            break;
                        }
                        if by_entity && blank_pick_in_area(d, me, view, &xf, &area) {
                            picks.push(me.handle);
                        }
                        if seen(&cull, me, &win, view) {
                            let before = part.list.prims.len();
                            entity(&mut part, &c, me);
                            if by_entity {
                                for p in &mut part.list.prims[before..] {
                                    p.handle = me.handle;
                                }
                            }
                        }
                    }
                    (part.list, picks)
                })
                .collect();
            let (lists, picks): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
            sub.join(lists);
            for chunk in picks {
                pick_handles.extend(chunk);
            }
        }
    } else {
        let cull = Cull::with(d, cull_win, &xf, decorated);
        let c = Ctx { views_of, ..content_ctx(d, vp, xf, lt_factor, &cull) };
        for me in d.model.iter() {
            if b.opts.cancelled() {
                return Vec::new();
            }
            if by_entity && blank_pick_in_area(d, me, view, &xf, &area) {
                pick_handles.push(me.handle);
            }
            if seen(&cull, me, &win, view) {
                let before = sub.list.prims.len();
                entity(&mut sub, &c, me);
                if by_entity {
                    for p in &mut sub.list.prims[before..] {
                        p.handle = me.handle;
                    }
                }
            }
        }
    }
    // Plotted text glyphs move to the layout's list; their outlines carry the glyph's index there
    // in their handle's high half until clipped (see `take_viewport_layers`).
    for t in std::mem::take(&mut sub.list.texts) {
        let k = b.list.texts.len() as u64 + 1;
        if let Some(p) = sub.list.prims.get_mut(t.prim as usize)
            && k < u64::from(u32::MAX)
        {
            p.handle = Handle(p.handle.0 | (k << 32));
            b.list.texts.push(PlotText { prim: PlotText::NONE, ..t });
        }
    }
    // The contents are in paper units now: their pens are drawn and they are clipped into the
    // layout's list.
    let limits = b.limits();
    let fits = append_styled(&mut b.list, &mut sub.list, unit_mm * b.opts.plot_scale, clip, limits, b.opts);
    b.list.expanded = b.list.expanded.saturating_add(sub.list.expanded);
    b.list.truncated |= sub.list.truncated;
    b.list.left_out |= sub.list.left_out;
    b.list.undashed = b.list.undashed.saturating_add(sub.list.undashed);
    if !fits {
        b.spend();
    }
    pick_handles
}

/// Whether top-level entity `me` is a blank MTEXT (or a multileader with blank MTEXT content) whose
/// pick frame lies in the viewport's built paper `area`. Such an object draws no primitives, but
/// picking keeps its width-by-height frame (#2810), so its handle must travel with the installed
/// content list.
fn blank_pick_in_area(d: &Drawing, me: &Entity, view: f64, xf: &Mat3, area: &Bounds2) -> bool {
    if !matches!(me.kind, EntityKind::MText(_) | EntityKind::MLeader(_)) {
        return false;
    }
    let Some(frame) = d.blank_mtext_box_in(me, Some(view)) else { return false };
    Bounds2::from_points(frame.corners().map(|p| xf.apply(p))).intersects(area)
}

/// The context model space is drawn with through `vp`: transform `xf` onto the sheet, the
/// viewport's layer overrides, linetype factor `lt_factor`, block contents culled by `cull`.
fn content_ctx<'a>(d: &'a Drawing, vp: &'a cadcraft_doc::Viewport, xf: Mat3, lt_factor: f64, cull: &'a Cull<'a>) -> Ctx<'a> {
    Ctx { lt_factor, cull: Some(cull), ..top_ctx(d, xf, VIEWPORT_CONTENT, &vp.frozen_layers, &vp.layer_colors) }
}

/// Whether model-space object `me` may show in model window `win` (`cull` measures it), drawn at
/// annotation scale `view`: never a viewport, always a ray or construction line and a dimension
/// drawn from its definition whose text can stand past its box
/// ([`crate::dimension_past_its_box`], as selection measures), otherwise when its box reaches the
/// window or isn't known, or for a block reference when what such dimensions in its blocks draw
/// past that box reaches it ([`crate::dimension_room`]).
fn seen(cull: &Cull, me: &Entity, win: &Bounds2, view: f64) -> bool {
    if matches!(me.kind, EntityKind::Viewport(_)) {
        return false;
    }
    if matches!(me.kind, EntityKind::Ray(_) | EntityKind::XLine(_)) {
        return true;
    }
    if matches!(me.kind, EntityKind::Dimension(_)) && crate::dimension_past_its_box(cull.d, me, || shown_at(cull.d, me, view)).is_some() {
        return true;
    }
    let eb = cull.bounds(me, 0);
    eb.is_empty() || eb.intersects(win) || reference_room(cull, me, view).intersects(win)
}

/// What the dimensions in the blocks of top-level block reference `me` draw past its box
/// ([`crate::dimension_room`]), with the reference as it draws at annotation scale `view`; empty
/// for any other object.
fn reference_room(cull: &Cull, me: &Entity, view: f64) -> Bounds2 {
    let EntityKind::Insert(stored) = &me.kind else { return Bounds2::EMPTY };
    let shown = cadcraft_doc::is_annotative(me).then(|| shown_at(cull.d, me, view));
    let ins = match &shown {
        Some(EntityKind::Insert(scaled)) => scaled,
        Some(_) => return Bounds2::EMPTY,
        None => stored,
    };
    crate::dimension_room(cull.d, ins, false, &mut cull.room.borrow_mut())
}

/// Top-level object `e` of `d` as it draws at annotation scale `view` (as `draw` scales it in a
/// viewport).
fn shown_at(d: &Drawing, e: &Entity, view: f64) -> EntityKind {
    match cadcraft_doc::anno_draw(e, view, d.anno_all_visible()) {
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => d.anno_placed(e, factor, by).kind,
        _ => e.kind.clone(),
    }
}

/// Append viewport contents `src` (in paper units, with their plot style pens) to `dst`, clipped
/// to `clip` within `limits`; false once a piece did not fit, as [`append_clipped`].
///
/// The pens are drawn before clipping, so a viewport edge gets no line end of its own, and within
/// the room `dst` has left rather than the build's whole limit: outlines that fit the contents'
/// own list but not the layout's would stop the append part-way and spend the build, leaving out
/// contents and layout objects whose plain lines fit. Clipping can still make an outline larger
/// (a triangle cut by an edge becomes two), so outlines that fit before it can take the room of
/// the plain contents after them. The append then starts again: each outline, clipped, replaces
/// its line or fill only when it fits whole in the room the plain contents after it leave, and
/// one that doesn't keeps its plain line or fill and marks the list. (Unlike the first pass,
/// which stops at the first outline that doesn't fit, a later outline that fits is still drawn.)
/// It starts again too when an outline was cut short where the list still had room (at an
/// outline clip's own ceiling): the line or fill would be drawn only in part, though it fits
/// whole without its style. An ordinary fill cut there is marked and the append goes on.
///
/// Both passes share the list's pattern cells ([`pen::MAX_PATTERN_CELLS`]), and a build cancelled
/// (`opts`) by the end of the first pass doesn't start again: its list is discarded.
///
/// A fill cut to an outline examines at most [`clip::MAX_CLIP_PAIRS`] pairs. Once one is stopped
/// there, the fills after it in the same sweep over the contents examine none. The sweeps are the
/// first pass and, starting again, the measure, the plain clips and the outline clips. Each starts
/// with whole budgets, so a fill stopped in the first pass takes none from starting again, nor an
/// outline stopped from the plain fills.
fn append_styled(dst: &mut DisplayList, src: &mut DisplayList, unit_mm: f64, clip: &Clip, limits: Limits, opts: &Options) -> bool {
    append_styled_spending(dst, src, unit_mm, clip, limits, opts, clip::MAX_CLIP_PAIRS)
}

/// [`append_styled`] with `sweep` pairs for each fill, in place of [`clip::MAX_CLIP_PAIRS`].
fn append_styled_spending(
    dst: &mut DisplayList,
    src: &mut DisplayList,
    unit_mm: f64,
    clip: &Clip,
    limits: Limits,
    opts: &Options,
    sweep: usize,
) -> bool {
    let pens = std::mem::take(&mut src.pens);
    let (truncated, left_out) = (src.truncated, src.left_out);
    let mut budget = pen::MAX_PATTERN_CELLS;
    let mut pairs = sweep;
    let replaced = pen::apply_pens(src, &pens, unit_mm, limits.points.saturating_sub(held(dst)), &mut budget);
    #[cfg(test)]
    tests::WORK.with(|w| w.set(tests::Work { cells: w.get().cells + (pen::MAX_PATTERN_CELLS - budget), ..w.get() }));
    let mark = Mark::of(dst);
    // As `append_clipped`, noting whether an outline (a primitive `apply_pens` replaced) was cut.
    let mut outlines = replaced.iter().map(|(i, _)| *i).peekable();
    let mut outline_cut = false;
    let fits = src.prims.iter().enumerate().all(|(i, p)| {
        let outline = outlines.next_if_eq(&i).is_some();
        let before = std::mem::replace(&mut dst.truncated, false);
        let fits = clip_prim(dst, src, p, clip, limits, &mut pairs);
        outline_cut |= outline && dst.truncated;
        dst.truncated |= before;
        fits
    });
    if fits && !outline_cut {
        return true;
    }
    if replaced.is_empty() {
        // No outline was made: the plain contents don't fit.
        return false;
    }
    if opts.cancelled() {
        return fits;
    }
    mark.restore(dst);
    for (i, p) in replaced {
        if let Some(q) = src.prims.get_mut(i) {
            *q = p;
        }
    }
    (src.truncated, src.left_out) = (truncated, left_out);
    // The size of each primitive clipped as it is (points, pieces), summed from the last: the room
    // the plain contents after a primitive take. They are measured only while they fit in the
    // room `dst` has: each primitive is clipped within what is left of it, so its clip stops where
    // that ends. Once one doesn't fit, no outline before it has room (nor when it is a fill cut at
    // an outline clip's own ceiling that leaves less room than a triangle takes): the sizes before
    // it are set over the room (`OVER`) without clipping, and so building, those primitives; nor
    // is their pen geometry made below.
    const OVER: (usize, usize) = (usize::MAX, usize::MAX);
    let mut after = vec![OVER; src.prims.len()];
    after.push((0, 0));
    let free = Limits { points: limits.points.saturating_sub(held(dst)), prims: limits.prims.saturating_sub(dst.prims.len()) };
    let (mut points_after, mut pieces_after) = (0usize, 0usize);
    let mut pairs = sweep;
    for (i, p) in src.prims.iter().enumerate().rev() {
        let mut one = DisplayList::default();
        let room = Limits { points: free.points.saturating_sub(points_after), prims: free.prims.saturating_sub(pieces_after) };
        let fits = clip_prim(&mut one, src, p, clip, room, &mut pairs);
        #[cfg(test)]
        tests::WORK.with(|w| w.set(tests::Work { measured: w.get().measured + 1, pieces: w.get().pieces + one.prims.len(), ..w.get() }));
        if !fits {
            break;
        }
        points_after = points_after.saturating_add(held(&one));
        pieces_after = pieces_after.saturating_add(one.prims.len());
        if let Some(a) = after.get_mut(i) {
            *a = (points_after, pieces_after);
        }
    }
    let (mut pairs, mut outline_pairs) = (sweep, sweep);
    for (i, p) in src.prims.iter().enumerate() {
        // The room the plain contents after this primitive leave: its outline must fit in it.
        let (points, pieces) = after.get(i + 1).copied().unwrap_or_default();
        let room = Limits {
            points: limits.points.saturating_sub(held(dst)).saturating_sub(points),
            prims: limits.prims.saturating_sub(dst.prims.len()).saturating_sub(pieces),
        };
        let shaped = pens.get(i).filter(|pen| pen::shapes(p, pen));
        if shaped.is_some() && (points, pieces) == OVER {
            // The plain contents after it don't fit: it keeps its plain line or fill, marked.
            (dst.truncated, dst.left_out) = (true, true);
        } else if let Some(out) = shaped.and_then(|pen| {
            #[cfg(test)]
            let left = budget;
            let out = pen::geometry(src, p, pen, unit_mm, &mut budget, room.points);
            #[cfg(test)]
            tests::WORK.with(|w| {
                w.set(tests::Work { walked: w.get().walked + src.points(p).len(), cells: w.get().cells + (left - budget), ..w.get() });
            });
            // Past the pattern cells the fill stays solid, marked, as in `pen::apply_pens`.
            if matches!(out, Err(pen::Refused::Cells)) {
                (dst.truncated, dst.left_out) = (true, true);
            }
            out.ok()
        }) {
            #[cfg(test)]
            tests::WORK.with(|w| w.set(tests::Work { outline: w.get().outline + out.pts.len(), ..w.get() }));
            match clipped_outline(p, out, clip, room, &mut outline_pairs) {
                Some(cut) => {
                    if !cut.prims.iter().all(|q| push_raw(dst, q, q.kind, cut.points(q), limits)) {
                        return false;
                    }
                    continue;
                }
                None => (dst.truncated, dst.left_out) = (true, true),
            }
        }
        if !clip_prim(dst, src, p, clip, limits, &mut pairs) {
            return false;
        }
    }
    true
}

/// The pen geometry `out` of primitive `p` (see [`pen::geometry`]) clipped to `clip`, or `None`
/// when it doesn't fit whole: made only in part, or clipped larger than `room` holds (or cut
/// short by the clip's own ceiling).
fn clipped_outline(p: &DPrim, out: pen::Out, clip: &Clip, room: Limits, pairs: &mut usize) -> Option<DisplayList> {
    if out.full {
        return None;
    }
    let len = u32::try_from(out.pts.len()).ok()?;
    let outline = DisplayList { tris: out.pts, ..DisplayList::default() };
    let q = DPrim { kind: Kind::Tris, start: 0, len, lw: 0.0, ..*p };
    let mut cut = DisplayList::default();
    // A clip that leaves anything out marks `cut`.
    clip_prim(&mut cut, &outline, &q, clip, room, pairs);
    (!cut.truncated).then_some(cut)
}

/// The points `list` holds: polyline vertices and triangle corners.
fn held(list: &DisplayList) -> usize {
    list.verts.len().saturating_add(list.tris.len())
}

/// How far a list was filled, to take back what [`append_clipped`] appended to it after.
struct Mark {
    prims: usize,
    verts: usize,
    tris: usize,
    images: usize,
    bounds: Bounds2,
    truncated: bool,
    left_out: bool,
}

impl Mark {
    fn of(list: &DisplayList) -> Mark {
        Mark {
            prims: list.prims.len(),
            verts: list.verts.len(),
            tris: list.tris.len(),
            images: list.images.len(),
            bounds: list.bounds,
            truncated: list.truncated,
            left_out: list.left_out,
        }
    }
    fn restore(&self, list: &mut DisplayList) {
        list.prims.truncate(self.prims);
        list.verts.truncate(self.verts);
        list.truncate_curves(self.verts);
        list.tris.truncate(self.tris);
        list.images.truncate(self.images);
        list.bounds = self.bounds;
        list.truncated = self.truncated;
        list.left_out = self.left_out;
    }
}

/// The clip region of a clipped viewport: the outline of its clip boundary entity, when that
/// is a closed shape in the drawing. `None` for a rectangular viewport (or a dangling,
/// unusable or self-referencing boundary, which falls back to the rectangle).
pub fn viewport_clip(d: &Drawing, handle: Handle, vp: &cadcraft_doc::Viewport) -> Option<clip::PolyClip> {
    let h = vp.clip.filter(|h| *h != handle)?;
    let be = d.entity(h)?;
    clip::PolyClip::new(&clip::boundary_polygon(&be.kind)?)
}

/// `list` clipped to `clip` (a clipped viewport's outline in the list's own units), for a list
/// drawn inside a clipped viewport apart from its contents. It says what `list` left out
/// (`truncated`, `left_out`, `undashed`) and counts its block copies, as viewport contents do.
pub fn clip_list(list: &DisplayList, clip: &clip::PolyClip) -> DisplayList {
    let mut out = DisplayList {
        truncated: list.truncated,
        left_out: list.left_out,
        undashed: list.undashed,
        expanded: list.expanded,
        ..DisplayList::default()
    };
    append_clipped(&mut out, list, &Clip::Poly(clip), Limits::BUILD);
    out
}

/// What one display list may hold. Clipping can cut one primitive into many pieces, each with
/// points of its own where it crosses the clip, and the build's budgets count the primitive, not
/// its pieces: the pieces appended to a list stop at these limits, which mark it truncated, and
/// what the build draws into a list afterwards checks them too.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub points: usize,
    pub prims: usize,
}

impl Limits {
    /// A build's own limits: [`MAX_DISPLAY_POINTS`] and [`MAX_DISPLAY_PRIMS`].
    const BUILD: Limits = Limits { points: MAX_DISPLAY_POINTS, prims: MAX_DISPLAY_PRIMS };

    /// Whether `list` has room for one more primitive of `n` points; when it has none, the list
    /// is marked truncated.
    pub(crate) fn room(self, list: &mut DisplayList, n: usize) -> bool {
        let ok = list.prims.len() < self.prims && list.verts.len().saturating_add(list.tris.len()).saturating_add(n) <= self.points;
        if !ok {
            list.truncated = true;
            list.left_out = true;
        }
        ok
    }

    /// The room `list` has left: what a clip appending to it may produce.
    fn left(self, list: &DisplayList) -> clip::Cap {
        let pieces = self.prims.saturating_sub(list.prims.len());
        let points = if pieces == 0 { 0 } else { self.points.saturating_sub(list.verts.len().saturating_add(list.tris.len())) };
        clip::Cap { points, pieces }
    }
}

/// `whole`, marking `list` truncated when it is false (a clip stopped at the room `list` had).
fn whole(list: &mut DisplayList, whole: bool) -> bool {
    if !whole {
        list.truncated = true;
        list.left_out = true;
    }
    whole
}

/// What viewport contents are clipped to.
pub(crate) enum Clip<'a> {
    /// The viewport rectangle (the fast path).
    Rect(Bounds2),
    /// A clip boundary's outline.
    Poly(&'a clip::PolyClip),
    /// Outside a clip boundary's outline (an inverted XCLIP).
    Outside(&'a clip::PolyClip),
}

/// Append `src` to `dst`, clipped to `clip`, within `limits`; false once a piece did not fit
/// (`dst` is then marked truncated and nothing after that piece is appended). Each of its fills cut
/// to an outline examines at most [`clip::MAX_CLIP_PAIRS`] pairs, until one is stopped there: the
/// fills after it examine none.
pub(crate) fn append_clipped(dst: &mut DisplayList, src: &DisplayList, clip: &Clip, limits: Limits) -> bool {
    let mut pairs = clip::MAX_CLIP_PAIRS;
    append_clipped_spending(dst, src, clip, limits, &mut pairs)
}

/// [`append_clipped`] with `pairs`, the (triangle, region triangle) pairs each of its fills cut to
/// an outline may examine; a fill stopped there leaves 0.
pub(crate) fn append_clipped_spending(dst: &mut DisplayList, src: &DisplayList, clip: &Clip, limits: Limits, pairs: &mut usize) -> bool {
    src.prims.iter().all(|p| clip_prim(dst, src, p, clip, limits, pairs))
}

/// Append `src` to `dst` clipped to `clip` within `limits`, keeping each primitive's plot style
/// pen and, for a glyph that the clip leaves whole, its plotted text (an XCLIP-clipped block
/// reference); false once a piece did not fit, and with outline clip pairs for its fills as
/// [`append_clipped`].
pub(crate) fn append_clipped_keep(dst: &mut DisplayList, src: &DisplayList, clip: &Clip, limits: Limits) -> bool {
    let texts: std::collections::HashMap<usize, &PlotText> =
        src.texts.iter().filter(|t| t.prim != PlotText::NONE && t.prim != PlotText::CLIPPED).map(|t| (t.prim as usize, t)).collect();
    let mut pairs = clip::MAX_CLIP_PAIRS;
    for (i, p) in src.prims.iter().enumerate() {
        let first = dst.prims.len();
        let fits = clip_prim(dst, src, p, clip, limits, &mut pairs);
        // Each piece keeps its source's layer (block contents not on layer 0 keep theirs).
        if let Some(layer) = src.prim_layers.get(i).copied() {
            for k in first..dst.prims.len() {
                dst.prim_layers.resize(k, NO_LAYER);
                dst.prim_layers.push(layer);
            }
        }
        if let Some(pen) = src.pens.get(i).copied().filter(|pen| !pen.is_object()) {
            for k in first..dst.prims.len() {
                dst.pens.resize(k, Pen::default());
                dst.pens.push(pen);
            }
        }
        if dst.prims.len() == first + 1
            && let (Some(q), Some(t)) = (dst.prims.get(first), texts.get(&i))
            && q.kind == p.kind
            && dst.points(q) == src.points(p)
            && let Ok(prim) = u32::try_from(first)
        {
            dst.texts.push(PlotText { prim, ..(**t).clone() });
        }
        if !fits {
            return false;
        }
    }
    true
}

/// Append primitive `p` of `src` to `dst`, clipped to `clip`, within `limits`; false when a piece
/// did not fit (the pieces after it are not appended). `pairs` is how many (triangle, region
/// triangle) pairs a fill cut to an outline may examine. A fill stopped there sets it to 0, so the
/// fills the caller passes it on to examine none.
///
/// Lines and fills are clipped within the room `dst` has left, since a clip can make far more
/// points than `p` has: the pieces, or the triangles, that fit are appended and the rest is left
/// out, without building it first.
fn clip_prim(dst: &mut DisplayList, src: &DisplayList, p: &DPrim, clip: &Clip, limits: Limits, pairs: &mut usize) -> bool {
    let pts = src.points(p);
    let cap = limits.left(dst);
    let pieces = |dst: &mut DisplayList, (cut, all): (Vec<Vec<Vec2>>, bool)| {
        let at = dst.verts.len();
        let fits = cut.iter().all(|piece| push_raw(dst, p, Kind::Polyline, piece, limits)) && whole(dst, all);
        // A run that comes through the clip whole keeps its true shape.
        if fits && cut.len() == 1 {
            dst.carry_curve(src, p, at);
        }
        fits
    };
    // A fill clip stops where the room `dst` has left ends, or with room left at an outline
    // clip's own ceilings ([`clip::MAX_OUTLINE_FILL_POINTS`] points, or the triangle pairs it may
    // examine). Both mark the list; only the first stops what comes after.
    let fill = |dst: &mut DisplayList, (cut, all): (Vec<Vec2>, bool)| {
        let room = cut.len().saturating_add(3) <= cap.points;
        push_raw(dst, p, p.kind, &cut, limits) && (whole(dst, all) || room)
    };
    match (p.kind, clip) {
        (Kind::Polyline, Clip::Rect(rect)) => pieces(dst, clip::clip_polyline_within(pts, rect, cap)),
        (Kind::Polyline, Clip::Poly(c)) => pieces(dst, c.clip_polyline_within(pts, cap)),
        (Kind::Polyline, Clip::Outside(c)) => pieces(dst, c.clip_polyline_outside_within(pts, cap)),
        (Kind::Tris | Kind::Mask, Clip::Rect(rect)) => fill(dst, clip::clip_triangles_within(pts, rect, cap.points)),
        (Kind::Tris | Kind::Mask, Clip::Poly(c)) => {
            // Cut against region triangles that stop short: drawn as far as they reach (#3636).
            let leaves_out = c.may_leave_out(pts);
            dst.truncated |= leaves_out;
            dst.left_out |= leaves_out;
            let mut own = *pairs;
            let (cut, all) = c.clip_triangles_spending(pts, cap.points, &mut own);
            // Stopped by the pair ceiling, not the point limit: the fills after it get none.
            if !all && own < c.pairs_per_triangle() {
                *pairs = 0;
            }
            fill(dst, (cut, all))
        }
        (Kind::Tris | Kind::Mask, Clip::Outside(c)) => fill(dst, c.clip_triangles_outside_within(pts, cap.points)),
        (Kind::Point, _) => {
            let inside = |q: Vec2| match clip {
                Clip::Rect(rect) => rect.contains(q),
                Clip::Poly(c) => c.contains(q),
                Clip::Outside(c) => !c.contains(q),
            };
            match pts.first() {
                Some(q) if inside(*q) => push_raw(dst, p, Kind::Point, &[*q], limits),
                _ => true,
            }
        }
        (Kind::Image { index }, _) => match src.images.get(index as usize) {
            Some(img) => push_clipped_image(dst, p, img, pts, clip, limits),
            None => true,
        },
        (Kind::Infinite { ray }, _) => {
            let (Some(base), Some(dir)) = (pts.first(), pts.get(1)) else { return true };
            match clip {
                Clip::Rect(rect) => match clip::clip_infinite(*base, *dir, ray, rect) {
                    Some((a, c)) => push_raw(dst, p, Kind::Polyline, &[a, c], limits),
                    None => true,
                },
                // A line or ray has two points: its pieces are at most one per outline edge.
                Clip::Poly(c) => pieces(dst, (c.clip_infinite(*base, *dir, ray), true)),
                Clip::Outside(c) => pieces(dst, (c.clip_infinite_outside(*base, *dir, ray), true)),
            }
        }
    }
}

/// Append image `img` (primitive `p`, corners `corners`) to `dst`, to be cut to `clip` when it
/// is drawn: the picture is not cut here, the outline is added to those it carries. False when
/// it did not fit.
fn push_clipped_image(dst: &mut DisplayList, p: &DPrim, img: &DImage, corners: &[Vec2], clip: &Clip, limits: Limits) -> bool {
    let (outline, area) = match clip {
        Clip::Rect(rect) => (vec![rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)], *rect),
        Clip::Poly(c) => (c.polygon().to_vec(), c.bounds()),
        // An image can only be cut to the inside of an outline: under an inverted XCLIP it is
        // drawn whole, which shows too much rather than losing any of it.
        Clip::Outside(_) => {
            let Ok(index) = u32::try_from(dst.images.len()) else { return true };
            if !limits.room(dst, corners.len()) {
                return false;
            }
            dst.images.push(img.clone());
            return push_raw(dst, p, Kind::Image { index }, corners, limits);
        }
    };
    let own = Bounds2::from_points(corners.iter().copied());
    if !own.intersects(&area) {
        return true;
    }
    if !limits.room(dst, corners.len()) {
        return false;
    }
    let Ok(index) = u32::try_from(dst.images.len()) else { return true };
    let mut img = img.clone();
    img.clips.push(outline);
    dst.images.push(img);
    // The list's bounds take only the part inside the clip, as for the other primitives.
    let before = dst.bounds;
    let fits = push_raw(dst, p, Kind::Image { index }, corners, limits);
    dst.bounds = before;
    dst.bounds.add(own.min.max(area.min));
    dst.bounds.add(own.max.min(area.max));
    fits
}

/// Append one piece; false when `dst` has no room for it ([`Limits::room`]). A piece too short
/// to draw is left out and counts as appended.
fn push_raw(dst: &mut DisplayList, p: &DPrim, kind: Kind, pts: &[Vec2], limits: Limits) -> bool {
    let min = match kind {
        Kind::Polyline => 2,
        Kind::Tris | Kind::Mask => 3,
        _ => 1,
    };
    if pts.len() < min {
        return true;
    }
    if !limits.room(dst, pts.len()) {
        return false;
    }
    let tris = matches!(kind, Kind::Tris | Kind::Mask);
    let start = if tris { dst.tris.len() } else { dst.verts.len() } as u32;
    for q in pts {
        dst.bounds.add(*q);
    }
    if tris {
        dst.tris.extend_from_slice(pts);
    } else {
        dst.verts.extend_from_slice(pts);
    }
    dst.prims.push(DPrim {
        handle: p.handle,
        color: p.color,
        aci7: p.aci7,
        lw: p.lw,
        transparency: p.transparency,
        kind,
        start,
        len: pts.len() as u32,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{EndStyle, JoinStyle};

    /// The work [`append_styled`] does when it starts again: the primitives it clips to measure
    /// the contents after each one, the pieces those clips build, the points of the primitives it
    /// makes pen geometry for and the outline points it makes; and the pattern cells both passes
    /// take.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub(super) struct Work {
        pub(super) measured: usize,
        pub(super) pieces: usize,
        pub(super) walked: usize,
        pub(super) outline: usize,
        pub(super) cells: usize,
    }

    thread_local! {
        /// The work [`append_styled`] has done on this thread.
        pub(super) static WORK: std::cell::Cell<Work> =
            const { std::cell::Cell::new(Work { measured: 0, pieces: 0, walked: 0, outline: 0, cells: 0 }) };
    }

    /// Viewport contents in paper units (1 mm a unit): polylines of the given lineweight with their
    /// plot style pens, and a point at (50, 80) after them.
    fn contents(lines: &[(&[Vec2], f32, Pen)]) -> DisplayList {
        let prim = |kind, start: usize, len: usize, lw| DPrim {
            handle: Handle(1),
            color: cadcraft_color::Rgb(255, 0, 0),
            aci7: false,
            lw,
            transparency: 0,
            kind,
            start: start as u32,
            len: len as u32,
        };
        let mut l = DisplayList::default();
        for (pts, lw, pen) in lines {
            l.prims.push(prim(Kind::Polyline, l.verts.len(), pts.len(), *lw));
            l.verts.extend_from_slice(pts);
            l.pens.push(*pen);
        }
        l.prims.push(prim(Kind::Point, l.verts.len(), 1, 0.0));
        l.verts.push(Vec2::new(50.0, 80.0));
        l.pens.push(Pen::default());
        l
    }

    #[test]
    fn the_fills_of_one_append_share_its_budget_of_clip_pairs() {
        // A triangle that crosses the outline is cut against every region triangle, each pair one
        // unit of work. Each fill of an append has a whole budget, so fills that each fit it are
        // all drawn whole. Once one is stopped there, the crossing fills after it examine no more
        // pairs, the list says so, and the point after them is still drawn. A fill stopped by the
        // room of the list takes nothing from the fills after it.
        let notched = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (5.0, 4.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
        let c = clip::PolyClip::new(&notched).unwrap();
        let crossing = [Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0)];
        let prim = |kind, start: usize, len: usize| DPrim {
            handle: Handle(1),
            color: cadcraft_color::Rgb(255, 0, 0),
            aci7: false,
            lw: 0.0,
            transparency: 0,
            kind,
            start: start as u32,
            len: len as u32,
        };
        // One fill of each number of crossing triangles, then a point.
        let fills = |sizes: &[usize]| {
            let mut l = DisplayList { verts: vec![Vec2::new(5.0, 2.0)], ..DisplayList::default() };
            for n in sizes {
                l.prims.push(prim(Kind::Tris, l.tris.len(), 3 * n));
                l.tris.extend(crossing.into_iter().cycle().take(3 * n));
            }
            l.prims.push(prim(Kind::Point, 0, 1));
            l
        };
        let limits = Limits { points: MAX_DISPLAY_POINTS, prims: MAX_DISPLAY_PRIMS };
        let appended = |src: &DisplayList, pairs: usize| {
            clip::PAIRS_EXAMINED.with(|n| n.set(0));
            let (mut dst, mut pairs) = (DisplayList::default(), pairs);
            let fits = append_clipped_spending(&mut dst, src, &Clip::Poly(&c), limits, &mut pairs);
            (fits, dst, clip::PAIRS_EXAMINED.with(std::cell::Cell::get))
        };
        // One fill alone, with all the pairs it needs: what it costs and what it draws.
        let (fits, one, cost) = appended(&fills(&[100]), usize::MAX);
        assert!(fits && !one.truncated && cost > 0 && !one.tris.is_empty(), "{cost} pairs");
        // Three such fills, each with pairs for itself alone: all drawn whole.
        let (fits, three, spent) = appended(&fills(&[100, 100, 100]), cost);
        assert!(fits && !three.truncated && three.tris == one.tris.repeat(3) && spent == 3 * cost, "{spent} pairs");
        // The second is twice as large: it is drawn as far as its pairs reach, and the fill after
        // it, which would fit, examines none.
        let (fits, cut, spent) = appended(&fills(&[100, 200, 100]), cost);
        assert!(fits && cut.truncated && cut.tris == one.tris.repeat(2) && spent == 2 * cost, "{spent} pairs");
        assert_eq!(cut.prims.last().map(|p| p.kind), Some(Kind::Point));
        // A fill the list has no room for stops at its points, not at its pairs.
        let src = fills(&[100]);
        let (mut dst, mut pairs) = (DisplayList::default(), cost);
        let no_room = Limits { points: 3, prims: MAX_DISPLAY_PRIMS };
        clip_prim(&mut dst, &src, &src.prims[0], &Clip::Poly(&c), no_room, &mut pairs);
        assert!(dst.truncated && pairs == cost, "{pairs} of {cost} pairs");
    }

    /// `src` appended to an empty list clipped to the square 0..100 within `points` and `prims`.
    fn appended(src: &DisplayList, points: usize, prims: usize) -> (bool, DisplayList) {
        let (mut dst, mut src) = (DisplayList::default(), src.clone());
        let rect = Clip::Rect(Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0)));
        let fits = append_styled(&mut dst, &mut src, 1.0, &rect, Limits { points, prims }, &Options::default());
        (fits, dst)
    }

    fn kinds(l: &DisplayList) -> Vec<Kind> {
        l.prims.iter().map(|p| p.kind).collect()
    }

    #[test]
    fn an_outline_made_only_in_part_keeps_its_plain_line() {
        // A butt-ended line across the viewport (its outline cut at both edges doubles its
        // points), a round-ended line inside it and the point: the outlines fit the room before
        // clipping but not after it. Started again, the first outline fits with room for the
        // plain contents after it; the round-ended one doesn't fit whole in the room left, and
        // keeps its plain line rather than part of its outline.
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let round = Pen { end: EndStyle::Round, ..Pen::default() };
        let across = [Vec2::new(-50.0, 60.0), Vec2::new(150.0, 60.0)];
        let inside = [Vec2::new(20.0, 30.0), Vec2::new(80.0, 30.0)];
        let src = contents(&[(&across, 1.0, butt), (&inside, 1.0, round)]);
        let (fits, all) = appended(&src, usize::MAX, usize::MAX);
        assert!(fits && !all.truncated && kinds(&all) == [Kind::Tris, Kind::Tris, Kind::Point], "{:?}", kinds(&all));
        let room = held(&all);
        let (fits, l) = appended(&src, room, usize::MAX);
        assert!(fits && !l.truncated && kinds(&l) == kinds(&all), "{:?}", kinds(&l));
        let (fits, l) = appended(&src, room - 1, usize::MAX);
        assert!(fits && l.truncated && kinds(&l) == [Kind::Tris, Kind::Polyline, Kind::Point], "{:?}", kinds(&l));
        assert_eq!(l.points(&l.prims[1]), inside);
    }

    #[test]
    fn an_outline_leaves_room_for_all_the_contents_after_it() {
        // A butt-ended line across the viewport, then a plain line and the point: one point less
        // than they take with the outline, which takes, clipped, the room of both. It keeps its
        // plain line, and both are drawn.
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let across = [Vec2::new(-50.0, 60.0), Vec2::new(150.0, 60.0)];
        let short = [Vec2::new(20.0, 30.0), Vec2::new(80.0, 30.0)];
        let src = contents(&[(&across, 1.0, butt), (&short, 0.0, Pen::default())]);
        let (fits, all) = appended(&src, usize::MAX, usize::MAX);
        assert!(fits && !all.truncated && kinds(&all) == [Kind::Tris, Kind::Polyline, Kind::Point], "{:?}", kinds(&all));
        let (fits, l) = appended(&src, held(&all) - 1, usize::MAX);
        assert!(fits && l.truncated && kinds(&l) == [Kind::Polyline, Kind::Polyline, Kind::Point], "{:?}", kinds(&l));
    }

    #[test]
    fn an_outline_cut_short_by_the_clip_ceiling_keeps_its_plain_line() {
        // A round-joined zigzag of 200,001 points inside a clip outline: its outline has more
        // points than an outline clip keeps (clip::MAX_OUTLINE_FILL_POINTS), though the list has
        // room for them all. Cut there, the line would be drawn styled only in part. It is drawn
        // plain and whole, with the point after it, and the list says its style is left out.
        let round = Pen { join: JoinStyle::Round, ..Pen::default() };
        let zigzag: Vec<Vec2> =
            (0..200_001).map(|k| Vec2::new(10.0 + 80.0 * f64::from(k) / 200_000.0, if k % 2 == 0 { 40.0 } else { 60.0 })).collect();
        let mut src = contents(&[(&zigzag, 1.0, round)]);
        let square = clip::PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0), Vec2::new(0.0, 100.0)]).unwrap();
        let mut dst = DisplayList::default();
        assert!(append_styled(&mut dst, &mut src, 1.0, &Clip::Poly(&square), Limits::BUILD, &Options::default()));
        assert!(dst.truncated && kinds(&dst) == [Kind::Polyline, Kind::Point], "{:?}", kinds(&dst));
        assert_eq!(dst.points(&dst.prims[0]).len(), zigzag.len());
        // An outline that fits whole is drawn, and a list that had left something out before
        // still says so.
        let short = [Vec2::new(20.0, 30.0), Vec2::new(80.0, 30.0)];
        let mut src = contents(&[(&short, 1.0, round)]);
        let mut dst = DisplayList { truncated: true, ..DisplayList::default() };
        assert!(append_styled(&mut dst, &mut src, 1.0, &Clip::Poly(&square), Limits::BUILD, &Options::default()));
        assert!(dst.truncated && kinds(&dst) == [Kind::Tris, Kind::Point], "{:?}", kinds(&dst));
    }

    #[test]
    fn an_outline_leaves_room_for_the_pieces_after_it() {
        // A square-ended line just outside the viewport shows nothing plain, but its outline
        // reaches in: one more primitive. A line zigzagging across the edge after it is cut into
        // three pieces. With room for the pieces and the point only, the outline is left out and
        // all of them are drawn.
        let square = Pen { end: EndStyle::Square, ..Pen::default() };
        let outside = [Vec2::new(100.5, 50.0), Vec2::new(150.0, 50.0)];
        let zigzag: Vec<Vec2> = (0..5).map(|k| Vec2::new(if k % 2 == 0 { 95.0 } else { 105.0 }, 10.0 + f64::from(k))).collect();
        let src = contents(&[(&outside, 2.0, square), (&zigzag, 0.0, Pen::default())]);
        let (fits, all) = appended(&src, usize::MAX, usize::MAX);
        let polylines = [Kind::Polyline, Kind::Polyline, Kind::Polyline];
        assert!(fits && !all.truncated && kinds(&all) == [&[Kind::Tris][..], &polylines, &[Kind::Point]].concat(), "{:?}", kinds(&all));
        let (fits, l) = appended(&src, usize::MAX, 4);
        assert!(fits && l.truncated && kinds(&l) == [&polylines[..], &[Kind::Point]].concat(), "{:?}", kinds(&l));
    }

    #[test]
    fn starting_again_has_the_pairs_for_a_fill_its_first_pass_cut() {
        // A wide styled line across a notched outline, then a plain fill across it, with pairs for
        // the fill alone. The line's outline needs more: stopped there in the first pass, it is cut
        // short and leaves the fill none, so the append starts again. The line keeps its plain
        // line, and the fill, clipped in a sweep of its own, is drawn whole: neither the first
        // pass's stop reaches it nor the outline's second one.
        let notched = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (5.0, 4.0), (0.0, 10.0)].map(|(x, y)| Vec2::new(x, y));
        let c = clip::PolyClip::new(&notched).unwrap();
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let across = [Vec2::new(-5.0, 2.0), Vec2::new(15.0, 2.0)];
        let mut src = contents(&[(&across, 1.0, butt)]);
        let fill = [Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0)];
        src.prims.push(DPrim { kind: Kind::Tris, start: src.tris.len() as u32, len: 3, lw: 0.0, ..src.prims[0] });
        src.tris.extend(fill);
        src.pens.push(Pen::default());
        let mut alone = DisplayList::default();
        clip::PAIRS_EXAMINED.with(|n| n.set(0));
        assert!(append_clipped(
            &mut alone,
            &DisplayList { prims: vec![src.prims[src.prims.len() - 1]], ..src.clone() },
            &Clip::Poly(&c),
            Limits::BUILD
        ));
        let cost = clip::PAIRS_EXAMINED.with(std::cell::Cell::get);
        assert!(cost > 0 && !alone.truncated && !alone.tris.is_empty(), "{cost} pairs");
        let mut dst = DisplayList::default();
        assert!(append_styled_spending(&mut dst, &mut src, 1.0, &Clip::Poly(&c), Limits::BUILD, &Options::default(), cost));
        assert!(dst.truncated && kinds(&dst) == [Kind::Polyline, Kind::Tris], "{:?}", kinds(&dst));
        assert_eq!(dst.tris, alone.tris);
    }

    #[test]
    fn contents_that_cannot_fit_are_measured_only_as_far_as_they_fit() {
        // A comb of 1,000 teeth cuts each of 100 plain lines across it into 1,000 pieces of two
        // points. A short styled line inside the first tooth comes before them, so the append
        // starts again when the lines run out of room. With room for 10,000 pieces (or 20,000
        // points), the plain contents after the styled line can't fit: they are measured, from the
        // last (the point, outside the comb), only as far as the room the list has left: 10 lines
        // and the one that doesn't fit into an empty list, 5 and that one into a list holding
        // 5,000 pieces, not all 100 lines and their 100,000 pieces. The styled line, with no room
        // for its outline, isn't given to its pen again in the second pass.
        let teeth = 1000;
        let mut comb = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0 * f64::from(teeth) - 1.0, 0.0)];
        for k in (0..teeth).rev() {
            let x = 2.0 * f64::from(k);
            comb.extend([Vec2::new(x + 1.0, 10.0), Vec2::new(x, 10.0)]);
            if k > 0 {
                comb.extend([Vec2::new(x, 1.0), Vec2::new(x - 1.0, 1.0)]);
            }
        }
        let comb = clip::PolyClip::new(&comb).unwrap();
        let styled = [Vec2::new(0.25, 3.0), Vec2::new(0.25, 8.0)];
        let across: Vec<Vec<Vec2>> = (0..100)
            .map(|k| vec![Vec2::new(-1.0, 5.0 + 0.01 * f64::from(k)), Vec2::new(2.0 * f64::from(teeth), 5.0 + 0.01 * f64::from(k))])
            .collect();
        let round = Pen { end: EndStyle::Round, ..Pen::default() };
        let lines: Vec<(&[Vec2], f32, Pen)> =
            std::iter::once((&styled[..], 0.3, round)).chain(across.iter().map(|l| (&l[..], 0.0, Pen::default()))).collect();
        let pieces = Limits { points: usize::MAX, prims: 10_000 };
        let points = Limits { points: 20_000, prims: usize::MAX };
        for (full, limits) in [(0, pieces), (5_000, pieces), (0, points)] {
            let mut src = contents(&lines);
            let mut dst = DisplayList::default();
            for _ in 0..full {
                push_raw(&mut dst, &src.prims[0], Kind::Point, &[Vec2::new(50.0, 50.0)], Limits::BUILD);
            }
            WORK.with(|w| w.set(Work::default()));
            let fits = append_styled(&mut dst, &mut src, 1.0, &Clip::Poly(&comb), limits, &Options::default());
            // The styled line keeps its plain line, and the lines fill the rest of the list.
            assert!(!fits && dst.truncated && dst.prims.len() == 10_000, "{fits} {} {}", dst.truncated, dst.prims.len());
            assert_eq!(dst.points(&dst.prims[full]), styled);
            // At most the pieces the list has room for (20,000 points are 10,000 pieces), from the
            // lines that fit, the point and the line that doesn't fit.
            let (work, room) = (WORK.with(std::cell::Cell::get), 10_000 - full);
            assert!(work.pieces <= room && work.measured <= room / 1000 + 2, "{work:?}: {full} held, {limits:?}");
            assert!(work.walked == 0 && work.outline == 0, "{work:?}: {full} held, {limits:?}");
        }
    }

    #[test]
    fn starting_again_takes_no_more_pattern_cells_than_the_list_has() {
        // A square-ended line just outside the viewport, whose outline reaches in (one more
        // primitive), the point, and a barred fill 1,500,000 bands tall: three quarters of the
        // list's pattern cells (pen::MAX_PATTERN_CELLS). With room for two primitives and 1,000
        // points, the first pass takes the fill's cells and runs out of points in its pattern; the
        // outline doesn't fit either, so the append starts again. Its pattern then has only the
        // cells the first pass left: the fill is drawn solid, and the cells both passes take stay
        // within the list's.
        let square = Pen { end: EndStyle::Square, ..Pen::default() };
        let outside = [Vec2::new(100.5, 50.0), Vec2::new(150.0, 50.0)];
        let mut src = contents(&[(&outside, 2.0, square)]);
        let tall = [Vec2::new(10.0, 10.0), Vec2::new(90.0, 10.0), Vec2::new(50.0, 1_500_000.0)];
        src.prims.push(DPrim { kind: Kind::Tris, start: 0, len: 3, lw: 0.0, ..src.prims[0] });
        src.tris.extend(tall);
        src.pens.push(Pen { fill: cadcraft_doc::FillStyle::HorizontalBars, ..Pen::default() });
        WORK.with(|w| w.set(Work::default()));
        let (fits, l) = appended(&src, 1_000, 2);
        let work = WORK.with(std::cell::Cell::get);
        assert!(work.measured > 0, "the append starts again: {work:?}");
        assert!(work.cells >= 1_400_000 && work.cells <= pen::MAX_PATTERN_CELLS, "{work:?}");
        assert!(fits && l.truncated && kinds(&l) == [Kind::Point, Kind::Tris], "{fits} {:?}", kinds(&l));
    }

    #[test]
    fn a_cancelled_build_does_not_start_again() {
        // As in an_outline_leaves_room_for_all_the_contents_after_it: the outline, clipped, takes
        // the room of the contents after it, so the append starts again, unless the build was
        // cancelled by then (its list is discarded).
        let butt = Pen { end: EndStyle::Butt, ..Pen::default() };
        let across = [Vec2::new(-50.0, 60.0), Vec2::new(150.0, 60.0)];
        let short = [Vec2::new(20.0, 30.0), Vec2::new(80.0, 30.0)];
        let src = contents(&[(&across, 1.0, butt), (&short, 0.0, Pen::default())]);
        let (_, all) = appended(&src, usize::MAX, usize::MAX);
        let rect = Clip::Rect(Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0)));
        let limits = Limits { points: held(&all) - 1, prims: usize::MAX };
        for cancelled in [false, true] {
            let opts = Options { cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(cancelled))), ..Options::default() };
            let (mut dst, mut src) = (DisplayList::default(), src.clone());
            WORK.with(|w| w.set(Work::default()));
            append_styled(&mut dst, &mut src, 1.0, &rect, limits, &opts);
            let work = WORK.with(std::cell::Cell::get);
            assert_eq!(work.measured == 0, cancelled, "cancelled {cancelled}: {work:?}");
        }
    }
}
