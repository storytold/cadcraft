use super::display::{DImage, DPrim, DisplayList, Kind, NO_LAYER, PlotText, VIEWPORT_CONTENT};
use super::draw::entity;
#[cfg(not(target_arch = "wasm32"))]
use super::pipeline::PARALLEL_CHUNK;
use super::pipeline::{Options, style_table, top_ctx, with_point_view};
use super::{
    Bounds2, Builder, Ctx, Cull, Drawing, Entity, EntityKind, Fade, Handle, MAX_BLOCK_EXPANSION, MAX_DASH_ELEMENTS, MAX_DISPLAY_POINTS,
    MAX_DISPLAY_PRIMS, Mat3, Pen, Space, Vec2, clip, paper, pen, plotstyle,
};

/// Upper bound on viewports drawn per layout (hostile files).
pub(crate) const MAX_VIEWPORTS: usize = 256;

/// A paper-space viewport: its border (as an ordinary entity) and model space seen through it.
/// Viewport id 1 is the paper-space view itself and is not drawn. A clipped viewport shows
/// model space through its clip boundary's outline (the boundary entity draws itself, so the
/// rectangle is not drawn); a viewport turned off shows only its border.
pub(crate) fn viewport(b: &mut Builder, d: &Drawing, e: &Entity, vp: &cadcraft_doc::Viewport) {
    if !viewport_shown(d, e, vp) {
        return;
    }
    let poly = viewport_clip(d, e.handle, vp);
    // Border (on the viewport's layer; layer off hides only the border).
    if poly.is_none() {
        entity(b, &top_ctx(d, Mat3::IDENTITY, e.handle, &[], &[]), e);
    }
    if b.opts.skip_viewport == Some(e.handle) {
        return;
    }
    let unit_mm = paper::unit_mm_of(d, e.handle);
    match &poly {
        Some(p) => contents(b, d, vp, p.bounds(), &Clip::Poly(p), unit_mm),
        None => {
            if let Some(rect) = viewport_rect(vp) {
                contents(b, d, vp, rect, &Clip::Rect(rect), unit_mm);
            }
        }
    }
}

/// Whether a viewport draws anything: id 1 is the paper-space view itself, and a hidden viewport
/// or one on a frozen layer shows neither its border nor its contents.
fn viewport_shown(d: &Drawing, e: &Entity, vp: &cadcraft_doc::Viewport) -> bool {
    vp.id != 1 && e.common.visible && !d.is_hidden_object(e.handle) && !d.layer(&e.common.layer).is_some_and(|l| l.frozen)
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

/// Model space seen through the layout viewport `handle` of `space`, in paper units, clipped to
/// `area` (paper units) instead of to the viewport: what [`build`] draws inside that viewport,
/// over an area the caller chooses. The canvas builds the active viewport this way for an area
/// around it and draws it clipped to the viewport, so panning and zooming inside it moves the
/// geometry instead of rebuilding the layout (see [`Options::skip_viewport`]). Empty when the
/// viewport shows nothing.
pub fn viewport_content(d: &Drawing, space: &Space, handle: Handle, area: Bounds2, opts: &Options) -> DisplayList {
    let Some(e) = d.space(space).and_then(|s| s.get(handle)) else { return DisplayList::default() };
    let EntityKind::Viewport(vp) = &e.kind else { return DisplayList::default() };
    if !viewport_shown(d, e, vp) || area.is_empty() || !(area.min.is_finite() && area.max.is_finite()) {
        return DisplayList::default();
    }
    let opts = &with_point_view(d, space, opts);
    let styler = style_table(d, space, opts, false).map(|t| plotstyle::Styler::new(d, t));
    let (points, prims, dashes) =
        (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    let loops = crate::loops::BlockLoops::new();
    let fade = Fade::of(d);
    let mut b = Builder {
        list: DisplayList::default(),
        opts,
        plotting: false,
        straight: false,
        styles: styler.as_ref(),
        named: None,
        shared_budget: None,
        work: None,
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
    contents(&mut b, d, vp, area, &Clip::Rect(area), paper::unit_mm_of(d, handle));
    b.list
}

/// Model space seen through `vp`, in paper units, appended to `b`'s list clipped to `clip`;
/// `area` (the clip's bounds on paper) picks the model objects to draw, and the objects inside
/// blocks: those that cannot reach it are not built (#1719).
fn contents(b: &mut Builder, d: &Drawing, vp: &cadcraft_doc::Viewport, area: Bounds2, clip: &Clip, unit_mm: f64) {
    if b.list.expanded >= MAX_BLOCK_EXPANSION || !vp.on {
        return;
    }
    // A spent build draws nothing more: once its list says so, the model is not scanned (and its
    // objects' bounds worked out) for nothing. A build spent by a list filled exactly has left
    // nothing out yet: the scan still marks the list for the contents it can't draw.
    if b.spent() && b.list.truncated {
        return;
    }
    let center = vp.center.xy();
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !(ok(vp.width) && ok(vp.height) && ok(vp.view_height) && center.is_finite() && vp.view_center.is_finite()) {
        return;
    }
    let s = vp.height / vp.view_height;
    if !ok(s) {
        return;
    }
    // Model space scaled onto the sheet and turned by the viewport's view twist.
    let xf = vp.model_to_paper_matrix();
    // The model box the area covers (turned, with a twist), with slack: entity bounds are
    // approximate (text, dimensions).
    let mbox = Bounds2::from_points(area.corners().map(|p| vp.paper_to_model(p)));
    let win = mbox.expand(mbox.width().max(mbox.height()) * 0.05);
    // Block contents are culled to the same window, on paper: the model box of a viewport far from
    // the origin can lose its size to rounding (both x edges of a 1 x 1 area at 1e16 are 1e16), and
    // the window mapped back then misses what the clip would keep. A window that does not cover
    // the area when mapped back culls nothing.
    let cull_win = if Bounds2::from_points(win.corners().map(|c| xf.apply(c))).contains_box(&area) { win } else { Bounds2::EMPTY };
    // Whether any linetype of the drawing is decorated: the same for every chunk of the build.
    let decorated = d.linetypes.iter().any(crate::decorated);
    // PSLTSCALE on: model-space dashes are scaled so they measure the same on paper as in
    // paper space, whatever the viewport scale.
    let lt_factor = if d.header.i64("PSLTSCALE", 1) != 0 { 1.0 / s } else { 1.0 };
    // One expansion budget for the whole build: seed it with what the enclosing list has already
    // spent so a viewport's contents cannot start over with a fresh allowance and exceed the
    // documented limit (CWE-400). Both the serial sub-builder and the parallel chunks share it.
    let budget = std::sync::atomic::AtomicUsize::new(b.list.expanded);
    let mut sub = Builder {
        list: DisplayList::default(),
        opts: b.opts,
        plotting: b.plotting,
        straight: b.straight,
        styles: b.styles,
        named: None,
        shared_budget: Some(&budget),
        work: None,
        transparency: 0,
        own_transparency: 0,
        points: b.points,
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
            let (opts, straight, points, max_points, prims, max_prims, dashes, max_dashes, loops, fade) =
                (b.opts, b.straight, b.points, b.max_points, b.prims, b.max_prims, b.dashes, b.max_dashes, b.loops, b.fade);
            let parts: Vec<DisplayList> = ents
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
                    // Each thread culls to the same window with block bounds of its own.
                    let cull = Cull::with(d, cull_win, &xf, decorated);
                    let c = content_ctx(d, vp, xf, lt_factor, &cull);
                    for me in chunk.iter().filter(|me| seen(&cull, me, &win)) {
                        entity(&mut part, &c, me);
                    }
                    part.list
                })
                .collect();
            sub.join(parts);
        }
    } else {
        let cull = Cull::with(d, cull_win, &xf, decorated);
        let c = content_ctx(d, vp, xf, lt_factor, &cull);
        for me in d.model.iter().filter(|me| seen(&cull, me, &win)) {
            entity(&mut sub, &c, me);
        }
    }
    sub.list.may_use_fonts |= decorated || d.model.iter().any(|e| !matches!(e.kind, EntityKind::Line(_)));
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
    // The contents are in paper units now: draw their pens before clipping, within the room the
    // layout's list has left rather than the build's whole limit. Outlines that fit the contents'
    // own list but not the layout's would stop the append part-way and spend the build, leaving
    // out contents and layout objects whose plain lines fit.
    let limits = b.limits();
    let room = limits.points.saturating_sub(b.list.verts.len().saturating_add(b.list.tris.len()));
    pen::apply_within(&mut sub.list, unit_mm, room);
    b.list.expanded = b.list.expanded.saturating_add(sub.list.expanded);
    b.list.truncated |= sub.list.truncated;
    b.list.undashed = b.list.undashed.saturating_add(sub.list.undashed);
    if !append_clipped(&mut b.list, &sub.list, clip, limits, b.work) {
        b.spend();
    }
}

/// The context model space is drawn with through `vp`: transform `xf` onto the sheet, the
/// viewport's layer overrides, linetype factor `lt_factor`, block contents culled by `cull`.
fn content_ctx<'a>(d: &'a Drawing, vp: &'a cadcraft_doc::Viewport, xf: Mat3, lt_factor: f64, cull: &'a Cull<'a>) -> Ctx<'a> {
    Ctx { lt_factor, cull: Some(cull), ..top_ctx(d, xf, VIEWPORT_CONTENT, &vp.frozen_layers, &vp.layer_colors) }
}

/// Whether model-space object `me` may show in model window `win` (`cull` measures it): never
/// a viewport, always a ray or construction line, otherwise when its box reaches the window or
/// isn't known.
fn seen(cull: &Cull, me: &Entity, win: &Bounds2) -> bool {
    if matches!(me.kind, EntityKind::Viewport(_)) {
        return false;
    }
    if matches!(me.kind, EntityKind::Ray(_) | EntityKind::XLine(_)) {
        return true;
    }
    let eb = cull.bounds(me, 0);
    eb.is_empty() || eb.intersects(win)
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
/// (`truncated`, `undashed`) and counts its block copies, as viewport contents do.
pub fn clip_list(list: &DisplayList, clip: &clip::PolyClip) -> DisplayList {
    let mut out = DisplayList {
        may_use_fonts: list.may_use_fonts,
        truncated: list.truncated,
        undashed: list.undashed,
        expanded: list.expanded,
        ..DisplayList::default()
    };
    append_clipped(&mut out, list, &Clip::Poly(clip), Limits::BUILD, None);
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

/// Charge `units` to the exact-selection allowance; false when it is refused (the caller marks
/// the display list truncated). An ordinary build has no allowance.
fn spend(work: Option<&crate::work::ExactWork>, units: usize) -> bool {
    work.is_none_or(|w| w.spend(units))
}

/// Append `src` to `dst`, clipped to `clip`, within `limits`; false once a piece did not fit
/// (`dst` is then marked truncated and nothing after that piece is appended). `work` is the exact
/// allowance of a bounded build: every clipped output point and every checked clip operation is
/// charged through it before it runs.
pub(crate) fn append_clipped(dst: &mut DisplayList, src: &DisplayList, clip: &Clip, limits: Limits, work: Option<&crate::work::ExactWork>) -> bool {
    dst.may_use_fonts |= src.may_use_fonts;
    src.prims.iter().all(|p| clip_prim(dst, src, p, clip, limits, work))
}

/// Append `src` to `dst` clipped to `clip` within `limits`, keeping each primitive's plot style
/// pen and, for a glyph that the clip leaves whole, its plotted text (an XCLIP-clipped block
/// reference); false once a piece did not fit, as [`append_clipped`].
pub(crate) fn append_clipped_keep(
    dst: &mut DisplayList,
    src: &DisplayList,
    clip: &Clip,
    limits: Limits,
    work: Option<&crate::work::ExactWork>,
) -> bool {
    let texts: std::collections::HashMap<usize, &PlotText> =
        src.texts.iter().filter(|t| t.prim != PlotText::NONE && t.prim != PlotText::CLIPPED).map(|t| (t.prim as usize, t)).collect();
    for (i, p) in src.prims.iter().enumerate() {
        let first = dst.prims.len();
        let fits = clip_prim(dst, src, p, clip, limits, work);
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
/// did not fit (the pieces after it are not appended).
///
/// Lines and fills are clipped within the room `dst` has left, since a clip can make far more
/// points than `p` has: the pieces, or the triangles, that fit are appended and the rest is left
/// out, without building it first. On a bounded build the cut itself is a checked operation: a
/// refusal appends nothing and marks the list truncated, so no part draws without its clip.
fn clip_prim(dst: &mut DisplayList, src: &DisplayList, p: &DPrim, clip: &Clip, limits: Limits, work: Option<&crate::work::ExactWork>) -> bool {
    let pts = src.points(p);
    let cap = limits.left(dst);
    let pieces = |dst: &mut DisplayList, (cut, all): (Vec<Vec<Vec2>>, bool)| {
        cut.iter().all(|piece| push_raw(dst, p, Kind::Polyline, piece, limits, work)) && whole(dst, all)
    };
    let fill = |dst: &mut DisplayList, (cut, all): (Vec<Vec2>, bool)| push_raw(dst, p, p.kind, &cut, limits, work) && whole(dst, all);
    match (p.kind, clip) {
        (Kind::Polyline, Clip::Rect(rect)) => pieces(dst, clip::clip_polyline_within(pts, rect, cap)),
        (Kind::Polyline, Clip::Poly(c)) => match work {
            None => pieces(dst, c.clip_polyline_within(pts, cap)),
            Some(w) => {
                let cut = {
                    let mut budget = w.budget.borrow_mut();
                    c.clip_polyline_bounded(pts, false, &mut budget)
                };
                match cut {
                    Some(cut) => pieces(dst, (cut, true)),
                    None => {
                        dst.truncated = true;
                        false
                    }
                }
            }
        },
        (Kind::Polyline, Clip::Outside(c)) => match work {
            None => pieces(dst, c.clip_polyline_outside_within(pts, cap)),
            Some(w) => {
                let cut = {
                    let mut budget = w.budget.borrow_mut();
                    c.clip_polyline_bounded(pts, true, &mut budget)
                };
                match cut {
                    Some(cut) => pieces(dst, (cut, true)),
                    None => {
                        dst.truncated = true;
                        false
                    }
                }
            }
        },
        (Kind::Tris | Kind::Mask, Clip::Rect(rect)) => fill(dst, clip::clip_triangles_within(pts, rect, cap.points)),
        (Kind::Tris | Kind::Mask, Clip::Poly(c)) => {
            // Cut against region triangles that stop short: drawn as far as they reach (#3636).
            dst.truncated |= c.may_leave_out(pts);
            match work {
                None => fill(dst, c.clip_triangles_within(pts, cap.points)),
                Some(w) => {
                    let cut = {
                        let mut budget = w.budget.borrow_mut();
                        c.clip_triangles_bounded(pts, &mut budget)
                    };
                    match cut {
                        Some(cut) => fill(dst, (cut, true)),
                        None => {
                            dst.truncated = true;
                            false
                        }
                    }
                }
            }
        }
        (Kind::Tris | Kind::Mask, Clip::Outside(c)) => match work {
            None => fill(dst, c.clip_triangles_outside_within(pts, cap.points)),
            Some(w) => {
                let cut = {
                    let mut budget = w.budget.borrow_mut();
                    c.clip_triangles_outside_bounded(pts, &mut budget)
                };
                match cut {
                    Some(cut) => fill(dst, (cut, true)),
                    None => {
                        dst.truncated = true;
                        false
                    }
                }
            }
        },
        (Kind::Point, _) => {
            let Some(q) = pts.first().copied() else { return true };
            let inside = match (clip, work) {
                (Clip::Rect(rect), _) => Some(rect.contains(q)),
                (Clip::Poly(c), None) => Some(c.contains(q)),
                (Clip::Outside(c), None) => Some(!c.contains(q)),
                (Clip::Poly(c), Some(w)) => {
                    let mut budget = w.budget.borrow_mut();
                    c.contains_bounded(q, &mut budget)
                }
                (Clip::Outside(c), Some(w)) => {
                    let mut budget = w.budget.borrow_mut();
                    c.contains_bounded(q, &mut budget).map(|inside| !inside)
                }
            };
            match inside {
                Some(true) => push_raw(dst, p, Kind::Point, &[q], limits, work),
                Some(false) => true,
                None => {
                    dst.truncated = true;
                    false
                }
            }
        }
        (Kind::Image { index }, _) => match src.images.get(index as usize) {
            Some(img) => push_clipped_image(dst, p, img, pts, clip, limits, work),
            None => true,
        },
        (Kind::Infinite { ray }, _) => {
            let (Some(base), Some(dir)) = (pts.first(), pts.get(1)) else { return true };
            match clip {
                Clip::Rect(rect) => match clip::clip_infinite(*base, *dir, ray, rect) {
                    Some((a, c)) => push_raw(dst, p, Kind::Polyline, &[a, c], limits, work),
                    None => true,
                },
                // A line or ray has two points: its pieces are at most one per outline edge.
                Clip::Poly(c) => match work {
                    None => pieces(dst, (c.clip_infinite(*base, *dir, ray), true)),
                    Some(w) => {
                        let cut = {
                            let mut budget = w.budget.borrow_mut();
                            c.clip_infinite_bounded(*base, *dir, ray, &mut budget)
                        };
                        match cut {
                            Some(cut) => pieces(dst, (cut, true)),
                            None => {
                                dst.truncated = true;
                                false
                            }
                        }
                    }
                },
                Clip::Outside(c) => match work {
                    None => pieces(dst, (c.clip_infinite_outside(*base, *dir, ray), true)),
                    Some(w) => {
                        let cut = {
                            let mut budget = w.budget.borrow_mut();
                            c.clip_infinite_outside_bounded(*base, *dir, ray, &mut budget)
                        };
                        match cut {
                            Some(cut) => pieces(dst, (cut, true)),
                            None => {
                                dst.truncated = true;
                                false
                            }
                        }
                    }
                },
            }
        }
    }
}

/// Append image `img` (primitive `p`, corners `corners`) to `dst`, to be cut to `clip` when it
/// is drawn: the picture is not cut here, the outline is added to those it carries. False when
/// it did not fit. On a bounded build the outline copy is charged before it is made.
fn push_clipped_image(
    dst: &mut DisplayList,
    p: &DPrim,
    img: &DImage,
    corners: &[Vec2],
    clip: &Clip,
    limits: Limits,
    work: Option<&crate::work::ExactWork>,
) -> bool {
    let (outline, area) = match clip {
        Clip::Rect(rect) => {
            if !spend(work, 4) {
                dst.truncated = true;
                return false;
            }
            (rect.corners().to_vec(), *rect)
        }
        Clip::Poly(c) => {
            if !spend(work, c.polygon().len()) {
                dst.truncated = true;
                return false;
            }
            (c.polygon().to_vec(), c.bounds())
        }
        // An image can only be cut to the inside of an outline: under an inverted XCLIP it is
        // drawn whole, which shows too much rather than losing any of it.
        Clip::Outside(_) => {
            let Ok(index) = u32::try_from(dst.images.len()) else { return true };
            if !limits.room(dst, corners.len()) {
                return false;
            }
            let copied: usize = img.clips.iter().map(Vec::len).sum();
            if !spend(work, copied) {
                dst.truncated = true;
                return false;
            }
            if !push_raw(dst, p, Kind::Image { index }, corners, limits, work) {
                return false;
            }
            dst.images.push(img.clone());
            return true;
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
    let copied: usize = img.clips.iter().map(Vec::len).sum();
    if !spend(work, copied) {
        dst.truncated = true;
        return false;
    }
    // The list's bounds take only the part inside the clip, as for the other primitives.
    let before = dst.bounds;
    if !push_raw(dst, p, Kind::Image { index }, corners, limits, work) {
        return false;
    }
    let mut img = img.clone();
    img.clips.push(outline);
    dst.images.push(img);
    dst.bounds = before;
    dst.bounds.add(own.min.max(area.min));
    dst.bounds.add(own.max.min(area.max));
    true
}

/// Append one piece; false when `dst` has no room for it ([`Limits::room`]). A piece too short
/// to draw is left out and counts as appended. Its emitted points are charged to the exact
/// allowance before they are written.
fn push_raw(dst: &mut DisplayList, p: &DPrim, kind: Kind, pts: &[Vec2], limits: Limits, work: Option<&crate::work::ExactWork>) -> bool {
    let min = match kind {
        Kind::Polyline => 2,
        Kind::Tris | Kind::Mask => 3,
        _ => 1,
    };
    if pts.len() < min {
        return true;
    }
    if !spend(work, pts.len()) {
        dst.truncated = true;
        return false;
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
