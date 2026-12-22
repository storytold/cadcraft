//! Hit testing and window/crossing selection.

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Prim, Space, ViewportBounds, entity_bounds};
use cadcraft_geom::{Bounds2, Line, Vec2, point_in_polygon};

use crate::spatial::{self, SpatialIndex};
use crate::{Accept, PickView, Prompt};

/// A dimension kept as read whose graphics are a reference to its `*D` block (#3438).
fn draws_a_block(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::Unknown(u) if u.graphics.iter().any(|g| matches!(g.kind, EntityKind::Insert(_))))
}

// Work counters for the tests below, not clocks: how many whole-window proofs a
// thread built, and how many windows took the proved-convex fill path.
#[cfg(test)]
std::thread_local! {
    static WINDOW_PROOFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How often a window query measured a container's displayed content before deciding it.
    static WINDOW_CONTENT_MEASURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Windows proved simple and strictly convex for the fill fast path.
    static CONVEX_WINDOWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Fill and mask triangles tested by their three vertices instead of every side and hole.
    static CONVEX_TRIANGLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn window_proofs() -> usize {
    WINDOW_PROOFS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn window_content_measures() -> usize {
    WINDOW_CONTENT_MEASURES.with(std::cell::Cell::get)
}

/// How many windows took the proved-convex fill path this thread.
#[cfg(test)]
fn convex_windows() -> usize {
    CONVEX_WINDOWS.with(std::cell::Cell::get)
}

/// How many fill or mask triangles took the three-vertex path this thread.
#[cfg(test)]
fn convex_triangles() -> usize {
    CONVEX_TRIANGLES.with(std::cell::Cell::get)
}

/// Whether a hatch draws pattern strokes: not solid, not a gradient and not the SOLID pattern.
fn draws_pattern_lines(h: &cadcraft_doc::Hatch) -> bool {
    !h.solid && h.gradient.is_none() && !h.pattern.eq_ignore_ascii_case("SOLID")
}

/// Polylines approximating an entity for hit testing, tessellated at `tol`.
pub fn hit_polylines(d: &Drawing, e: &Entity, tol: f64) -> Vec<Vec<Vec2>> {
    let facts = crate::image_lock::facts(d);
    let view = PickView::drawing();
    // One object, one probe: it gets the whole exact allowance.
    let work = crate::image_lock::ProbeWork::new();
    if gate(d, e, view, &facts, &work) {
        // The view draws a locked picture through `e`: its own bounding box is not a target.
        return hit_polylines_with(d, e, tol, view, &facts, &work);
    }
    hit_polylines_in(d, e, &mut ViewportBounds::new(&[]), tol)
}

/// [`hit_polylines`] through the layout viewport `view`: the parts of a block reference on the
/// layers frozen in that viewport are not drawn there, so they are not hit, and the box around a
/// dimension or multileader is the box around the parts that are drawn ([`bounds_in`]). A
/// dimension's definition points stay in the broad-phase bounds, but are not pick lines.
fn hit_polylines_in<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> Vec<Vec<Vec2>> {
    if matches!(e.kind, EntityKind::Insert(_)) {
        return insert_geometry(d, e, tol, view.frozen()).polys.to_vecs();
    }
    match &e.kind {
        EntityKind::Text(_)
        | EntityKind::MText(_)
        | EntityKind::Dimension(_)
        | EntityKind::AttDef(_)
        | EntityKind::Table(_)
        | EntityKind::Tolerance(_)
        | EntityKind::MLeader(_)
        | EntityKind::Image(_)
        | EntityKind::Unknown(_)
            if !matches!(e.kind, EntityKind::Unknown(_)) || draws_a_block(e) =>
        {
            // Text-like objects are hit inside their box; a dimension kept as read that draws its
            // block, like a dimension. What is drawn of a dimension is kept ([`drawn_geometry`]).
            let drawn = drawn_from_cache(e).then(|| drawn_geometry(d, e, view, tol));
            let b = match &drawn {
                Some(hit) => hit.bounds,
                None => bounds_in(d, e, None, view),
            };
            if b.is_empty() {
                return Vec::new();
            }
            let c = b.corners();
            match drawn {
                Some(hit) => hit.polys.to_vecs(),
                None => vec![vec![c[0], c[1], c[2], c[3], c[0]]],
            }
        }
        // An OLE object's frame is drawn, so it is picked on its outline (the corners the extents and
        // the renderer use); a frame with no width or height is drawn as a line, so it is picked as
        // one. It stays out of prims(), which TRIM, object snap and the dimension commands read.
        EntityKind::Unknown(u) if u.is_ole_frame() => match cadcraft_doc::ole_frame(&u.tags) {
            Some(q) => vec![q.to_vec()],
            None => Vec::new(),
        },
        kind => {
            let mut out = Vec::new();
            for p in kind.prims() {
                let mut pts = Vec::new();
                match p {
                    Prim::Seg(s) => s.tessellate(tol, &mut pts),
                    Prim::Circle(c) => c.tessellate(tol, &mut pts),
                    Prim::Ellipse(el) => el.tessellate(tol, &mut pts),
                    Prim::Spline(s) => pts = s.tessellate(tol),
                    Prim::Point(p) => pts = vec![p, p],
                    Prim::Infinite { base, dir, ray } => {
                        let far = 1e9;
                        pts = vec![if ray { base } else { base - dir * far }, base + dir * far];
                    }
                    Prim::Fill(f) => {
                        pts = f.clone();
                        if let Some(first) = f.first() {
                            pts.push(*first);
                        }
                    }
                }
                out.push(pts);
            }
            // A pattern hatch is also picked on its drawn pattern strokes, not only its boundary.
            if let EntityKind::Hatch(h) = kind
                && draws_pattern_lines(h)
            {
                let list = cadcraft_render::build_entities(
                    d,
                    std::iter::once(e),
                    &cadcraft_render::Options { tolerance: tol, text: false, fill: false, ..Default::default() },
                );
                out.extend(list.prims.iter().map(|p| list.points(p).to_vec()));
            }
            out
        }
    }
}

/// Hit outlines of `e` in the view the caller selects through ([`PickView`]: its viewport-frozen
/// layers and annotation scale). It leaves out a container's own bounding box: a probe covered by
/// a locked image must not reach the container through that box. Its real geometry and its
/// images' visible edges are still returned.
fn hit_polylines_with(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> Vec<Vec<Vec2>> {
    // The lock's geometry is the bounded scan plus the locked pictures' painted boundaries. A scan
    // that stops early keeps the renderer list and the painted edges it had reached; it never adds
    // a shape ordinary selection does not have. The routes no locked picture can affect never arrive here
    // ([`hit_polylines_in`]).
    let (polys, _complete) = hit_polylines_scan(d, e, tol, view, facts, work);
    polys
}

/// [`hit_polylines_with`], with whether a container's *image edges* are the whole set. A walk a
/// limit stopped early leaves some out, so a whole-object window proof must not stand on the list
/// as if it were complete: a leaf it omitted can sit outside the window. True for every object
/// that shows no image leaf.
fn hit_polylines_scan(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> (Vec<Vec<Vec2>>, bool) {
    // An annotative object is hit where the view draws it: the same `anno_scaled` copy
    // `entity_parts` draws before it resolves anything inside it, so text, dimensions, hatches and
    // a block's contents are all at the displayed scale and not at the drawing's own.
    let Some(shown) = shown(d, e, view) else { return (Vec::new(), true) };
    let e = shown.as_ref();
    let polys = match &e.kind {
        // Text-like objects are hit inside their box.
        EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_) | EntityKind::Tolerance(_) => {
            box_polyline(d, e, view).into_iter().collect()
        }
        EntityKind::Dimension(_) | EntityKind::MLeader(_) => return hit_boxed(d, e, tol, view, facts, work),
        // A block reference is hit on what its definition draws, with no box around the
        // reference ([`container_hit`]): its geometry, fills and infinite lines, and each picture
        // by its own rule.
        EntityKind::Insert(_) => return container_hit(d, e, tol, true, view, facts, work),
        // A dimension kept as read whose graphics are a reference to its block is hit like the
        // dimension it records: its box, and the geometry that block draws.
        EntityKind::Unknown(_) if draws_a_block(e) => return hit_boxed(d, e, tol, view, facts, work),
        // An OLE object's frame is drawn, so it is picked on its outline (the corners the extents and
        // the renderer use); a frame with no width or height is drawn as a line, so it is picked as
        // one. It stays out of prims(), which TRIM, object snap and the dimension commands read.
        EntityKind::Unknown(u) if u.is_ole_frame() => match cadcraft_doc::ole_frame(&u.tags) {
            Some(q) => vec![q.to_vec()],
            None => Vec::new(),
        },
        // A raster image is picked on the edge its lock control is reached through: the boundary
        // of the area its pixels are painted in, which is its placed quadrilateral cut by its own
        // clip when clipping is active. Its interior is not a hit, so an accidental interior
        // click never reaches a locked image, and IMAGEFRAME does not decide access: a hidden
        // frame keeps the same edge. A scan a work limit stopped gives no edge and is not whole.
        EntityKind::Image(_) => {
            let (hits, complete) = &*work.hits(d, e, view, facts);
            return (hits.iter().flat_map(|hit| &hit.edges).cloned().collect(), *complete);
        }
        kind => {
            let mut out = Vec::new();
            for p in kind.prims() {
                let mut pts = Vec::new();
                match p {
                    Prim::Seg(s) => s.tessellate(tol, &mut pts),
                    Prim::Circle(c) => c.tessellate(tol, &mut pts),
                    Prim::Ellipse(el) => el.tessellate(tol, &mut pts),
                    Prim::Spline(s) => pts = s.tessellate(tol),
                    Prim::Point(p) => pts = vec![p, p],
                    Prim::Infinite { base, dir, ray } => {
                        let far = 1e9;
                        pts = vec![if ray { base } else { base - dir * far }, base + dir * far];
                    }
                    Prim::Fill(f) => {
                        pts = f.clone();
                        if let Some(first) = f.first() {
                            pts.push(*first);
                        }
                    }
                }
                out.push(pts);
            }
            // A pattern hatch is also picked on its drawn pattern strokes, not only its boundary.
            if let EntityKind::Hatch(h) = kind
                && !h.solid
                && h.gradient.is_none()
                && !h.pattern.eq_ignore_ascii_case("SOLID")
            {
                let list = cadcraft_render::build_entities_in_viewport(
                    d,
                    std::iter::once(e),
                    &cadcraft_render::Options { tolerance: tol, text: false, fill: false, ..Default::default() },
                    view.frozen,
                );
                out.extend(list.prims.iter().map(|p| list.points(p).to_vec()));
            }
            out
        }
    };
    (polys, true)
}

/// The entity's bounding box as one closed polyline, when it has extents, in the box the view
/// draws it in ([`cadcraft_doc::entity_bounds_in`]): an annotative object seen through a layout
/// viewport of another scale is hit where that view puts it, not at the drawing's own scale.
fn box_polyline(d: &Drawing, e: &Entity, view: PickView<'_>) -> Option<Vec<Vec2>> {
    let b = cadcraft_doc::entity_bounds_bounded(d, e, 0, view.anno);
    if b.is_empty() {
        return None;
    }
    let c = b.corners();
    Some(vec![c[0], c[1], c[2], c[3], c[0]])
}

/// `e` as the view draws it: an annotative object at the view's annotation scale, as
/// `render::draw::entity_parts` scales it, or `None` where the view hides it (an unsupported scale
/// with `ANNOALLVISIBLE` 0). The scaled copy's scale list is cleared, as the renderer clears it, so
/// it cannot be scaled twice.
fn shown<'a>(d: &Drawing, e: &'a Entity, view: PickView<'_>) -> Option<std::borrow::Cow<'a, Entity>> {
    if !cadcraft_doc::is_annotative(e) {
        return Some(std::borrow::Cow::Borrowed(e));
    }
    // The copy's own bytes are charged before it is made: a hostile object's strings and
    // attributes are cloned whole, and a pick runs on every mouse move.
    if cadcraft_doc::anno_work(e) > crate::image_lock::MAX_ANNO_WORK {
        return None;
    }
    match d.anno_draw_for(e, view.anno) {
        cadcraft_doc::AnnoDraw::Hidden => None,
        cadcraft_doc::AnnoDraw::Plain => Some(std::borrow::Cow::Borrowed(e)),
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
            let mut s = d.anno_placed(e, factor, by);
            s.common.anno_scales.clear();
            Some(std::borrow::Cow::Owned(s))
        }
    }
}

/// A dimension, multileader or block kept as read that draws a block: the geometry the renderer
/// draws from its content. A drawn locked image makes its own bounding box an imaginary target,
/// so the box is not added here. The second value says whether those image targets are the whole
/// set, or a walk limit left some out.
fn hit_boxed(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> (Vec<Vec<Vec2>>, bool) {
    container_hit(d, e, tol, false, view, facts, work)
}

/// What a container the renderer expands block content through is hit on: the geometry its
/// definition draws — filled triangles, rays and construction lines, and every other primitive as
/// the drawing hits it — with images decided by the renderer exactly as the drawing's own build
/// decides them (pixels, frame and missing-pixel lines follow IMAGEFRAME and the raster), and each
/// locked image leaf's painted boundary ([`crate::image_lock::leaf_hit_scan`]). The leaf walk adds
/// only locked pictures; an unlocked one keeps its ordinary targets, also when it is
/// clipped or unloaded. `text` draws the container's own text glyphs; `view` gives the contents
/// the layers and annotation scale the drafter sees them through.
fn container_hit(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    text: bool,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> (Vec<Vec<Vec2>>, bool) {
    // The display list is the ordinary block hit list: images, frames and missing-pixel lines
    // decided by the renderer, with only locked pictures left out. A locked picture's pixels and
    // frame are no target of their own; the leaf walk below supplies its painted boundary.
    // The exact build draws on the probe's own allowance. A stopped list supplies no hit
    // geometry. The paid painted edges below are a separate result.
    let list = work.with_remaining(|left| {
        cadcraft_render::build_entities_in_viewport_within(
            d,
            std::iter::once(e),
            &cadcraft_render::Options { tolerance: tol, text, images: true, skip_locked_images: true, linetypes: false, ..Default::default() },
            view.frozen,
            left,
        )
    });
    let mut complete = !list.truncated;
    let mut v: Vec<Vec<Vec2>> = Vec::new();
    let prims = if complete { list.prims.as_slice() } else { &[] };
    for p in prims {
        match p.kind {
            cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => {
                // Use the same fill boundary as ordinary selection. The outline sorts its edges,
                // so charge for that work before extracting them from the bounded display list.
                let count = list.points(p).len();
                let cost = count.saturating_mul(1 + count.max(1).ilog2() as usize);
                let outlines = work.with_remaining(|left| {
                    *left = left.checked_sub(cost)?;
                    Some(list.fill_outlines(p))
                });
                match outlines {
                    Some(outlines) => v.extend(outlines),
                    None => complete = false,
                }
            }
            cadcraft_render::Kind::Infinite { ray } => {
                if let [base, dir] = list.points(p) {
                    let far = 1e9;
                    v.push(vec![if ray { *base } else { *base - *dir * far }, *base + *dir * far]);
                }
            }
            // An image's points are its unclipped corners: it is hit on the outline of what it
            // shows, so a clipped-away part doesn't pick the reference.
            cadcraft_render::Kind::Image { index } => match list.images.get(index as usize) {
                Some(img) if img.clips.is_empty() => {
                    let [a, b, c, d] = img.corners();
                    v.push(vec![a, b, c, d, a]);
                }
                Some(img) => match shown_image_tris_within(img, work) {
                    Some(tris) => v.extend(tris.as_chunks::<3>().0.iter().map(|t| vec![t[0], t[1], t[2], t[0]])),
                    None => complete = false,
                },
                None => {}
            },
            _ => v.push(list.points(p).to_vec()),
        }
    }
    // A locked picture keeps only the boundary of its painted area: its pixels, frame and
    // missing-pixel diagonals are withdrawn, and the walk is the one place that edge is added.
    // The scan comes from the probe's one allowance and is paid for once, however many of the
    // probe's tests ask for it.
    if crate::image_lock::is_image_container(e) {
        let (hits, whole) = &*work.hits(d, e, view, facts);
        for hit in hits {
            v.extend(hit.edges.iter().cloned());
        }
        complete &= *whole;
    }
    (v, complete)
}

/// Whether this view draws a locked picture through `e` ([`crate::image_lock::ProbeWork::gate`]).
/// Every route checks this once per entity and then takes either the lock's bounded path or the
/// ordinary code below, so an object whose locked pictures this view does not draw keeps ordinary
/// results on every route.
fn gate(
    d: &Drawing,
    e: &Entity,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> bool {
    work.gate(d, e, view, facts)
}

/// Whether the hit geometry of `e` is kept ([`drawn_geometry`]): a dimension, a multileader or
/// a dimension kept as read that draws its block.
fn drawn_from_cache(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Dimension(_) | EntityKind::MLeader(_)) || draws_a_block(e)
}

/// What is drawn of a dimension or multileader ([`drawn_from_cache`]) through the layout
/// viewport `view`, its hit polylines, its box and the boxes around its text
/// ([`text_outlines_of`]), kept (`hit_geom_cache`): a dimension takes ~100 times a line to draw,
/// laying out its text again for the box around it took longer still, and the rollover highlight
/// measures every one whose box holds the cursor on every move (a thousand on a structural plan).
fn drawn_geometry<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> std::sync::Arc<hit_geom_cache::Hit> {
    let frozen = view.frozen();
    hit_geom_cache::get(d, e, tol, frozen, || {
        let bounds = bounds_in(d, e, None, view);
        let list = cadcraft_render::build_entities_in_viewport(
            d,
            std::iter::once(e),
            &cadcraft_render::Options { tolerance: tol, text: false, linetypes: false, ..Default::default() },
            frozen,
        );
        // Picked on what they draw (their text inside its box, see `in_text`), not on their
        // bounding box: its edges run through empty space, out to a dimension's definition
        // points or a block's farthest object. A fill (a SOLID, TRACE, solid hatch or
        // arrowhead) and a text background (DIMTFILL, a Mask) are drawn without an outline,
        // so they are hit on the closed boundary of what they cover: a triangle list read as
        // one polyline missed each triangle's closing edge and joined one triangle to the
        // next through empty space (a background's diagonal across its text).
        let polys = list
            .prims
            .iter()
            .flat_map(|p| match p.kind {
                cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => list.fill_outlines(p),
                _ => vec![list.points(p).to_vec()],
            })
            .collect();
        let text = text_outlines_of(d, e, view);
        let (list, image_tris) = hit_geom_cache::fills_only(list);
        hit_geom_cache::Hit { list, image_tris, polys, bounds, text }
    })
}

/// The box a selection through the layout viewport `view` that only has to touch `e` passes over
/// it by, where `b` is the box of what that viewport draws of it ([`bounds_in`]): `b`, and for a
/// dimension drawn from a block also the room of the text in that block that the viewport leaves
/// out ([`ViewportBounds::leaves_out`]) and the drawing itself shows. It is only the cheap test
/// before the hit geometry, never a line the object is hit along: its edges run through empty
/// space. Text the drawing hides (its own invisible flag, a layer frozen for the whole drawing or
/// turned off) has no room in it. A window and a window polygon still need only what the viewport
/// draws inside them ([`in_window_in`], [`select_polygon_in`]).
fn outline_in(d: &Drawing, e: &Entity, view: &ViewportBounds<'_>, b: Bounds2) -> Bounds2 {
    let EntityKind::Dimension(dm) = &e.kind else { return b };
    if view.frozen().is_empty() {
        return b;
    }
    let Some(blk) = dm.block.as_ref().and_then(|n| d.block(n)) else { return b };
    let at = dm.insertion_point.xy();
    let shown = |part: &Entity| part.common.visible && d.layer(&part.common.layer).is_none_or(|l| !l.frozen && l.on);
    let mut out = b;
    for part in
        blk.entities.iter().filter(|part| matches!(part.kind, EntityKind::Text(_) | EntityKind::MText(_)) && view.leaves_out(part) && shown(part))
    {
        let t = entity_bounds(d, part, 0);
        if !t.is_empty() {
            out = out.union(&Bounds2::from_points([t.min + at, t.max + at]));
        }
    }
    out
}

/// What the layout viewport that freezes the layers in `frozen` draws of the block reference `e`
/// (none frozen: what the drawing shows), for hit testing at `tol`, and the polylines it is hit
/// along ([`insert_polylines`]).
///
/// Building it tessellates the whole block, every nested block and every glyph of its text, and
/// outlines every fill: a floor plan kept as one block took milliseconds per call, and the
/// rollover highlight calls this on every cursor move over the reference. The result is cached
/// (`hit_geom_cache`) for as long as nothing it is built from has changed, with the boxes around
/// its text ([`text_outlines_of`]).
fn insert_geometry(d: &Drawing, e: &Entity, tol: f64, frozen: &[String]) -> std::sync::Arc<hit_geom_cache::Hit> {
    hit_geom_cache::get(d, e, tol, frozen, || {
        let list = cadcraft_render::build_entities_in_viewport(
            d,
            std::iter::once(e),
            &cadcraft_render::Options { tolerance: tol, linetypes: false, ..Default::default() },
            frozen,
        );
        let text = text_outlines_of(d, e, &ViewportBounds::new(frozen));
        let polys = insert_polylines(&list);
        let (list, image_tris) = hit_geom_cache::fills_only(list);
        hit_geom_cache::Hit { list, image_tris, polys, bounds: Bounds2::EMPTY, text }
    })
}

/// The polylines a block reference is hit along, from what it draws (`list`).
fn insert_polylines(list: &cadcraft_render::DisplayList) -> hit_geom_cache::Polylines {
    list.prims
        .iter()
        .flat_map(|p| match p.kind {
            // A fill is drawn without an outline: it is hit on the closed boundary of what it
            // covers, not on each triangle (a SOLID's diagonal is no edge of it).
            cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => list.fill_outlines(p),
            cadcraft_render::Kind::Infinite { ray } => match list.points(p) {
                [base, dir] => {
                    let far = 1e9;
                    vec![vec![if ray { *base } else { *base - *dir * far }, *base + *dir * far]]
                }
                _ => Vec::new(),
            },
            // An image's points are its unclipped corners: it is hit on the outline of what
            // it shows, so a clipped-away part doesn't pick the reference.
            cadcraft_render::Kind::Image { index } => match list.images.get(index as usize) {
                Some(img) if img.clips.is_empty() => {
                    let [a, b, c, d] = img.corners();
                    vec![vec![a, b, c, d, a]]
                }
                Some(img) => shown_image_tris(img).as_chunks::<3>().0.iter().map(|t| vec![t[0], t[1], t[2], t[0]]).collect(),
                None => Vec::new(),
            },
            _ => vec![list.points(p).to_vec()],
        })
        .collect()
}

/// Hit geometry of the objects that are slow to draw (block references, dimensions, multileaders):
/// kept between calls, because the rollover highlight measures every candidate under the cursor on
/// every cursor move, and a structural plan has a thousand running dimensions whose boxes cover
/// most of it.
///
/// An entry is reused only while the object itself (compared by value), how it draws where it
/// is (an annotative object draws 1:1 in a layout and at the annotation scale in model space,
/// [`Drawing::anno_draw`]; a dimension's text scales by a negative DIMLFAC only in a layout), the
/// tolerance and the context it is drawn in are unchanged: the frozen
/// layers, every block definition (by identity, as [`crate::spatial`] keys its index), the loaded
/// images (by identity), the hidden objects, the header, the drawing tables the renderer reads and
/// the fonts installed and substituted. A stale entry can therefore never be returned, whatever
/// made the change (a command, a prompt, undo, a script, a font setting). The context is compared
/// once per [`scope`] (one pick or selection) rather than once per object; outside a scope it is
/// compared on every call. It refers to the block definitions and loaded images without keeping
/// them alive, and keeps no image's pixels ([`Hit::image_tris`]), so a closed drawing's are
/// freed. An object too large to keep is drawn once per scope, as before the cache, not once
/// per test of it.
mod hit_geom_cache {
    use std::cell::{Cell, RefCell};
    use std::collections::{BTreeSet, HashMap};
    use std::marker::PhantomData;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, Weak};

    use cadcraft_doc::{
        AnnoDraw, AnnoScale, Block, DimStyle, Drawing, Entity, Handle, Header, Layer, Linetype, MLeaderStyle, MLineStyle, NamedList, RastersRef,
        TableStyle, TextStyle,
    };
    use cadcraft_geom::{Bounds2, Vec2};
    use cadcraft_render::DisplayList;

    /// An object's hit geometry: the fills drawn of it ([`fills_only`]), the part of each image it
    /// shows, the polylines it is hit along (worked out from what is drawn, fills by their
    /// outlines), its box when that is kept with it (`EMPTY` when not) and the boxes around its
    /// text (`super::text_outlines_of`).
    pub(super) struct Hit {
        pub list: DisplayList,
        /// Triangles (three points each) covering what its images show
        /// (`super::shown_image_tris`): where they are is all a hit test reads of an image, so
        /// their pixels, which can run to hundreds of megabytes and belong to the drawing, are not
        /// kept.
        pub image_tris: Vec<Vec2>,
        pub polys: Polylines,
        pub bounds: Bounds2,
        pub text: Vec<Vec<Vec2>>,
    }

    /// Polylines kept flat: their points in one allocation rather than one each. A block
    /// reference whose pattern hatches draw a hundred thousand short lines kept a quarter of its
    /// size in the bookkeeping of the separate lists.
    #[derive(Default)]
    pub(super) struct Polylines {
        pts: Vec<Vec2>,
        ends: Vec<usize>,
    }

    impl Polylines {
        pub fn iter(&self) -> impl Iterator<Item = &[Vec2]> + '_ {
            let mut start = 0;
            self.ends.iter().map(move |&end| {
                let pl = self.pts.get(start..end).unwrap_or(&[]);
                start = end;
                pl
            })
        }

        pub fn to_vecs(&self) -> Vec<Vec<Vec2>> {
            self.iter().map(<[Vec2]>::to_vec).collect()
        }
    }

    impl FromIterator<Vec<Vec2>> for Polylines {
        fn from_iter<I: IntoIterator<Item = Vec<Vec2>>>(iter: I) -> Self {
            let mut out = Polylines::default();
            for pl in iter {
                out.pts.extend(pl);
                out.ends.push(out.pts.len());
            }
            out.pts.shrink_to_fit();
            out.ends.shrink_to_fit();
            out
        }
    }

    /// What a hit test reads of a display list once the polylines are worked out from it: its
    /// fills (by their triangles), and the triangles covering what its images show ([`Hit::image_tris`]).
    /// Its lines, already in the polylines, are dropped rather than kept twice, and its images'
    /// pixels are not kept at all.
    pub(super) fn fills_only(mut list: DisplayList) -> (DisplayList, Vec<Vec2>) {
        use cadcraft_render::Kind;
        let images = list
            .prims
            .iter()
            .filter_map(|p| match p.kind {
                Kind::Image { index } => list.images.get(index as usize),
                _ => None,
            })
            .flat_map(super::shown_image_tris)
            .collect();
        list.prims.retain(|p| matches!(p.kind, Kind::Tris | Kind::Mask));
        list.prims.shrink_to_fit();
        list.verts = Vec::new();
        list.images = Vec::new();
        list.prim_layers = Vec::new();
        list.texts = Vec::new();
        list.pens = Vec::new();
        (list, images)
    }

    impl std::ops::Deref for Hit {
        type Target = DisplayList;
        fn deref(&self) -> &DisplayList {
            &self.list
        }
    }

    /// Bytes kept, over all entries ([`bytes`]), before the cache starts over.
    const MAX_BYTES: usize = 64 << 20;
    /// An entry larger than this is not kept: the object is drawn again each time, as without the
    /// cache, rather than pushing out everything else.
    const MAX_ENTRY_BYTES: usize = MAX_BYTES / 8;

    /// About how many bytes an entry holds: the copy of the object it is checked against (by its
    /// serialised size, so a proxy object's tags and graphics, which can run to megabytes, count)
    /// and everything drawn and worked out from it.
    fn bytes(e: &Entity, h: &Hit) -> usize {
        use std::mem::{size_of, size_of_val};
        let entity = size_of::<Entity>() + serde_json::to_vec(e).map_or(0, |v| v.len());
        let l = &h.list;
        let list = size_of_val(&*l.prims)
            + size_of_val(&*l.verts)
            + size_of_val(&*l.tris)
            + size_of_val(&*l.images)
            + size_of_val(&*l.prim_layers)
            + size_of_val(&*l.texts)
            + size_of_val(&*l.pens);
        let polys = size_of_val(&*h.polys.pts) + size_of_val(&*h.polys.ends) + size_of_val(&*h.image_tris);
        let text = h.text.iter().map(|p| size_of::<Vec<Vec2>>() + size_of_val(&**p)).sum::<usize>();
        entity + list + polys + text
    }

    /// What an object's geometry depends on besides the object.
    struct Context {
        frozen: Vec<String>,
        /// Every block definition by name and identity: an allocation outlives its block while a
        /// `Weak` to it lives, so no other block can take its address.
        blocks: Vec<(String, Weak<Block>)>,
        header: Header,
        layers: NamedList<Layer>,
        linetypes: NamedList<Linetype>,
        text_styles: NamedList<TextStyle>,
        dim_styles: NamedList<DimStyle>,
        mleader_styles: Vec<MLeaderStyle>,
        table_styles: NamedList<TableStyle>,
        mline_styles: Vec<MLineStyle>,
        scales: Vec<AnnoScale>,
        /// The loaded images: an image without pixels is drawn crossed out.
        rasters: RastersRef,
        /// Objects hidden by HIDEOBJECTS draw nothing.
        hidden_objects: BTreeSet<Handle>,
        /// The fonts text is drawn with ([`cadcraft_fonts::ttf::revision`]): installed fonts and
        /// font substitution are session state, outside the drawing.
        fonts: [u64; 3],
    }

    impl Context {
        fn new(d: &Drawing, frozen: &[String]) -> Context {
            Context {
                frozen: frozen.to_vec(),
                blocks: d.blocks.iter().map(|(name, b)| (name.clone(), Arc::downgrade(b))).collect(),
                header: d.header.clone(),
                layers: d.layers.clone(),
                linetypes: d.linetypes.clone(),
                text_styles: d.text_styles.clone(),
                dim_styles: d.dim_styles.clone(),
                mleader_styles: d.mleader_styles.clone(),
                table_styles: d.table_styles.clone(),
                mline_styles: d.mline_styles.clone(),
                scales: d.scales.clone(),
                rasters: d.rasters.downgrade(),
                hidden_objects: d.hidden_objects.clone(),
                fonts: cadcraft_fonts::ttf::revision(),
            }
        }

        fn matches(&self, d: &Drawing, frozen: &[String]) -> bool {
            #[cfg(test)]
            COMPARISONS.set(COMPARISONS.get() + 1);
            self.frozen == frozen
                && self.blocks.len() == d.blocks.len()
                && self.blocks.iter().zip(d.blocks.iter()).all(|((ka, a), (kb, b))| ka == kb && Weak::as_ptr(a) == Arc::as_ptr(b))
                && self.layers == d.layers
                && self.header == d.header
                && self.text_styles == d.text_styles
                && self.dim_styles == d.dim_styles
                && self.linetypes == d.linetypes
                && self.mleader_styles == d.mleader_styles
                && self.table_styles == d.table_styles
                && self.mline_styles == d.mline_styles
                && self.scales == d.scales
                && self.rasters.is(&d.rasters)
                && self.hidden_objects == d.hidden_objects
                && self.fonts == cadcraft_fonts::ttf::revision()
        }
    }

    struct Cache {
        context: Context,
        generation: u64,
        entries: HashMap<(Handle, u64), Entry>,
        bytes: usize,
    }

    /// One object's geometry and what it was built from besides the context: the object, how it
    /// draws where it is ([`Drawing::anno_draw`]) and whether that is a layout (a dimension's
    /// text scales by a negative DIMLFAC only there), compared on each lookup.
    struct Entry {
        entity: Entity,
        anno: AnnoDraw,
        paper: bool,
        hit: Arc<Hit>,
        bytes: usize,
    }

    impl Entry {
        fn is_for(&self, e: &Entity, anno: &AnnoDraw, paper: bool) -> bool {
            self.anno == *anno && self.paper == paper && self.entity == *e
        }
    }

    #[cfg(not(test))]
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    static GENERATION: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        /// The drawing (address), frozen layers (address, length) of the open [`scope`], and the
        /// generation once a lookup in it has checked the context.
        static CURRENT: Cell<Option<(usize, usize, usize, Option<u64>)>> = const { Cell::new(None) };
        /// In the open [`scope`], the last object too large to keep ([`MAX_ENTRY_BYTES`]), with
        /// its tolerance: a pick reads an object's polylines and then its text boxes, and a
        /// window its polylines and then its fills, so without it such an object was drawn two or
        /// three times per cursor move. Dropped with the scope.
        static LARGE: RefCell<Option<((u64, (Handle, u64)), Entry)>> = const { RefCell::new(None) };
    }

    #[cfg(test)]
    thread_local! {
        /// How many times this thread compared a cache's context with a drawing.
        pub(super) static COMPARISONS: Cell<usize> = const { Cell::new(0) };
    }

    #[cfg(not(test))]
    fn lock() -> std::sync::MutexGuard<'static, Option<Cache>> {
        CACHE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    thread_local! {
        /// Tests run on parallel threads: each has a cache of its own, so no other test can
        /// start it over between two lookups (and a test pass because its entry was dropped).
        static CACHE: &'static Mutex<Option<Cache>> = Box::leak(Box::new(Mutex::new(None)));
    }

    #[cfg(test)]
    fn lock() -> std::sync::MutexGuard<'static, Option<Cache>> {
        CACHE.with(|c| *c).lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The generation of the cache that holds geometry for `d` seen through `frozen`, starting
    /// it over when the context changed.
    fn generation_for(d: &Drawing, frozen: &[String]) -> u64 {
        let mut cache = lock();
        if let Some(c) = cache.as_ref()
            && c.context.matches(d, frozen)
        {
            return c.generation;
        }
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        *cache = Some(Cache { context: Context::new(d, frozen), generation, entries: HashMap::new(), bytes: 0 });
        generation
    }

    /// While this lives, lookups for `d` through `frozen` compare the context only once, at the
    /// first of them: `d` is borrowed for as long, so it cannot change. Opening a scope costs
    /// nothing, so a pick that finds no slow-to-draw candidate never compares the context (on a
    /// drawing with thousands of blocks that comparison is most of a pick).
    pub(super) struct Scope<'a> {
        previous: Option<(usize, usize, usize, Option<u64>)>,
        previous_large: Option<((u64, (Handle, u64)), Entry)>,
        _drawing: PhantomData<&'a Drawing>,
        /// It restores its thread's scope when dropped, so it stays on that thread.
        _thread: PhantomData<*const ()>,
    }

    pub(super) fn scope<'a>(d: &'a Drawing, frozen: &'a [String]) -> Scope<'a> {
        let current = (std::ptr::from_ref(d) as usize, frozen.as_ptr() as usize, frozen.len(), None);
        Scope { previous: CURRENT.replace(Some(current)), previous_large: LARGE.take(), _drawing: PhantomData, _thread: PhantomData }
    }

    impl Drop for Scope<'_> {
        fn drop(&mut self) {
            CURRENT.set(self.previous);
            LARGE.set(self.previous_large.take());
        }
    }

    /// `e`'s geometry at `tol` through `frozen`, from the cache or else from `build`.
    pub(super) fn get(d: &Drawing, e: &Entity, tol: f64, frozen: &[String], build: impl FnOnce() -> Hit) -> Arc<Hit> {
        let here = (std::ptr::from_ref(d) as usize, frozen.as_ptr() as usize, frozen.len());
        let generation = match CURRENT.get() {
            Some((d_at, f_at, f_len, Some(generation))) if (d_at, f_at, f_len) == here => generation,
            Some((d_at, f_at, f_len, None)) if (d_at, f_at, f_len) == here => {
                let generation = generation_for(d, frozen);
                CURRENT.set(Some((d_at, f_at, f_len, Some(generation))));
                generation
            }
            _ => generation_for(d, frozen),
        };
        let key = (e.handle, tol.to_bits());
        let anno = d.anno_draw(e);
        let paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
        if let Some(c) = lock().as_ref()
            && c.generation == generation
            && let Some(entry) = c.entries.get(&key)
            && entry.is_for(e, &anno, paper)
        {
            return entry.hit.clone();
        }
        // In a scope, an object too large to keep that was just drawn ([`LARGE`]).
        let in_scope = CURRENT.get().is_some_and(|(d_at, f_at, f_len, _)| (d_at, f_at, f_len) == here);
        let large_key = (generation, key);
        if in_scope
            && let Some(hit) = LARGE
                .with_borrow(|l| l.as_ref().filter(|(k, entry)| *k == large_key && entry.is_for(e, &anno, paper)).map(|(_, entry)| entry.hit.clone()))
        {
            return hit;
        }
        // Build outside the lock so other threads aren't blocked.
        let hit = Arc::new(build());
        let size = bytes(e, &hit);
        if size > MAX_ENTRY_BYTES {
            if in_scope {
                LARGE.set(Some((large_key, Entry { entity: e.clone(), anno, paper, hit: hit.clone(), bytes: size })));
            }
            return hit;
        }
        if let Some(c) = lock().as_mut()
            && c.generation == generation
        {
            if c.bytes + size > MAX_BYTES {
                c.entries.clear();
                c.bytes = 0;
            }
            if let Some(old) = c.entries.insert(key, Entry { entity: e.clone(), anno, paper, hit: hit.clone(), bytes: size }) {
                c.bytes -= old.bytes;
            }
            c.bytes += size;
        }
        hit
    }
}

/// The part of an image its clips leave showing, as triangles (three points each); empty when a
/// clip has no outline to cut with.
fn shown_image_tris(img: &cadcraft_render::DImage) -> Vec<Vec2> {
    let [a, b, c, d] = img.corners();
    let mut tris = vec![a, b, c, a, c, d];
    for outline in &img.clips {
        let Some(clip) = cadcraft_render::clip::PolyClip::new(outline) else { return Vec::new() };
        tris = clip.clip_triangles(&tris);
        if tris.is_empty() {
            break;
        }
    }
    tris
}

/// [`shown_image_tris`] on the probe's exact allowance: every region construction and triangle
/// cut is charged before it runs, and `None` means the allowance refused the result. Only the
/// lock's exact selection paths use this; the ordinary crossing path keeps the cheap triangle
/// rule above.
fn shown_image_tris_within(img: &cadcraft_render::DImage, work: &crate::image_lock::ProbeWork) -> Option<Vec<Vec2>> {
    work.with_remaining(|left| {
        let limit = *left;
        let mut budget = cadcraft_render::WorkBudget::new(limit, cadcraft_render::MAX_DISPLAY_POINTS);
        let out = cadcraft_render::clip::image_triangles_bounded(img, &mut budget);
        *left = limit.saturating_sub(budget.spent().min(limit));
        out
    })
}

/// Whether a fill or an image of the block reference `e` reaches into the box `bx`, of what the
/// layout viewport that freezes the layers in `frozen` draws of it ([`insert_geometry`]).
fn insert_fill_hits_box(d: &Drawing, e: &Entity, bx: &Bounds2, tol: f64, frozen: &[String]) -> bool {
    let list = insert_geometry(d, e, tol, frozen);
    if !cadcraft_render::clip::clip_triangles(&list.image_tris, bx).is_empty() {
        return true;
    }
    list.prims.iter().any(|p| {
        if !matches!(p.kind, cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask) {
            return false;
        }
        list.points(p).as_chunks::<3>().0.iter().any(|t| {
            let triangle = [t[0], t[1], t[2]];
            bx.corners().iter().any(|q| point_in_polygon(&triangle, *q))
                || triangle.iter().any(|q| bx.contains(*q))
                || (0..3).any(|i| seg_hits_box(triangle[i], triangle[(i + 1) % 3], bx))
        })
    })
}

/// Whether a crossing box wholly inside a block reference's filled content reaches it: its drawn
/// fills and its unlocked pictures' pixels. A locked picture's interior is no target, so its
/// pixels are left out here; its painted boundary is still hit by [`container_hit`]. The list and
/// each picture's shown triangles are exact-selection work: a refusal or a truncated list is no
/// fill target.
fn locked_fill_hits_box(d: &Drawing, e: &Entity, bx: &Bounds2, tol: f64, view: PickView<'_>, work: &crate::image_lock::ProbeWork) -> bool {
    let Some(list) = locked_fill_list(d, e, tol, view, work) else { return false };
    list_fill_hits(&list, bx, |img| shown_image_tris_within(img, work)).unwrap_or(false)
}

fn locked_fill_list(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    work: &crate::image_lock::ProbeWork,
) -> Option<cadcraft_render::DisplayList> {
    if cadcraft_doc::is_annotative(e) && !probe_affords(work, cadcraft_doc::anno_work(e)) {
        return None;
    }
    let e = shown(d, e, view)?;
    let list = work.with_remaining(|left| {
        cadcraft_render::build_entities_in_viewport_within(
            d,
            std::iter::once(e.as_ref()),
            &cadcraft_render::Options { tolerance: tol, linetypes: false, skip_locked_images: true, ..Default::default() },
            view.frozen,
            left,
        )
    });
    (!list.truncated).then_some(list)
}

/// The outline test has already checked boundary crossings. When the probe lies inside a fill,
/// one of its vertices reaches a drawn triangle even when it misses every boundary.
fn locked_fill_hits_polygon(d: &Drawing, e: &Entity, probe: &PolygonProbe<'_>, view: PickView<'_>, work: &crate::image_lock::ProbeWork) -> bool {
    let Some(list) = locked_fill_list(d, e, probe.tol, view, work) else { return false };
    let Some(point) = probe.poly.first().copied() else { return false };
    list.prims.iter().any(|prim| {
        let triangles;
        let points = match prim.kind {
            cadcraft_render::Kind::Image { index } => {
                let Some(img) = list.images.get(index as usize) else { return false };
                let Some(shown) = shown_image_tris_within(img, work) else { return false };
                triangles = shown;
                &triangles
            }
            cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => list.points(prim),
            _ => return false,
        };
        points.as_chunks::<3>().0.iter().any(|triangle| point_in_polygon(triangle, point))
    })
}

/// Whether a display list's fills or shown image triangles reach into `bx`. `image_tris` answers
/// an image's visible triangles, or `None` when the caller's allowance refuses the cut.
fn list_fill_hits(
    list: &cadcraft_render::DisplayList,
    bx: &Bounds2,
    mut image_tris: impl FnMut(&cadcraft_render::DImage) -> Option<Vec<Vec2>>,
) -> Option<bool> {
    for p in &list.prims {
        if let cadcraft_render::Kind::Image { index } = p.kind {
            let Some(img) = list.images.get(index as usize) else { continue };
            let tris = image_tris(img)?;
            if !cadcraft_render::clip::clip_triangles(&tris, bx).is_empty() {
                return Some(true);
            }
            continue;
        }
        if !matches!(p.kind, cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask) {
            continue;
        }
        let hit = list.points(p).as_chunks::<3>().0.iter().any(|t| {
            let triangle = [t[0], t[1], t[2]];
            bx.corners().iter().any(|q| point_in_polygon(&triangle, *q))
                || triangle.iter().any(|q| bx.contains(*q))
                || (0..3).any(|i| seg_hits_box(triangle[i], triangle[(i + 1) % 3], bx))
        });
        if hit {
            return Some(true);
        }
    }
    Some(false)
}

/// What a whole-window proof can say: it is not this object, it cannot be made (the view hides
/// the object or the renderer truncated the list), or whether every part it draws is inside the
/// window. A refused proof selects nothing; it must never fall through to a bounded scan that
/// would prove the same untruncated thing from partial content.
enum DrawnProof {
    NotApplicable,
    Refused,
    /// Every part the renderer draws is inside (`true`), or one lies outside (`false`).
    Drawn(bool),
}

/// The window test a whole-window proof uses, so the rectangle window (convex, no hole) and the
/// polygon window (which can have a hole joined by a zero-width slit) differ only in the test.
trait WindowTest {
    /// Every drawn point and segment of `pl` stays inside. `closed` adds the side from the last
    /// point back to the first: the side a filled loop really draws.
    fn part(&mut self, pl: &[Vec2], closed: bool) -> bool;
    /// No area of the filled `ring` lies outside the window even though every side and point of
    /// it tests inside: a hole the window's own outline makes inside the fill.
    fn no_area_outside(&mut self, ring: &[Vec2]) -> bool;
    /// The window polygon when it can have a hole, for the picture painted-area test.
    fn polygon(&self) -> Option<&[Vec2]>;
    /// The same hole rule for a picture's painted area. The placed rectangle, the picture's own
    /// clip and every normal XCLIP region decide what is painted, even when the boundary walk
    /// returned open pieces.
    fn no_picture_area_outside(&mut self, picture: &crate::image_lock::PaintedPicture<'_>) -> bool;
    /// A fill or mask triangle when the window is proved simple and strictly convex: whether all
    /// three vertices are inside or on the boundary. `None` asks for the full part and hole proof.
    /// A triangle is the convex hull of its vertices, so a convex window that holds the vertices
    /// holds all of it, and a convex window has no hole.
    fn convex_triangle(&mut self, _tri: &[Vec2]) -> Option<bool> {
        None
    }
}

struct RectWindow<'a>(&'a Bounds2);

impl WindowTest for RectWindow<'_> {
    /// A rectangle is convex: endpoints inside imply every side inside, and it has no hole.
    fn part(&mut self, pl: &[Vec2], _closed: bool) -> bool {
        pl.iter().all(|p| self.0.contains(*p))
    }

    fn no_area_outside(&mut self, _ring: &[Vec2]) -> bool {
        true
    }

    fn polygon(&self) -> Option<&[Vec2]> {
        None
    }

    fn no_picture_area_outside(&mut self, _picture: &crate::image_lock::PaintedPicture<'_>) -> bool {
        true
    }
}

impl WindowTest for PolygonProof<'_> {
    fn part(&mut self, pl: &[Vec2], closed: bool) -> bool {
        PolygonProof::part(self, pl, closed)
    }

    fn no_area_outside(&mut self, ring: &[Vec2]) -> bool {
        PolygonProof::no_area_outside(self, ring)
    }

    fn polygon(&self) -> Option<&[Vec2]> {
        Some(self.poly)
    }

    fn no_picture_area_outside(&mut self, picture: &crate::image_lock::PaintedPicture<'_>) -> bool {
        PolygonProof::no_picture_area_outside(self, picture)
    }

    fn convex_triangle(&mut self, tri: &[Vec2]) -> Option<bool> {
        PolygonProof::convex_triangle(self, tri)
    }
}

/// The sound whole-window proof: everything the renderer draws for a block-content
/// container, text included, from its own display list. `NotApplicable` when the view does not
/// draw the reference or it shows no block content; `Drawn(false)` also covers a reference that
/// draws nothing, which a window does not certify.
///
/// The bounded hit and text scans are not the proof here: thousands of plain lines make their
/// visit caps stop early, and a window must still select the reference when it encloses every
/// drawn part, also when it holds a locked picture. The renderer's list is the content the canvas
/// draws, so an enclosure of all of it cannot leave a drawn part outside. The list is built from
/// the probe's one exact allowance: when it can fund the build the proof stands; a list the
/// allowance truncated proves nothing at all, and the proof refuses. When the painted-boundary
/// walk stops at a limit, its partial list proves nothing either: every picture's whole placed
/// rectangle, unclipped and through every placement and array copy, stands in as a sound
/// superset. `window` tests each drawn part, closing the loops that are filled.
fn drawn_window_proof(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    window: &mut dyn WindowTest,
    work: &crate::image_lock::ProbeWork,
) -> DrawnProof {
    let Some(shown) = shown(d, e, view) else { return DrawnProof::Refused };
    let e = shown.as_ref();
    if !crate::image_lock::is_image_container(e) {
        return DrawnProof::NotApplicable;
    }
    #[cfg(test)]
    WINDOW_PROOFS.with(|c| c.set(c.get().saturating_add(1)));
    // Drawn geometry, displayed text and the image frames the build strokes (per IMAGEFRAME), but
    // not the unclipped pixel rectangle: a picture's pixels are painted only inside its clip, and
    // that painted boundary is added below. A frame is drawn where the build draws it.
    let list = work.with_remaining(|left| {
        cadcraft_render::build_entities_in_viewport_within(
            d,
            std::iter::once(e),
            &cadcraft_render::Options {
                tolerance: tol.max(1e-9),
                text: true,
                images: false,
                image_frames: true,
                linetypes: false,
                ..Default::default()
            },
            view.frozen,
            left,
        )
    });
    if list.truncated {
        return DrawnProof::Refused;
    }
    // An infinite line or ray is `[base, direction]`: the direction is not a point, so it cannot
    // be tested for enclosure. The ordinary selection rule selects such a reference from its stored
    // box (infinite geometry contributes no extents); the proof keeps that answer by leaving the
    // infinite primitive out rather than reading its direction as geometry.
    let mut saw_any = false;
    for p in list.prims.iter().filter(|p| !matches!(p.kind, cadcraft_render::Kind::Infinite { .. })) {
        let points = list.points(p);
        if points.is_empty() {
            continue;
        }
        saw_any = true;
        match p.kind {
            // Filled content is triangles, not one long polyline: each triangle is a closed loop of
            // its own three sides, and no side joins one triangle to the next. The window's own
            // edges are then probed inside the triangle, which the sides alone cannot see when a
            // hole in the window lies over the fill.
            cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => {
                for tri in points.chunks(3) {
                    let closed = tri.len() == 3;
                    // A proved-convex window holds a triangle whose three vertices it holds; only
                    // this one part test is skipped, never a picture's boundary or hole proof.
                    if closed && let Some(inside) = window.convex_triangle(tri) {
                        if !inside {
                            return DrawnProof::Drawn(false);
                        }
                        continue;
                    }
                    if !window.part(tri, closed) || (closed && !window.no_area_outside(tri)) {
                        return DrawnProof::Drawn(false);
                    }
                }
            }
            // Strokes and open polylines draw only the segments they list; a closed shape repeats
            // its first point, so its closing side is already a listed segment.
            _ => {
                if !window.part(points, false) {
                    return DrawnProof::Drawn(false);
                }
            }
        }
    }
    // The boundary of every picture's painted area, clipped exactly as the build clips its pixels.
    // The same walk runs the window's edge rule on the painted area itself, so a hole in a clipped
    // picture is refused whether its boundary came back closed or as open pieces.
    // A refusal stops the walk and is final; an incomplete walk still falls back to the unclipped
    // rectangles below.
    // The painted-boundary walk draws on the probe's one allowance, so a reference the index
    // could not measure cannot start a fresh full walk in every window it is proved against.
    let scan = work.with_remaining(|left| {
        if window.polygon().is_some() {
            crate::image_lock::leaf_edge_scan_with_painted_within(
                d,
                e,
                cadcraft_geom::Mat3::IDENTITY,
                view,
                facts,
                &mut |picture: &crate::image_lock::PaintedPicture<'_>| window.no_picture_area_outside(picture),
                left,
            )
        } else {
            crate::image_lock::painted_edge_scan_within(d, e, cadcraft_geom::Mat3::IDENTITY, view, facts, left)
        }
    });
    if scan.window_refused {
        return DrawnProof::Drawn(false);
    }
    if scan.complete {
        for (_, _, edges) in scan.edges {
            for edge in &edges {
                saw_any = true;
                if !window.part(edge, false) {
                    return DrawnProof::Drawn(false);
                }
            }
        }
        return DrawnProof::Drawn(saw_any);
    }
    // The painted-boundary walk stopped at a limit (more picture outlines than the edge cap, or a
    // spent visit, clip or name allowance). Its partial list cannot prove the enclosure, so prove
    // it from a sound superset that does not depend on that walk: every picture's whole placed
    // rectangle, unclipped, through every placement and array copy, whether or not its pixels are
    // loaded and whatever IMAGEFRAME says. The rest of the renderer's list above is still tested.
    // This walk shares the probe's remaining allowance. It refuses the enclosure if either
    // that allowance or [`crate::image_lock::MAX_PROOF_VISITS`] stops it.
    let mut saw_picture = false;
    let finished = work.with_remaining(|left| {
        crate::image_lock::each_picture_rect(d, e, cadcraft_geom::Mat3::IDENTITY, view, facts, left, &mut |rect| {
            saw_picture = true;
            // The whole rectangle must be inside (superset enclosure), and no hole in the
            // window's own outline may lie inside it.
            window.part(rect, true) && window.no_area_outside(rect)
        })
    });
    DrawnProof::Drawn(finished && saw_picture)
}

/// The most line/window tests one polygon enclosure proof may spend: a hostile window or block
/// refuses (selects nothing) rather than making the proof unbounded.
const MAX_WINDOW_PROOF: usize = 8_000_000;

/// The most vertices a window may have and still be proved simple and convex for the fill fast
/// path. A larger window keeps the full edge and hole proof, so the pair scan stays bounded.
const MAX_CONVEX_VERTICES: usize = 256;

/// The sign of the turn `a`→`b`→`c`, when it is certain. `None` for a non-finite result or one
/// too close to zero to call: a collinear or nearly collinear turn falls back to the full proof.
fn certain_turn(a: Vec2, b: Vec2, c: Vec2) -> Option<i8> {
    let (x1, y1) = (b.x - a.x, b.y - a.y);
    let (x2, y2) = (c.x - a.x, c.y - a.y);
    let cross = x1 * y2 - y1 * x2;
    if !cross.is_finite() {
        return None;
    }
    // The rounding error of the two products is at most a few ulps of their magnitudes; a cross
    // inside that bound has no dependable sign.
    let scale = (x1 * y2).abs() + (y1 * x2).abs();
    if !scale.is_finite() || cross.abs() <= 8.0 * f64::EPSILON * scale {
        return None;
    }
    Some(if cross > 0.0 { 1 } else { -1 })
}

/// Whether two non-adjacent window edges are disjoint: no crossing, no touch, no overlap. An
/// uncertain orientation (collinear, touching or nearly so) is not proof of disjointness.
fn edges_disjoint(a: Vec2, b: Vec2, c: Vec2, d: Vec2, work: &mut usize) -> bool {
    *work = work.saturating_add(1);
    if *work > MAX_WINDOW_PROOF {
        return false;
    }
    // An exact bounding-box separation needs no orientation test.
    if a.x.max(b.x) < c.x.min(d.x) || c.x.max(d.x) < a.x.min(b.x) || a.y.max(b.y) < c.y.min(d.y) || c.y.max(d.y) < a.y.min(b.y) {
        return true;
    }
    *work = work.saturating_add(4);
    if *work > MAX_WINDOW_PROOF {
        return false;
    }
    let (Some(o1), Some(o2), Some(o3), Some(o4)) = (certain_turn(a, b, c), certain_turn(a, b, d), certain_turn(c, d, a), certain_turn(c, d, b))
    else {
        return false;
    };
    !(o1 != o2 && o3 != o4)
}

/// Prove the window polygon simple and strictly convex. One exact repeated closing vertex is
/// dropped; the vertex count, finite coordinates, nonzero edges, non-zero area, one turn direction
/// for every adjacent triple and disjointness of every pair of non-adjacent edges are proved. A
/// collinear side, an uncertain floating-point sign, a star, a hole reached by a slit, a repeated
/// winding, a touch or overlap, or an oversized window all refuse the fast path. Every step is
/// charged to `work`; a spent allowance is no proof.
fn prove_simple_convex(poly: &[Vec2], work: &mut usize) -> bool {
    if poly.len() > MAX_CONVEX_VERTICES.saturating_add(1) {
        return false;
    }
    let mut pts: Vec<Vec2> = poly.to_vec();
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    let n = pts.len();
    if !(3..=MAX_CONVEX_VERTICES).contains(&n) {
        return false;
    }
    *work = work.saturating_add(n);
    if *work > MAX_WINDOW_PROOF || !pts.iter().all(|p| p.is_finite()) {
        return false;
    }
    // No zero-length edge, and no edge whose vector is not finite.
    for i in 0..n {
        let (Some(a), Some(b)) = (pts.get(i), pts.get((i + 1) % n)) else { return false };
        if a == b || !(*b - *a).is_finite() {
            return false;
        }
    }
    // Non-zero area (the shoelace sum, charged once per vertex).
    *work = work.saturating_add(n);
    if *work > MAX_WINDOW_PROOF {
        return false;
    }
    let mut area2 = 0.0f64;
    for i in 0..n {
        let (Some(a), Some(b)) = (pts.get(i), pts.get((i + 1) % n)) else { return false };
        area2 += a.x * b.y - b.x * a.y;
    }
    if !area2.is_finite() || area2 == 0.0 {
        return false;
    }
    // Strictly convex: every adjacent turn has the same certain direction.
    let mut direction = 0i8;
    for i in 0..n {
        let (Some(a), Some(b), Some(c)) = (pts.get(i), pts.get((i + 1) % n), pts.get((i + 2) % n)) else { return false };
        *work = work.saturating_add(1);
        if *work > MAX_WINDOW_PROOF {
            return false;
        }
        let Some(turn) = certain_turn(*a, *b, *c) else { return false };
        if direction == 0 {
            direction = turn;
        } else if direction != turn {
            return false;
        }
    }
    if direction == 0 {
        return false;
    }
    // Simple: no two non-adjacent edges cross, touch or overlap.
    for i in 0..n {
        for j in (i + 1)..n {
            if j == (i + 1) % n || (j + 1) % n == i {
                continue;
            }
            let (Some(a), Some(b), Some(c), Some(d)) = (pts.get(i), pts.get((i + 1) % n), pts.get(j), pts.get((j + 1) % n)) else {
                return false;
            };
            if !edges_disjoint(*a, *b, *c, *d, work) {
                return false;
            }
        }
    }
    true
}

/// The one proof of a window polygon, shared by every candidate of the query: whether it is simple
/// and strictly convex, and what the proof cost. Each candidate's proof pays that cost from its own
/// allowance, so the proof cannot run unbounded even when many candidates ask.
#[derive(Clone, Copy)]
struct ConvexWindow {
    proved: bool,
    cost: usize,
}

fn window_convex(poly: &[Vec2]) -> ConvexWindow {
    let mut cost = 0usize;
    let proved = prove_simple_convex(poly, &mut cost);
    #[cfg(test)]
    if proved {
        CONVEX_WINDOWS.with(|c| c.set(c.get().saturating_add(1)));
    }
    ConvexWindow { proved, cost }
}

/// Whether the straight segment `a`..`b` stays inside the simple window `poly`. Testing only its
/// endpoints is not sound for a concave window: a chord between two vertices can run outside
/// through a notch, and a touch at its own endpoints is ignored by the crossing test. Every
/// interval between consecutive window crossings is tested at its midpoint instead.
fn in_or_on_polygon(poly: &[Vec2], p: Vec2, work: &mut usize) -> bool {
    if point_in_polygon(poly, p) {
        return true;
    }
    // The window is closed: a point exactly on its boundary is inside. `point_in_polygon`'s
    // half-open rule can call some boundary points outside.
    for i in 0..poly.len() {
        let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % poly.len())) else { return false };
        *work = work.saturating_add(1);
        if *work > MAX_WINDOW_PROOF {
            return false;
        }
        let ab = *b - *a;
        let len2 = ab.x * ab.x + ab.y * ab.y;
        if len2.is_finite() && len2 > 0.0 {
            let t = ((p - *a).dot(ab)) / len2;
            if (0.0..=1.0).contains(&t) && (*a + ab * t).dist(p) <= 1e-9 {
                return true;
            }
        }
    }
    false
}

fn segment_inside_polygon(poly: &[Vec2], a: Vec2, b: Vec2, work: &mut usize) -> bool {
    if !a.is_finite() || !b.is_finite() || !in_or_on_polygon(poly, a, work) || !in_or_on_polygon(poly, b, work) {
        return false;
    }
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    if !(len2.is_finite() && len2 > 0.0) {
        return a == b;
    }
    let mut ts = vec![0.0f64, 1.0];
    for i in 0..poly.len() {
        let (Some(c0), Some(c1)) = (poly.get(i), poly.get((i + 1) % poly.len())) else { return false };
        *work = work.saturating_add(1);
        if *work > MAX_WINDOW_PROOF {
            return false;
        }
        if let Some(x) = cadcraft_geom::line_line(&Line::new(a, b), &Line::new(*c0, *c1)) {
            let t = ((x - a).dot(d)) / len2;
            if t.is_finite() {
                ts.push(t.clamp(0.0, 1.0));
            }
        }
    }
    ts.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    for w in ts.windows(2) {
        let (Some(t0), Some(t1)) = (w.first(), w.get(1)) else { return false };
        if t1 > t0 {
            let middle = t0 + (t1 - t0) / 2.0;
            let p = a + d * middle;
            *work = work.saturating_add(poly.len());
            if middle <= *t0 || middle >= *t1 || p == a + d * *t0 || p == a + d * *t1 || *work > MAX_WINDOW_PROOF || !in_or_on_polygon(poly, p, work)
            {
                return false;
            }
        }
    }
    true
}

/// One polygon enclosure proof: whether every tested point and segment stays inside the simple
/// window `poly`. The work allowance is shared across every part one query tests — the renderer's
/// list and, when the picture walk stops at a limit, the streamed picture rectangles — so a
/// hostile window or block refuses instead of spending unbounded work .
struct PolygonProof<'a> {
    poly: &'a [Vec2],
    work: usize,
    /// Parameters on each window edge where another window edge crosses, touches or overlaps it:
    /// the places where a point beside the edge can change its inside/outside answer. They do not
    /// depend on the part, so one proof builds them at most once, on the first hole rule that can
    /// need a piece.
    cuts: Option<Vec<Vec<f64>>>,
    /// The window was proved simple and strictly convex: a fill or mask triangle is inside when
    /// its three vertices are. The proof itself is made once per window and shared.
    convex: bool,
}

impl<'a> PolygonProof<'a> {
    #[cfg(test)]
    fn new(poly: &'a [Vec2]) -> Self {
        PolygonProof { poly, work: 0, cuts: None, convex: false }
    }

    /// A proof for `poly` that shares the window's one convexity proof. Its cost is charged to
    /// this candidate's allowance, so a hostile window cannot escape the bound.
    fn new_with(poly: &'a [Vec2], convex: ConvexWindow) -> Self {
        PolygonProof { poly, work: convex.cost, cuts: None, convex: convex.proved }
    }

    /// [`PolygonProof::part`] without a closing side: an open drawn chain. Test-only: the
    /// production proof feeds [`WindowTest::part`] so filled loops close.
    #[cfg(test)]
    fn enclosed(&mut self, pl: &[Vec2]) -> bool {
        self.part(pl, false)
    }

    /// The proved-convex fill path: three vertices, the present inside-or-boundary policy, and no
    /// per-edge or hole work. `None` without the proof, so every other window keeps the full test.
    fn convex_triangle(&mut self, tri: &[Vec2]) -> Option<bool> {
        if !self.convex || tri.len() != 3 {
            return None;
        }
        let n = self.poly.len();
        if n < 3 {
            return Some(false);
        }
        let mut inside = true;
        for p in tri {
            // Charged like every tested point in `part`, plus whatever the boundary walk spends.
            self.work = self.work.saturating_add(n);
            if self.work > MAX_WINDOW_PROOF || !p.is_finite() || !in_or_on_polygon(self.poly, *p, &mut self.work) {
                inside = false;
                break;
            }
        }
        #[cfg(test)]
        CONVEX_TRIANGLES.with(|c| c.set(c.get().saturating_add(1)));
        Some(inside)
    }

    /// Every point of `pl` and every side between them stays inside; `closed` adds the side from
    /// the last point back to the first, which a filled loop really draws.
    fn part(&mut self, pl: &[Vec2], closed: bool) -> bool {
        let poly = self.poly;
        if poly.len() < 3 {
            return false;
        }
        for p in pl {
            self.work = self.work.saturating_add(poly.len());
            if self.work > MAX_WINDOW_PROOF || !p.is_finite() || !in_or_on_polygon(poly, *p, &mut self.work) {
                return false;
            }
        }
        for w in pl.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            if !segment_inside_polygon(poly, *a, *b, &mut self.work) {
                return false;
            }
        }
        if closed
            && let (Some(a), Some(b)) = (pl.last(), pl.first())
            && a != b
            && !segment_inside_polygon(poly, *a, *b, &mut self.work)
        {
            return false;
        }
        true
    }

    /// The hole rule for a closed filled part: a window polygon can leave part of the
    /// fill outside while every side and point of it tests inside — a hole drawn in the same
    /// turning direction as the outer ring, one whose corners all lie on the fill's sides, or one
    /// drawn exactly along its outline. Probe the window's own edges where they pass through the
    /// part (see [`PolygonProof::area_outside`]).
    fn no_area_outside(&mut self, ring: &[Vec2]) -> bool {
        if ring.len() < 3 {
            return true;
        }
        let mut work = self.work;
        let ok = self.area_outside(&RingProbe(ring), &mut work);
        self.work = work;
        ok
    }

    /// The picture's painted area, not the boundary pieces the walk returned: the placed rectangle,
    /// the picture's own clip and every normal XCLIP region. A point on a boundary is not strictly
    /// inside.
    fn no_picture_area_outside(&mut self, picture: &crate::image_lock::PaintedPicture<'_>) -> bool {
        let mut work = self.work;
        let ok = self.area_outside(picture, &mut work);
        self.work = work;
        ok
    }

    /// A filled area is outside the window somewhere inside itself exactly when a piece of a
    /// window edge passes through or along it with that outside side inside the fill. Every window
    /// edge whose box meets the fill's box is cut where its answer can change — at a boundary
    /// segment of the fill, at the ends of a boundary segment that lies along it, and where another
    /// window edge crosses, touches or overlaps it — and the two points a small distance either
    /// side of each piece's middle are tested. A point strictly inside the fill and not inside or
    /// on the window refuses. A slit has the window on both sides, so neither point refuses there.
    ///
    /// One box test skips a window edge whose own segment cannot come within the probe distance of
    /// the fill: only then can no probe point beside it lie inside the fill. A slanted edge's
    /// bounding box is large, so clipping the segment against the box expanded by the probe offset
    /// skips the many fills the edge merely flies over. Every other test is charged to the shared
    /// allowance, and the window-edge cuts are shared by every part of the proof. A hostile window
    /// refuses rather than running past that allowance or the cut memory bound.
    fn area_outside(&mut self, probe: &dyn EdgeProbe, work: &mut usize) -> bool {
        let poly = self.poly;
        let n = poly.len();
        if n < 3 {
            return true;
        }
        let rings = probe.rings();
        let Some(part) = rings.bounds(work) else { return false };
        if part.is_empty() {
            return true;
        }
        let offset = probe_offset(coordinate_scale(poly).max(bounds_scale(&part)));
        // The probe points sit exactly `offset` beside the edge, so a segment farther than that from
        // the part's box cannot have one inside the part: its bounding box alone may still cover it
        // (a slanted edge), but its own segment does not.
        let reach = part.expand(offset);
        for i in 0..n {
            let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % n)) else { return false };
            *work = work.saturating_add(1);
            if *work > MAX_WINDOW_PROOF {
                return false;
            }
            if cadcraft_render::clip::clip_segment(*a, *b, &reach).is_none() {
                continue;
            }
            // The cuts between window edges are the same for every part, so build them once per
            // proof. A window that encloses every part pays nothing for them.
            if self.cuts.is_none() {
                let Some(cuts) = window_edge_cuts(poly, work) else { return false };
                self.cuts = Some(cuts);
            }
            let Some(mut ts) = self.cuts.as_ref().and_then(|c| c.get(i)).cloned() else { return false };
            *work = work.saturating_add(ts.len());
            if *work > MAX_WINDOW_PROOF {
                return false;
            }
            if !rings.each_segment(&mut |c, d| {
                *work = work.saturating_add(1);
                if *work > MAX_WINDOW_PROOF {
                    return false;
                }
                let mut on_edge = [0.0f64; 2];
                let mut on_segment = [0.0f64; 2];
                let (count, _) = meet_params(*a, *b, c, d, offset, &mut on_edge, &mut on_segment);
                ts.extend_from_slice(&on_edge[..count]);
                true
            }) {
                return false;
            }
            ts.push(0.0);
            ts.push(1.0);
            ts.retain(|t| t.is_finite() && (0.0..=1.0).contains(t));
            // The sort is charged like the work it costs: a hostile fill boundary can leave many
            // cut parameters on one window edge.
            *work = work.saturating_add(ts.len().saturating_mul(sort_steps(ts.len())));
            if *work > MAX_WINDOW_PROOF {
                return false;
            }
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
            let ab = *b - *a;
            let len = ab.len();
            if !(len.is_finite() && len > 0.0) {
                continue;
            }
            let normal = Vec2::new(-ab.y, ab.x) / len;
            for w in ts.windows(2) {
                let (Some(t0), Some(t1)) = (w.first(), w.get(1)) else { return false };
                if t1 - t0 <= 1e-12 {
                    continue;
                }
                let middle = *a + ab * ((t0 + t1) / 2.0);
                for side in [-1.0, 1.0] {
                    let p = middle + normal * (side * offset);
                    match probe.strictly_inside(p, work) {
                        None => return false,
                        // Outside the fill, so this side proves nothing; inside the window is the
                        // answer a window that holds the fill gives. The window test itself is
                        // charged only when it runs.
                        Some(false) => {}
                        Some(true) => {
                            *work = work.saturating_add(n);
                            if *work > MAX_WINDOW_PROOF {
                                return false;
                            }
                            if !in_or_on_polygon(poly, p, work) {
                                return false;
                            }
                        }
                    }
                }
            }
        }
        true
    }
}

/// Whether `p` lies strictly inside the closed `ring`, charged to the shared allowance.
fn strictly_inside(ring: &[Vec2], p: Vec2, work: &mut usize) -> Option<bool> {
    *work = work.saturating_add(ring.len());
    if *work > MAX_WINDOW_PROOF {
        return None;
    }
    if !p.is_finite() || !point_in_polygon(ring, p) {
        return Some(false);
    }
    match on_ring_edge(ring, p, work) {
        // On the boundary is not *strictly* inside: a window may touch a filled edge or corner
        // while enclosing every drawn part (rule 2).
        Some(true) => Some(false),
        Some(false) => Some(true),
        None => None,
    }
}

/// A filled area the window's hole rule probes: its closed boundary outlines and its interior test.
/// A filled triangle or picture rectangle is one ring; a picture's painted area is the placed
/// rectangle, its own clip and every normal XCLIP outline together.
trait EdgeProbe {
    fn rings(&self) -> PartRings<'_>;
    /// Whether `p` is strictly inside the filled area (a boundary point is not). `None` when the
    /// shared allowance is spent.
    fn strictly_inside(&self, p: Vec2, work: &mut usize) -> Option<bool>;
}

/// The boundary outlines of an [`EdgeProbe`]: their union holds every boundary piece, so cutting at
/// all their segments cannot merge two pieces of a window edge that answer differently.
enum PartRings<'a> {
    One(&'a [Vec2]),
    Many(Vec<Vec<Vec2>>),
}

impl PartRings<'_> {
    /// The box of every boundary point, charged one unit per point; `None` when the shared
    /// allowance is spent.
    fn bounds(&self, work: &mut usize) -> Option<Bounds2> {
        let mut b = Bounds2::EMPTY;
        match self {
            PartRings::One(ring) => {
                *work = work.saturating_add(ring.len());
                if *work > MAX_WINDOW_PROOF {
                    return None;
                }
                for p in ring.iter() {
                    b.add(*p);
                }
            }
            PartRings::Many(rings) => {
                for ring in rings {
                    *work = work.saturating_add(ring.len());
                    if *work > MAX_WINDOW_PROOF {
                        return None;
                    }
                    for p in ring.iter() {
                        b.add(*p);
                    }
                }
            }
        }
        Some(b)
    }

    /// Visit every boundary segment, stopping when `visit` returns false.
    fn each_segment(&self, visit: &mut dyn FnMut(Vec2, Vec2) -> bool) -> bool {
        match self {
            PartRings::One(ring) => ring_segments(ring, visit),
            PartRings::Many(rings) => rings.iter().all(|ring| ring_segments(ring, visit)),
        }
    }
}

/// Visit every side of the closed ring `ring` (the side from the last point back to the first is
/// its own drawn side). A repeated closing point adds a zero-length side, which no cut mistakes.
fn ring_segments(ring: &[Vec2], visit: &mut dyn FnMut(Vec2, Vec2) -> bool) -> bool {
    let n = ring.len();
    if n < 2 {
        return true;
    }
    for i in 0..n {
        let (Some(a), Some(b)) = (ring.get(i), ring.get((i + 1) % n)) else { return false };
        if !visit(*a, *b) {
            return false;
        }
    }
    true
}

/// A filled triangle or picture rectangle: one closed ring of its own sides.
struct RingProbe<'a>(&'a [Vec2]);

impl EdgeProbe for RingProbe<'_> {
    fn rings(&self) -> PartRings<'_> {
        PartRings::One(self.0)
    }

    fn strictly_inside(&self, p: Vec2, work: &mut usize) -> Option<bool> {
        strictly_inside(self.0, p, work)
    }
}

impl EdgeProbe for crate::image_lock::PaintedPicture<'_> {
    fn rings(&self) -> PartRings<'_> {
        PartRings::Many(self.boundary_rings())
    }

    fn strictly_inside(&self, p: Vec2, work: &mut usize) -> Option<bool> {
        self.strictly_contains(p, work, MAX_WINDOW_PROOF)
    }
}

/// How far beside a window edge piece the hole rule probes. It is larger than the 1e-9 boundary
/// tolerance and than the rounding of the coordinates (64 ulps of the largest coordinate: 1.4e-5
/// at 1e9), and small against drawing features (1e-6 units at ordinary coordinates, a thousandth
/// of a 0.001-unit picture). Painted area whose whole part outside the window is thinner than this
/// is within the proof's stated tolerance.
fn probe_offset(scale: f64) -> f64 {
    (64.0 * f64::EPSILON * scale.abs()).max(1e-6)
}

/// The largest coordinate magnitude of `points`, for tolerances that follow the coordinates rather
/// than the feature size.
fn coordinate_scale(points: &[Vec2]) -> f64 {
    points.iter().fold(0.0f64, |s, p| s.max(p.x.abs()).max(p.y.abs()))
}

fn bounds_scale(b: &Bounds2) -> f64 {
    if b.is_empty() {
        return 0.0;
    }
    b.min.x.abs().max(b.min.y.abs()).max(b.max.x.abs()).max(b.max.y.abs())
}

/// The most cut parameters one proof may keep for the window's own edges (two megabytes of f64).
/// A window that crosses itself more than this refuses instead of growing the proof's memory
/// without bound.
const MAX_WINDOW_CUTS: usize = 262_144;

/// Comparisons a sort of `n` items is charged: at most `n × ceil(log2 n)`.
fn sort_steps(n: usize) -> usize {
    (usize::BITS.saturating_sub(n.leading_zeros()) as usize).max(1)
}

/// The parameters on every window edge where another window edge crosses, touches or overlaps it.
/// Building them is one bounded pass per proof; a part pays only for the slices it reads.
fn window_edge_cuts(poly: &[Vec2], work: &mut usize) -> Option<Vec<Vec<f64>>> {
    let n = poly.len();
    if n < 3 {
        return None;
    }
    *work = work.saturating_add(n);
    if *work > MAX_WINDOW_PROOF {
        return None;
    }
    let on_line = probe_offset(coordinate_scale(poly));
    let mut cuts: Vec<Vec<f64>> = vec![Vec::new(); n];
    let mut stored = 0usize;
    for i in 0..n {
        let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % n)) else { return None };
        for j in (i + 1)..n {
            let (Some(c), Some(d)) = (poly.get(j), poly.get((j + 1) % n)) else { return None };
            *work = work.saturating_add(1);
            if *work > MAX_WINDOW_PROOF {
                return None;
            }
            let mut on_i = [0.0f64; 2];
            let mut on_j = [0.0f64; 2];
            let (ni, nj) = meet_params(*a, *b, *c, *d, on_line, &mut on_i, &mut on_j);
            stored = stored.saturating_add(ni).saturating_add(nj);
            if stored > MAX_WINDOW_CUTS {
                return None;
            }
            if let Some(v) = cuts.get_mut(i) {
                v.extend_from_slice(&on_i[..ni]);
            }
            if let Some(v) = cuts.get_mut(j) {
                v.extend_from_slice(&on_j[..nj]);
            }
        }
    }
    for c in &mut cuts {
        c.retain(|t| t.is_finite() && (0.0..=1.0).contains(t));
        *work = work.saturating_add(c.len().saturating_mul(sort_steps(c.len())));
        if *work > MAX_WINDOW_PROOF {
            return None;
        }
        c.sort_by(f64::total_cmp);
        c.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
    }
    *work = work.saturating_add(stored);
    if *work > MAX_WINDOW_PROOF {
        return None;
    }
    Some(cuts)
}

/// Where the segment `c`→`d` meets the segment `a`→`b`: the crossing or touch parameter on each
/// (one each), or both ends of a collinear overlap. A tolerance on the segment parameters is the
/// existing [`cadcraft_geom::line_line`] rule; `on_line` is how far off the line the other segment
/// may lie and still count as lying along it. The routine is shared by cuts against a fill's
/// boundary and by cuts between two window edges.
fn meet_params(a: Vec2, b: Vec2, c: Vec2, d: Vec2, on_line: f64, on_ab: &mut [f64; 2], on_cd: &mut [f64; 2]) -> (usize, usize) {
    if let Some((_p, t, u)) = cadcraft_geom::line_line_infinite(a, b, c, d) {
        let eps = 1e-9;
        return if t.is_finite() && u.is_finite() && (-eps..=1.0 + eps).contains(&t) && (-eps..=1.0 + eps).contains(&u) {
            on_ab[0] = t.clamp(0.0, 1.0);
            on_cd[0] = u.clamp(0.0, 1.0);
            (1, 1)
        } else {
            (0, 0)
        };
    }
    // Parallel: only a collinear overlap meets, and it changes the answer at both of its ends.
    let ab = b - a;
    let len = ab.len();
    let len2 = len * len;
    let cd = d - c;
    let clen2 = cd.len2();
    if !(len2.is_finite() && len2 > 0.0 && clen2.is_finite() && clen2 > 0.0) {
        return (0, 0);
    }
    if (c - a).cross(ab).abs() / len > on_line || (d - a).cross(ab).abs() / len > on_line {
        return (0, 0);
    }
    let (tc, td) = ((c - a).dot(ab) / len2, (d - a).dot(ab) / len2);
    let (lo, hi) = (tc.min(td), tc.max(td));
    if !(lo.is_finite() && hi.is_finite()) || hi <= 0.0 || lo >= 1.0 {
        return (0, 0);
    }
    let (t0, t1) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
    if t1 - t0 <= 1e-12 {
        return (0, 0);
    }
    let p0 = a + ab * t0;
    let p1 = a + ab * t1;
    on_ab[0] = t0;
    on_ab[1] = t1;
    on_cd[0] = ((p0 - c).dot(cd) / clen2).clamp(0.0, 1.0);
    on_cd[1] = ((p1 - c).dot(cd) / clen2).clamp(0.0, 1.0);
    if (on_cd[1] - on_cd[0]).abs() <= 1e-12 {
        return (0, 0);
    }
    (2, 2)
}

/// Whether `p` lies on an edge of `ring`. `None` when the work allowance is spent.
fn on_ring_edge(ring: &[Vec2], p: Vec2, work: &mut usize) -> Option<bool> {
    for i in 0..ring.len() {
        let (Some(a), Some(b)) = (ring.get(i), ring.get((i + 1) % ring.len())) else { return None };
        *work = work.saturating_add(1);
        if *work > MAX_WINDOW_PROOF {
            return None;
        }
        let ab = *b - *a;
        let len2 = ab.x * ab.x + ab.y * ab.y;
        if len2.is_finite() && len2 > 0.0 {
            let t = ((p - *a).dot(ab)) / len2;
            if (0.0..=1.0).contains(&t) && (*a + ab * t).dist(p) <= 1e-9 {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// Whether every segment of `polys` stays inside the simple window polygon `poly`. Test-only:
/// production window proofs call [`PolygonProof::enclosed`] per part so the streamed picture
/// rectangles share one allowance.
#[cfg(test)]
fn drawing_inside_polygon(poly: &[Vec2], polys: &[Vec<Vec2>]) -> bool {
    let mut proof = PolygonProof::new(poly);
    polys.iter().all(|pl| proof.enclosed(pl))
}

fn dist_to_polyline(pts: &[Vec2], p: Vec2) -> f64 {
    if pts.len() == 1 {
        return pts.first().map(|q| q.dist(p)).unwrap_or(f64::INFINITY);
    }
    pts.windows(2).filter_map(|w| Some(Line::new(*w.first()?, *w.get(1)?).dist(p))).fold(f64::INFINITY, f64::min)
}

/// Distance from `p` to the entity (0 inside text boxes and solid fills).
pub fn entity_distance(d: &Drawing, e: &Entity, p: Vec2, tol: f64) -> f64 {
    entity_distance_through(d, e, p, tol, PickView::drawing())
}

/// [`entity_distance`] in the view a drafter selects through ([`PickView`]): a locked image leaf
/// on a layer the viewport freezes, or one an annotative reference draws at another scale, is not
/// where this view shows it, so it must not suppress the container's bounds here either.
pub fn entity_distance_through<'a>(d: &'a Drawing, e: &Entity, p: Vec2, tol: f64, view: impl Into<PickView<'a>>) -> f64 {
    let facts = crate::image_lock::facts(d);
    let view = view.into();
    // One object, one probe: it gets the whole exact allowance.
    let work = crate::image_lock::ProbeWork::new();
    if gate(d, e, view, &facts, &work) {
        return locked_distance(d, e, p, tol, view, &facts, &work);
    }
    let Some((resolved, _)) = selection_geometry(d, e, view) else { return f64::INFINITY };
    entity_distance_in(d, resolved.as_ref(), &mut ViewportBounds::new(view.frozen), p, tol)
}

/// [`entity_distance`] through the layout viewport `view`: to what that viewport draws of the
/// entity ([`hit_polylines_in`]).
fn entity_distance_in<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, p: Vec2, tol: f64) -> f64 {
    // A single-line text is hit on and inside the box around what it draws ([`drawn_text_box`]),
    // not the document's box, which reaches past the letters.
    let drawn = drawn_text_box(d, e);
    let mut best = if let Some(outline) = &drawn {
        dist_to_polyline(outline, p)
    } else if matches!(e.kind, EntityKind::Insert(_)) {
        // The same polylines as `hit_polylines_in`, measured in place: a large block has tens of
        // thousands, and copying each one out on every cursor move was most of the cost.
        insert_geometry(d, e, tol, view.frozen()).polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min)
    } else if drawn_from_cache(e) {
        // Likewise for a dimension or multileader, nothing when it draws nothing (no box).
        let hit = drawn_geometry(d, e, view, tol);
        if hit.bounds.is_empty() { f64::INFINITY } else { hit.polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min) }
    } else {
        hit_polylines_in(d, e, view, tol).iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min)
    };
    let filled = matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_))
        || matches!(e.kind, EntityKind::Tolerance(_));
    let inside = match &drawn {
        Some(outline) => point_in_polygon(outline, p),
        None => filled && entity_bounds(d, e, 0).contains(p),
    };
    if inside || in_blank_mtext(d, e, p) || in_text(d, e, view, tol, p) {
        best = 0.0;
    }
    // A solid hatch fills its loops with odd parity under its island style, as it is drawn, not
    // its bounding rectangle.
    if let EntityKind::Hatch(h) = &e.kind
        && h.solid
        && cadcraft_render::hatch_fill_loops(h, tol).iter().filter(|l| point_in_polygon(l, p)).count() % 2 == 1
    {
        best = 0.0;
    }
    // A SOLID fills its polygon, not its bounding rectangle (half of which is empty for a triangle).
    if matches!(e.kind, EntityKind::Solid(_)) && e.kind.prims().iter().any(|prim| matches!(prim, Prim::Fill(poly) if point_in_polygon(poly, p))) {
        best = 0.0;
    }
    best
}

/// The distance for an object the view draws a locked picture through ([`gate`]): to its drawn
/// content and the locked pictures' painted edges, without its own bounding box.
fn locked_distance(
    d: &Drawing,
    e: &Entity,
    p: Vec2,
    tol: f64,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> f64 {
    // Inside the gate a painted locked picture (or a scan that could not rule one out) has already
    // withdrawn the container's own box; the targets are its drawn content and the locked
    // pictures' painted edges.
    let polys = hit_polylines_with(d, e, tol, view, facts, work);
    let mut best = polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min);
    let filled = matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_))
        || matches!(e.kind, EntityKind::Tolerance(_));
    // A dimension's or multileader's label is hit inside its box, as without the lock; a hidden,
    // off or frozen label in the dimension's block is no target ([`locked_in_text`]).
    if (filled && cadcraft_doc::entity_bounds_bounded(d, e, 0, view.anno).contains(p))
        || in_blank_mtext(d, e, p)
        || locked_in_text(d, e, p, view, work)
    {
        best = 0.0;
    }
    // A solid hatch fills its loops with odd parity under its island style, as it is drawn, not
    // its bounding rectangle.
    if let EntityKind::Hatch(h) = &e.kind
        && h.solid
        && cadcraft_render::hatch_fill_loops(h, tol).iter().filter(|l| point_in_polygon(l, p)).count() % 2 == 1
    {
        best = 0.0;
    }
    // A SOLID fills its polygon, not its bounding rectangle (half of which is empty for a triangle).
    if matches!(e.kind, EntityKind::Solid(_)) && e.kind.prims().iter().any(|prim| matches!(prim, Prim::Fill(poly) if point_in_polygon(poly, p))) {
        best = 0.0;
    }
    if best > tol
        && let Some(distance) = work.with_remaining(|left| crate::image_lock::ordinary_image_distance(d, e, p, view, facts, left))
    {
        best = best.min(distance);
    }
    if best > tol && locked_insert_text_contains(d, e, view, p, work) {
        best = 0.0;
    }
    best
}

/// An image lock leaves the block's ordinary text targets in place. Use the same turned boxes
/// as a plain INSERT pick, with the exact probe's allowance for collecting and shaping them.
fn locked_insert_text_contains(d: &Drawing, e: &Entity, view: PickView<'_>, p: Vec2, work: &crate::image_lock::ProbeWork) -> bool {
    if !matches!(e.kind, EntityKind::Insert(_)) {
        return false;
    }
    let Some(shown) = shown(d, e, view) else { return false };
    let EntityKind::Insert(ins) = &shown.kind else { return false };
    if ins.clip.as_ref().is_some_and(cadcraft_doc::ClipBoundary::active) {
        return false;
    }
    work.with_remaining(|left| {
        let allowed = (*left).min(cadcraft_render::MAX_ATTRIBUTE_WORK);
        let mut cost = cadcraft_doc::anno_work(&shown).saturating_mul(16);
        if let Some(block) = d.block(&ins.block) {
            cost = cost.saturating_add(block.entities.len().saturating_mul(16));
            let mut labels = 0usize;
            for part in block.entities.iter() {
                if cost > allowed {
                    *left -= allowed;
                    return false;
                }
                if matches!(part.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_)) {
                    cost = cost.saturating_add(cadcraft_doc::anno_work(part).saturating_mul(16));
                    labels += 1;
                }
            }
            let copies = (ins.cols.clamp(1, 10_000) as usize).saturating_mul(ins.rows.clamp(1, 10_000) as usize);
            cost = cost.saturating_add(labels.saturating_mul(copies).min(MAX_COPY_TEXT_OUTLINES).saturating_mul(80));
        }
        if cost > allowed {
            *left -= allowed;
            return false;
        }
        *left -= cost;
        let mut charge = |cost: usize| {
            let ok = cost <= *left;
            *left = left.saturating_sub(cost);
            ok
        };
        let mut text_paid = false;
        let mut charge_style = |d: &Drawing, name: &str| cadcraft_render::charge_text_style(d, name, &mut text_paid, &mut charge);
        let Some(outlines) = insert_text_outlines_with(d, &shown, ins, &ViewportBounds::new(view.frozen), &mut charge_style) else {
            return false;
        };
        outlines.iter().any(|outline| point_in_polygon(outline, p))
    })
}

/// [`in_text`] for an object the view draws a locked picture through: also, a label in a
/// dimension's block that this view hides, in any way, is no target. Scanning the definition and
/// laying out each visible label spend the probe's shared allowance before they run, so a refused
/// label fallback cannot scan a hostile definition for free on a pointer miss.
fn locked_in_text(d: &Drawing, e: &Entity, p: Vec2, view: PickView<'_>, work: &crate::image_lock::ProbeWork) -> bool {
    if !matches!(e.kind, EntityKind::Dimension(_) | EntityKind::MLeader(_)) {
        return false;
    }
    let Some(shown) = shown(d, e, view) else { return false };
    let e = shown.as_ref();
    work.with_remaining(|left| {
        let mut charge = |cost: usize| {
            let ok = cost <= *left;
            *left = left.saturating_sub(cost);
            ok
        };
        let mut text_paid = false;
        match &e.kind {
            // A dimension with a block (as AutoCAD saves them) is drawn from that block: its text is
            // the text there, not the text the dimension's own geometry would place.
            EntityKind::Dimension(dm) => match dm.block.as_ref().and_then(|n| d.block(n)) {
                // The block draws translated by its insertion point (group 12): test there (#2634).
                Some(blk) => {
                    if !charge(blk.entities.len().saturating_mul(16)) {
                        return false;
                    }
                    let p = p - dm.insertion_point.xy();
                    for be in blk.entities.iter() {
                        // A hidden, off, frozen or viewport-frozen label is not drawn there, so it
                        // cannot restore a target through protected pixels.
                        let layer = if be.common.layer == "0" { e.common.layer.as_str() } else { be.common.layer.as_str() };
                        if !be.common.visible
                            || d.layer(layer).is_some_and(|l| !l.visible())
                            || d.is_hidden_object(be.handle)
                            || view.frozen.iter().any(|f| f.eq_ignore_ascii_case(layer))
                        {
                            continue;
                        }
                        match &be.kind {
                            EntityKind::MText(t) => {
                                let cost = cadcraft_doc::anno_work(be)
                                    .saturating_mul(16)
                                    .saturating_add(t.contents.len().saturating_mul(16))
                                    .saturating_add(512);
                                if !charge(cost) || !cadcraft_render::charge_text_style(d, &t.style, &mut text_paid, &mut charge) {
                                    return false;
                                }
                                if in_box(cadcraft_render::layout_mtext_entity(d, t).strokes.into_iter().flatten(), t.rotation, p) {
                                    return true;
                                }
                            }
                            EntityKind::Text(t) => {
                                let cost = cadcraft_doc::anno_work(be)
                                    .saturating_mul(16)
                                    .saturating_add(t.value.len().saturating_mul(16))
                                    .saturating_add(t.style.len().saturating_mul(16))
                                    .saturating_add(512);
                                if !charge(cost) || !cadcraft_render::charge_text_style(d, &t.style, &mut text_paid, &mut charge) {
                                    return false;
                                }
                                // The box around the strokes the text draws, as ordinary selection
                                // hits text in a dimension's block.
                                if plain_text_box(d, t).is_some_and(|outline| point_in_polygon(&outline, p)) {
                                    return true;
                                }
                            }
                            _ => {}
                        }
                    }
                    false
                }
                None => {
                    let cost = cadcraft_doc::anno_work(e).saturating_mul(16).saturating_add(dm.text.len().saturating_mul(16)).saturating_add(512);
                    if !charge(cost) {
                        return false;
                    }
                    let g = cadcraft_render::dimension_in_space(d, dm, d.space_of(e.handle).is_some_and(|s| s.is_paper()));
                    in_box(g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).copied(), g.text_angle, p)
                }
            },
            EntityKind::MLeader(m) => match m.text.as_ref() {
                Some(t) => {
                    let cost = cadcraft_doc::anno_work(e).saturating_mul(16).saturating_add(t.contents.len().saturating_mul(16)).saturating_add(512);
                    if !charge(cost) || !cadcraft_render::charge_text_style(d, &t.style, &mut text_paid, &mut charge) {
                        return false;
                    }
                    in_box(cadcraft_render::layout_mtext_entity(d, t).strokes.into_iter().flatten(), t.rotation, p)
                }
                None => false,
            },
            _ => false,
        }
    })
}

/// Whether `p` is on the text of a dimension, multileader or block reference: inside the box
/// around its words, turned with the text, as plain text is hit anywhere inside its box. Their
/// other geometry is hit along its lines, so without this the cursor found the object only
/// between the letters' edges and the lines.
fn in_text<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, p: Vec2) -> bool {
    text_outlines(d, e, view, tol).is_some_and(|hit| hit.text.iter().any(|o| point_in_polygon(o, p)))
}

/// [`text_outlines_of`] `e`, kept with its hit geometry at `tol` ([`insert_geometry`],
/// [`drawn_geometry`]); `None` for an object with no such text.
fn text_outlines<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> Option<std::sync::Arc<hit_geom_cache::Hit>> {
    match e.kind {
        EntityKind::Insert(_) => Some(insert_geometry(d, e, tol, view.frozen())),
        EntityKind::Dimension(_) | EntityKind::MLeader(_) => Some(drawn_geometry(d, e, view, tol)),
        _ => None,
    }
}

/// The outlines (closed, in drawing coordinates) of the boxes around the text of a dimension,
/// multileader or block reference (its attributes, its block's own text and the text of the
/// block references nested in it), turned with the text. Points are picked inside them; window, crossing and fence selection test them with the
/// object's lines.
fn text_outlines_of(d: &Drawing, e: &Entity, view: &ViewportBounds<'_>) -> Vec<Vec<Vec2>> {
    match &e.kind {
        // A dimension with a block (as AutoCAD saves them) is drawn from that block: its text is
        // the text there, not the text the dimension's own geometry would place.
        EntityKind::Dimension(dm) => match dm.block.as_ref().and_then(|n| d.block(n)) {
            // The block draws translated by the insertion point (group 12): so are its outlines (#2634).
            Some(blk) => {
                let off = dm.insertion_point.xy();
                blk.entities
                    .iter()
                    .filter(|be| !view.leaves_out(be) && block_object_drawn(d, e, be))
                    .filter_map(|be| match &be.kind {
                        EntityKind::MText(t) => mtext_box(d, t),
                        EntityKind::Text(t) => plain_text_box(d, t),
                        _ => None,
                    })
                    .map(|o| o.into_iter().map(|q| q + off).collect())
                    .collect()
            }
            None => {
                // The text as drawn: in paper space a negative DIMLFAC scales it.
                let g = cadcraft_render::dimension_in_space(d, dm, d.space_of(e.handle).is_some_and(|s| s.is_paper()));
                text_box(g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).copied(), g.text_angle).into_iter().collect()
            }
        },
        EntityKind::MLeader(m) => m.text.as_ref().and_then(|t| mtext_box(d, t)).into_iter().collect(),
        EntityKind::Insert(ins) => insert_text_outlines(d, e, ins, view),
        _ => Vec::new(),
    }
}

/// The most work the text boxes of one block reference take per selection test: each attribute,
/// each block object looked at inside a nested block (the objects of the reference's own block
/// are not counted), each nested reference entered and each box placed (in every copy of a block
/// array) counts one. A huge array, or nested and arrayed references in a hostile file, then cost
/// a bounded number of box tests per pick; text past it is picked on its strokes only.
const MAX_BLOCK_TEXT_WORK: usize = 100_000;

/// The most text boxes the copies of a block reference (MINSERT rows and columns) give one
/// selection test, so a huge array costs a bounded number of box tests per pick.
const MAX_COPY_TEXT_OUTLINES: usize = 100_000;

/// What the text boxes of one block reference have used: the work left, the box of each block
/// object's text in block coordinates (laid out once however many copies and nested references
/// of this one reference draw it), and the boxes placed so far, in drawing coordinates.
struct BlockTextWork<'c> {
    left: usize,
    boxes: std::collections::HashMap<*const Entity, Option<Vec<Vec2>>>,
    out: Vec<Vec<Vec2>>,
    charge: &'c mut dyn FnMut(&Drawing, &str) -> bool,
}

impl BlockTextWork<'_> {
    /// Take one unit of work; `false` once there is none left.
    fn take(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
    }
}

/// [`text_outlines`] of the block reference `e` (`ins`): the attributes ATTDISP shows, and in
/// every copy of its block (MINSERT rows and columns, placed as the renderer places them) the
/// block's own shown text, the values of its constant attribute definitions and, the same way,
/// the text of the block references nested in it, down to `MAX_BLOCK_DEPTH`.
fn insert_text_outlines(d: &Drawing, e: &Entity, ins: &cadcraft_doc::Insert, view: &ViewportBounds<'_>) -> Vec<Vec<Vec2>> {
    let mut charge = |_: &Drawing, _: &str| true;
    insert_text_outlines_with(d, e, ins, view, &mut charge).unwrap_or_default()
}

/// [`insert_text_outlines`] with a charge before each text style is looked up or copied. `None`
/// when that charge refuses, so a bounded caller never uses a partial list as a whole result.
fn insert_text_outlines_with(
    d: &Drawing,
    e: &Entity,
    ins: &cadcraft_doc::Insert,
    view: &ViewportBounds<'_>,
    charge: &mut dyn FnMut(&Drawing, &str) -> bool,
) -> Option<Vec<Vec<Vec2>>> {
    let mut work = BlockTextWork { left: MAX_BLOCK_TEXT_WORK, boxes: std::collections::HashMap::new(), out: Vec::new(), charge };
    reference_text_outlines(d, ins, cadcraft_geom::Mat3::IDENTITY, (&e.common.layer, "0"), 0, view, &mut work).then_some(work.out)
}

/// Adds to `work.out` the text boxes of the block reference `ins`, drawn `depth` blocks down,
/// placed in drawing coordinates by `to` (the placement of the references it is nested in). Each
/// box is placed once, straight into drawing coordinates, so running out of work later never
/// takes back a box already placed. `layer` is the layer the reference draws on (layer 0
/// already resolved), the layer its block's layer-0 objects take; `outer` is what layer 0 means
/// where the reference itself is (the enclosing reference's layer, "0" at the top).
fn reference_text_outlines<'a>(
    d: &'a Drawing,
    ins: &'a cadcraft_doc::Insert,
    to: cadcraft_geom::Mat3,
    (layer, outer): (&'a str, &'a str),
    depth: usize,
    view: &ViewportBounds<'_>,
    work: &mut BlockTextWork<'_>,
) -> bool {
    // The renderer's hit geometry already clips these glyphs. An unclipped synthetic box would
    // bring back text that the clip hides. Past the deepest level the renderer draws nothing.
    if ins.clip.as_ref().is_some_and(cadcraft_doc::ClipBoundary::active) || depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return true;
    }
    // The attributes ATTDISP shows, as the renderer draws them.
    let attmode = d.header.i64("ATTMODE", 1);
    let block = d.block(&ins.block);
    let mut definitions = std::collections::BTreeMap::new();
    for part in block.into_iter().flat_map(|b| b.entities.iter()) {
        if let EntityKind::AttDef(definition) = &part.kind {
            definitions.entry(cadcraft_doc::TagKey(&definition.tag)).or_insert(&part.common);
        }
    }
    for a in &ins.attribs {
        if !work.take() {
            return true;
        }
        let definition = definitions.get(&cadcraft_doc::TagKey(&a.tag));
        // Definition layer 0 inherits the reference's layer. An explicit layer 0 on the
        // attribute stays on layer 0 where the reference is.
        let layer = match a.props.layer.as_deref() {
            Some("0") => outer,
            Some(own) => own,
            None => definition.map(|common| common.layer.as_str()).filter(|l| *l != "0").unwrap_or(layer),
        };
        // As the renderer draws it: an attribute a dynamic block's visibility state hides with
        // its definition is not drawn, so it is not picked either.
        let shown = cadcraft_render::attribute_shown(a.invisible, attmode)
            && !a.modes.hidden
            && definition.is_none_or(|common| common.visible)
            && d.layer(layer).is_none_or(cadcraft_doc::Layer::visible)
            && !view.frozen().iter().any(|name| name.eq_ignore_ascii_case(layer));
        if shown {
            let style = a.multiline.as_ref().map_or(a.text.style.as_str(), |m| m.mtext.style.as_str());
            if !(work.charge)(d, style) {
                return false;
            }
            if let Some(o) = attribute_box(d, a) {
                work.out.push(o.into_iter().map(|q| to.apply(q)).collect());
            }
        }
    }
    let Some(blk) = block else { return true };
    // The shown text of the block, in block coordinates: its own TEXT and MTEXT, a constant
    // attribute definition's value unless the reference carries an attribute of that tag (then
    // that attribute is drawn instead, as the renderer does), and the nested references.
    let carried = ins.attribs_by_tag();
    let mut boxes: Vec<Vec<Vec2>> = Vec::new();
    let mut nested_refs: Vec<(&'a cadcraft_doc::Insert, &'a str)> = Vec::new();
    for be in blk.entities.iter() {
        // The reference's own block is scanned whole, as before nesting was walked; only the
        // blocks nested in it are metered.
        if depth > 0 && !work.take() {
            break;
        }
        if view.leaves_out(be) || !part_drawn(d, layer, be) {
            continue;
        }
        match &be.kind {
            EntityKind::MText(_) | EntityKind::Text(_) => {}
            EntityKind::AttDef(a)
                if a.constant && cadcraft_render::attribute_shown(a.invisible, attmode) && !carried.contains_key(&cadcraft_doc::TagKey(&a.tag)) => {}
            EntityKind::Insert(nested) => {
                nested_refs.push((nested, if be.common.layer == "0" { layer } else { be.common.layer.as_str() }));
                continue;
            }
            _ => continue,
        }
        // Text set to match the layout's orientation is drawn upright, its stored rotation ignored.
        let upright = be.common.matches_layout_orientation();
        let key = std::ptr::from_ref::<Entity>(be);
        let charge = &mut *work.charge;
        if let std::collections::hash_map::Entry::Vacant(entry) = work.boxes.entry(key) {
            let style = match &be.kind {
                EntityKind::MText(t) => Some(t.style.as_str()),
                EntityKind::Text(t) => Some(t.style.as_str()),
                EntityKind::AttDef(a) => Some(a.multiline.as_ref().map_or(a.text.style.as_str(), |m| m.mtext.style.as_str())),
                _ => None,
            };
            if let Some(style) = style
                && !charge(d, style)
            {
                return false;
            }
            let o = match &be.kind {
                EntityKind::MText(t) if upright && t.rotation != 0.0 => mtext_box(d, &cadcraft_doc::MText { rotation: 0.0, ..t.clone() }),
                EntityKind::Text(t) if upright && t.rotation != 0.0 => plain_text_box(d, &cadcraft_doc::Text { rotation: 0.0, ..t.clone() }),
                EntityKind::MText(t) => mtext_box(d, t),
                EntityKind::Text(t) => plain_text_box(d, t),
                // A constant definition is drawn as text that keeps the definition's own properties,
                // so one set to match the layout's orientation is drawn upright too.
                EntityKind::AttDef(a) if upright => match a.multiline_text() {
                    Some(m) => mtext_box(d, &cadcraft_doc::MText { rotation: 0.0, ..m }),
                    None => plain_text_box(d, &cadcraft_doc::Text { rotation: 0.0, ..a.text.clone() }),
                },
                EntityKind::AttDef(a) => attribute_box(d, a),
                _ => None,
            };
            entry.insert(o);
        }
        if let Some(o) = work.boxes.get(&key).and_then(Option::as_ref) {
            boxes.push(o.clone());
        }
    }
    // The boxes of every copy before any nested reference is entered, so the work a large nested
    // reference takes cannot leave out the block's own text in a later copy. A pass with nothing
    // to place is skipped, and every step of a pass takes one unit of work, so a huge array
    // costs no more than the work left.
    if !boxes.is_empty() {
        for copy in ins.copy_transforms(blk.base.xy()) {
            let m = to.then_before(copy);
            for o in &boxes {
                // Each box placed is one unit of work.
                if !work.take() {
                    return true;
                }
                work.out.push(o.iter().map(|q| m.apply(*q)).collect());
            }
        }
    }
    if !nested_refs.is_empty() {
        for copy in ins.copy_transforms(blk.base.xy()) {
            let m = to.then_before(copy);
            for &(nested, inner) in &nested_refs {
                // Each nested reference entered is one unit of work.
                if !work.take() {
                    return true;
                }
                if !reference_text_outlines(d, nested, m, (inner, layer), depth + 1, view, work) {
                    return false;
                }
            }
        }
    }
    true
}

/// The turned box around an attribute's (or attribute definition's) text, multiline or not.
fn attribute_box(d: &Drawing, a: &cadcraft_doc::Attrib) -> Option<Vec<Vec2>> {
    match a.multiline_text() {
        Some(t) => mtext_box(d, &t),
        None => plain_text_box(d, &a.text),
    }
}

/// The box around the words of a multiline text, turned with it.
fn mtext_box(d: &Drawing, t: &cadcraft_doc::MText) -> Option<Vec<Vec2>> {
    text_box(cadcraft_render::layout_mtext_entity(d, t).strokes.into_iter().flatten(), t.rotation)
}

/// The box around the strokes a single-line text draws, turned with it: a turned text's box
/// along its baseline, not the upright box around it, whose empty corners hold nothing drawn.
fn plain_text_box(d: &Drawing, t: &cadcraft_doc::Text) -> Option<Vec<Vec2>> {
    let (shaped, _) = cadcraft_render::place_text_entity(d, t, &t.value);
    text_box(shaped.strokes.into_iter().flatten().chain(shaped.glyphs.into_iter().flatten().flatten()), t.rotation)
}

/// The closed outline of the box around `pts` turned by `angle` (the box of text set at `angle`).
fn text_box(pts: impl Iterator<Item = Vec2>, angle: f64) -> Option<Vec<Vec2>> {
    let b = Bounds2::from_points(pts.filter(|q| q.is_finite()).map(|q| q.rotate(-angle)));
    (!b.is_empty()).then(|| closed(b.corners()).into_iter().map(|q| q.rotate(angle)).collect())
}

fn in_box(pts: impl Iterator<Item = Vec2>, angle: f64, p: Vec2) -> bool {
    let turn = |q: Vec2| q.rotate(-angle);
    let b = Bounds2::from_points(pts.filter(|q| q.is_finite()).map(turn));
    !b.is_empty() && b.contains(turn(p))
}

fn closed(c: [Vec2; 4]) -> Vec<Vec2> {
    vec![c[0], c[1], c[2], c[3], c[0]]
}

/// What window, crossing and fence selection test: the object's hit geometry and, for a
/// dimension, multileader or block reference, the boxes around its text (so a fence across a
/// block's text selects it although the block also draws lines elsewhere).
fn selection_polylines<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> Vec<Vec<Vec2>> {
    let mut polys = hit_polylines_in(d, e, view, tol);
    if matches!(e.kind, EntityKind::Dimension(_) | EntityKind::Insert(_) | EntityKind::MLeader(_)) {
        polys.extend(text_outlines(d, e, view, tol).iter().flat_map(|hit| hit.text.iter().cloned()));
    }
    polys
}

/// Whether the points `pts` (a crossing box's corners or a crossing polygon) lie wholly inside
/// the text of a dimension, multileader or block reference (one box around its text), or inside
/// what a block reference fills (its SOLIDs, TRACEs, solid hatches and wipeouts, as
/// [`insert_fill_hits_box`] counts them for a crossing window), as a crossing inside
/// plain text or a SOLID selects it. Their empty space, which their bounding box also covers,
/// selects nothing.
fn wholly_inside<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, pts: &[Vec2]) -> bool {
    if !matches!(e.kind, EntityKind::Dimension(_) | EntityKind::Insert(_) | EntityKind::MLeader(_)) || pts.is_empty() {
        return false;
    }
    if text_outlines(d, e, view, tol).is_some_and(|hit| hit.text.iter().any(|o| pts.iter().all(|p| point_in_polygon(o, *p)))) {
        return true;
    }
    if !matches!(e.kind, EntityKind::Insert(_)) {
        return false;
    }
    let list = insert_geometry(d, e, tol, view.frozen());
    let tris: Vec<[Vec2; 3]> = list
        .prims
        .iter()
        .filter(|p| matches!(p.kind, cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask))
        .flat_map(|p| list.points(p).as_chunks::<3>().0.iter().copied())
        .collect();
    !tris.is_empty() && pts.iter().all(|p| tris.iter().any(|t| point_in_polygon(t, *p)))
}

/// Whether a block's object `be` is drawn on its layer: its own visibility and its layer's, layer
/// "0" inside a block taking the layer of the reference `e` that draws it, as the renderer resolves
/// them (`crates/render/src/props.rs`). A layer frozen for the whole drawing, or turned off, draws
/// nothing there, so nothing there is picked.
fn block_object_drawn(d: &Drawing, e: &Entity, be: &Entity) -> bool {
    part_drawn(d, &e.common.layer, be)
}

/// [`block_object_drawn`] for a block drawn on `layer` (layer 0 inside it takes that layer).
fn part_drawn(d: &Drawing, layer: &str, be: &Entity) -> bool {
    if !be.common.visible {
        return false;
    }
    let layer = if be.common.layer == "0" { layer } else { be.common.layer.as_str() };
    d.layer(layer).is_none_or(cadcraft_doc::Layer::visible)
}

/// Every displayed text region of `e` — its values and the plain text its block content or saved
/// graphics draw — with the completeness of the scan, drawn from the probe's one allowance. A
/// whole-object window needs this: a displayed label the window excludes is no less a part of the
/// object than a value is, and the value list alone would prove a false enclosure. The scan starts
/// from what the probe has left and charges its own copy, placement and clip work **before** it
/// runs, so a reference the index could not measure cannot start a fresh full scan in every route
/// that asks.
fn content_scan(
    d: &Drawing,
    e: &Entity,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> cadcraft_render::AttributeBoxScan {
    if !crate::image_lock::is_image_container(e) {
        return cadcraft_render::AttributeBoxScan { boxes: Vec::new(), complete: true, work: 0 };
    }
    work.with_remaining(|left| {
        let allowed = (*left).min(cadcraft_render::MAX_ATTRIBUTE_WORK);
        let scan = cadcraft_render::drawn_content_boxes_scan_within(d, e, view.anno, view.frozen, &facts.loops, allowed);
        // Pay for the work once, before the boxes are kept. A refused charge did no work: the
        // counter stops at zero and the caller treats the scan as incomplete.
        if scan.work > *left {
            *left = 0;
        } else {
            *left -= scan.work;
        }
        scan
    })
}

/// Whether `e` is on one of the layers in `frozen`: the layers frozen in a layout viewport, which
/// does not draw their objects. The names are compared as the renderer compares them.
pub(crate) fn on_frozen_layer(frozen: &[String], e: &Entity) -> bool {
    frozen.iter().any(|l| l.eq_ignore_ascii_case(&e.common.layer))
}

/// The last object of `store`, in draw order, that is not on one of the layers in `frozen`, the
/// layers frozen in the layout viewport the selection is made through: what the Last option
/// takes there. With no such layers it is the last object, whether the drawing shows it or not.
/// A proxy is passed over: no selection takes one in ([`kept_as_read`]); nor a layout's own viewport ([`is_sheet_viewport`]).
pub(crate) fn last_in(store: &cadcraft_doc::EntityStore, space: &Space, frozen: &[String]) -> Option<Handle> {
    store.iter_rev().find(|e| !kept_as_read(&e.kind) && !is_sheet_viewport(space, e) && !on_frozen_layer(frozen, e)).map(|e| e.handle)
}

/// Whether a selection can take `e`: the drawing shows it ([`Drawing::is_visible`]), it is not
/// on one of the layers in `frozen`, the layers frozen in the layout viewport the selection is
/// made through ([`crate::DocState::viewport_frozen`]; empty anywhere else), and commands can
/// edit it. A viewport shows model space, so `frozen` goes with a selection in model space only.
/// A layout's own viewport (id 1) is neither drawn nor selected ([`is_sheet_viewport`]). A proxy (or
/// another record CADCraft keeps as it was read) is drawn and snapped to, but never
/// selected: commands can't edit it, and saving writes its record as it was read.
pub(crate) fn selectable<'a>(d: &Drawing, space: &Space, e: &Entity, view: impl Into<PickView<'a>>) -> bool {
    d.is_visible(e)
        && !on_frozen_layer(view.into().frozen, e)
        && (!kept_as_read(&e.kind) || (proxies_pickable() && is_drawn_proxy(&e.kind)))
        && !is_sheet_viewport(space, e)
}

/// Whether `e` is a layout's own paper-space viewport (id 1, [`cadcraft_doc::Viewport::is_sheet`]): the
/// sheet itself. Its frame is not drawn, plotted or counted in the extents, so selection and object
/// snap skip it too. Only in paper space: a VIEWPORT record a file holds in model space is an
/// ordinary object there. The renderer skips id 1 in paper space the same way.
pub(crate) fn is_sheet_viewport(space: &Space, e: &Entity) -> bool {
    Drawing::is_sheet_viewport(space, e)
}

thread_local! {
    static PROXIES_PICKABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the selection under way may take a proxy ([`ProxyPicking`]).
fn proxies_pickable() -> bool {
    PROXIES_PICKABLE.with(std::cell::Cell::get)
}

/// A proxy that draws something: the kind of record ERASE and EXPLODE take ([`ProxyPicking`]).
fn is_drawn_proxy(k: &EntityKind) -> bool {
    matches!(k, EntityKind::Unknown(u) if !u.graphics.is_empty())
}

/// While it lives, selections take proxies that draw something. Only the "Select objects" step of
/// ERASE and EXPLODE sets it: erasing a proxy leaves nothing out of step with its saved record, and
/// exploding replaces it by its picture as ordinary objects. Any other command keeps leaving a
/// proxy out: it can't edit one without the saved record telling another story.
pub(crate) struct ProxyPicking(bool);

impl ProxyPicking {
    pub(crate) fn allow(on: bool) -> Self {
        Self(PROXIES_PICKABLE.with(|c| c.replace(on)))
    }
}

impl Drop for ProxyPicking {
    fn drop(&mut self) {
        PROXIES_PICKABLE.with(|c| c.set(self.0));
    }
}

/// Whether `k` is a record CADCraft keeps as it was read and commands can't edit: every
/// [`EntityKind::Unknown`] but an OLE2FRAME, which moves and scales with its frame.
pub(crate) fn kept_as_read(k: &EntityKind) -> bool {
    matches!(k, EntityKind::Unknown(u) if !u.is_ole_frame())
}

/// Entities to test, in the order to test them, each with its bounds when already known.
pub(crate) type Cands<'a> = Box<dyn Iterator<Item = (&'a Entity, Option<Bounds2>)> + 'a>;

/// The space, index, query box and view a candidate query reads. Grouped so the query family
/// keeps a small, readable argument list.
#[derive(Clone, Copy)]
pub(crate) struct CandidateQuery<'a> {
    pub(crate) d: &'a Drawing,
    pub(crate) space: &'a Space,
    pub(crate) ix: &'a Option<std::sync::Arc<SpatialIndex>>,
    pub(crate) query: &'a Bounds2,
    pub(crate) infinite: bool,
    pub(crate) rev: bool,
    pub(crate) view: PickView<'a>,
}

/// The probe and limits of a topmost pick.
struct PickScan<'a> {
    d: &'a Drawing,
    space: &'a Space,
    ix: &'a Option<std::sync::Arc<SpatialIndex>>,
    view: PickView<'a>,
    p: Vec2,
    aperture: f64,
    sorted_max: usize,
    budget: usize,
}

/// A window or crossing probe: the box to select through and how to test it.
#[derive(Clone, Copy)]
struct WindowProbe {
    known: Option<Bounds2>,
    bx: Bounds2,
    crossing: bool,
    tol: f64,
}

/// Whether an MTEXT's contents draw nothing (empty, or only spaces and `\~`): it has no glyph
/// strokes, and the document's bounds for it are empty so it stays out of the drawing extents.
/// Called for every MTEXT when the spatial index is built, so it does not allocate.
fn is_blank_mtext(t: &cadcraft_doc::MText) -> bool {
    t.contents.split(r"\~").all(|s| s.chars().all(char::is_whitespace))
}

/// The frame a blank MTEXT is picked in (#2810), for a top-level MTEXT and for a multileader's
/// MTEXT content: its insertion point, rotation and the box before turning (`x0, x1, y0, y1`
/// about the insertion point): its width (the text height when it has none) by its text height,
/// placed by its attachment point, at the size it draws at the current annotation scale (the
/// shared `anno_scaled`, which also moves a multileader's text about its landing). `None` for any
/// other entity, a multileader without text content, a blank MTEXT without a usable size or
/// position, or an annotative one the current annotation scale hides.
fn blank_mtext_frame(d: &Drawing, e: &Entity) -> Option<(Vec2, f64, [f64; 4])> {
    // Kind and blankness first: scaling clones the entity, so only blank text pays for it.
    let text = match &e.kind {
        EntityKind::MText(t) => t,
        EntityKind::MLeader(m) => m.text.as_ref()?,
        _ => return None,
    };
    if !is_blank_mtext(text) {
        return None;
    }
    // As it is drawn: at the current scale, where that scale places it.
    let (f, by) = match d.anno_draw(e) {
        cadcraft_doc::AnnoDraw::Plain => (1.0, Vec2::ZERO),
        cadcraft_doc::AnnoDraw::Scaled { factor, by } if factor.is_finite() && factor > 0.0 => (factor, by),
        cadcraft_doc::AnnoDraw::Scaled { .. } => (1.0, Vec2::ZERO),
        cadcraft_doc::AnnoDraw::Hidden => return None,
    };
    let scaled;
    let e = if f != 1.0 || by != Vec2::ZERO {
        scaled = d.anno_placed(e, f, by);
        &scaled
    } else {
        e
    };
    let t = match &e.kind {
        EntityKind::MText(t) => t,
        EntityKind::MLeader(m) => m.text.as_ref()?,
        _ => return None,
    };
    if !t.height.is_finite() || t.height <= 0.0 || !t.insert.xy().is_finite() || !t.rotation.is_finite() {
        return None;
    }
    let w = if t.width.is_finite() && t.width > 0.0 { t.width } else { t.height };
    let h = t.height;
    let insert = t.insert.xy();
    if !w.is_finite() || !h.is_finite() || !insert.is_finite() {
        return None;
    }
    let dx = match t.attach {
        2 | 5 | 8 => -w / 2.0,
        3 | 6 | 9 => -w,
        _ => 0.0,
    };
    let top = match t.attach {
        4..=6 => h / 2.0,
        7..=9 => h,
        _ => 0.0,
    };
    // A top-level MTEXT that matches the layout orientation is drawn upright (the renderer draws
    // non-blank text that way), so its blank frame is too; a multileader keeps its text's stored rotation.
    let rotation = if matches!(e.kind, EntityKind::MText(_)) && e.common.matches_layout_orientation() { 0.0 } else { t.rotation };
    Some((insert, rotation, [dx, dx + w, top - h, top]))
}

/// The box around a blank MTEXT's turned frame (a top-level MTEXT or a multileader's MTEXT
/// content), for the spatial index and windows (a crossing window may catch a little extra near a
/// corner, as it does for other text).
fn blank_mtext_box(d: &Drawing, e: &Entity) -> Option<Bounds2> {
    let (o, rot, [x0, x1, y0, y1]) = blank_mtext_frame(d, e)?;
    let corners = [Vec2::new(x0, y1), Vec2::new(x1, y1), Vec2::new(x1, y0), Vec2::new(x0, y0)];
    Some(Bounds2::from_points(corners.map(|c| o + c.rotate(rot))))
}

/// Whether `p` is on a blank MTEXT or a multileader's blank MTEXT content: inside its box turned
/// with the text, not the larger box around it.
fn in_blank_mtext(d: &Drawing, e: &Entity, p: Vec2) -> bool {
    let Some((o, rot, [x0, x1, y0, y1])) = blank_mtext_frame(d, e) else { return false };
    let q = (p - o).rotate(-rot);
    q.x >= x0 && q.x <= x1 && q.y >= y0 && q.y <= y1
}

/// Drawn bounds extended by a blank MTEXT frame, including a multileader's text content.
/// Use the same bounds for a scan and for the spatial index.
pub(crate) fn pick_bounds(d: &Drawing, e: &Entity, drawn: Bounds2) -> Bounds2 {
    match blank_mtext_box(d, e) {
        Some(frame) => drawn.union(&frame),
        None => drawn,
    }
}

/// The insertion points snap's INS mode offers for a blank MTEXT or multileader (the stored
/// points); empty for any other entity.
fn blank_snap_points(e: &Entity) -> Vec<Vec2> {
    // select.rs blank_snap_points must offer the same points as snap.rs's INS arms.
    match &e.kind {
        EntityKind::MText(t) if is_blank_mtext(t) => vec![t.insert.xy()],
        EntityKind::MLeader(m) if m.text.as_ref().is_some_and(is_blank_mtext) => {
            m.text.iter().map(|t| t.insert.xy()).chain(m.block.iter().map(|b| b.insert.xy())).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether `e` is within reach of a snap probe only through its blank MTEXT frame: the drawn
/// geometry (expanded by `aperture`) misses `probe`, and no insertion point INS would offer (text
/// or block content) is a candidate: one counts only when `ins` is on and it is within `aperture`
/// of `cursor`, the distance snap accepts a candidate by (a corner of the square probe is not).
/// Such an entity is for picking and selection, not a snap candidate.
pub(crate) fn blank_frame_only(d: &Drawing, e: &Entity, probe: &Bounds2, cursor: Vec2, aperture: f64, ins: bool) -> bool {
    let points = blank_snap_points(e);
    !points.is_empty() && !(ins && points.iter().any(|p| p.dist(cursor) <= aperture)) && !entity_bounds(d, e, 0).expand(aperture).intersects(probe)
}

pub(crate) fn bounds_of(d: &Drawing, e: &Entity, known: Option<Bounds2>) -> Bounds2 {
    known.unwrap_or_else(|| pick_bounds(d, e, entity_bounds(d, e, 0)))
}
/// The box a selection made through the layout viewport `view` tests `e` against: the box of
/// what that viewport draws of it. `known` is the box the spatial index holds, of what the
/// drawing shows; it stands unless the viewport freezes layers and `e` draws a block (a block
/// reference, a dimension, a multileader), whose contents on those layers the viewport leaves
/// out. That box is never larger than `known`, so the index still finds every candidate. The
/// frame of blank text stays in it, as in [`bounds_of`].
fn bounds_in<'a>(d: &'a Drawing, e: &Entity, known: Option<Bounds2>, view: &mut ViewportBounds<'a>) -> Bounds2 {
    let from_a_block = matches!(e.kind, EntityKind::Insert(_) | EntityKind::Dimension(_) | EntityKind::MLeader(_));
    if from_a_block && !view.frozen().is_empty() { pick_bounds(d, e, view.entity_bounds(d, e)) } else { bounds_of(d, e, known) }
}

/// The box a selection through `view` that only has to touch `e` (a pick, a crossing window, a
/// fence, a crossing polygon) tests before its hit geometry: [`bounds_in`] with the room
/// [`outline_in`] keeps. A selection that must hold `e` tests [`bounds_in`] itself.
fn touch_box_in<'a>(d: &'a Drawing, e: &Entity, known: Option<Bounds2>, view: &mut ViewportBounds<'a>) -> Bounds2 {
    let b = bounds_in(d, e, known, view);
    outline_in(d, e, view, b)
}

/// The bounds the view the caller selects through gives `e` from its own stored data ([`PickView`]):
/// an annotative object seen at another annotation scale draws — and is so hit — somewhere else
/// than its stored box, so the box known from the drawing's own scale is not used for it.
pub(crate) fn own_bounds(d: &Drawing, e: &Entity, known: Option<Bounds2>, view: PickView<'_>) -> Bounds2 {
    if view.anno != cadcraft_doc::AnnoView::Drawing && cadcraft_doc::is_annotative(e) {
        return cadcraft_doc::entity_bounds_bounded(d, e, 0, view.anno);
    }
    known.unwrap_or_else(|| pick_bounds(d, e, entity_bounds(d, e, 0)))
}

/// The geometry a selection test uses for `e` in `view`: through a viewport, a top-level
/// annotative object is shown at the viewport's annotation scale (or hidden, `None`), and its
/// displayed copy has no stored-space index box (`true`). Every other object borrows as stored.
fn selection_geometry<'a>(d: &Drawing, e: &'a Entity, view: PickView<'_>) -> Option<(std::borrow::Cow<'a, Entity>, bool)> {
    if view.anno != cadcraft_doc::AnnoView::Drawing && cadcraft_doc::is_annotative(e) {
        shown(d, e, view).map(|shown| (shown, true))
    } else {
        Some((std::borrow::Cow::Borrowed(e), false))
    }
}

/// The box a candidate filter probes for `e`: the stored box [`own_bounds`] gives, plus — for a
/// block-content container — the regions the renderer draws its text in ([`displayed`]).
///
/// A container's stored box is the document's approximation of its content, and its values and
/// labels are placed by the renderer: a wrapped, spaced or columned multiline value, an Aligned or
/// Fit value and a generated label can all lie outside the approximation. A filter that trusted the
/// box alone would then lose a target the exact test would hit — a click on a displayed paragraph
/// or a window over the drawn letters. `known` from [`candidates`] already carries the widening for
/// an indexed space; the scan route composes it here.
///
/// The caller passes the facts it already measured once.
pub(crate) fn bounds_of_with_facts(
    d: &Drawing,
    e: &Entity,
    known: Option<Bounds2>,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> Bounds2 {
    if !gate(d, e, view, facts, work) {
        return bounds_of(d, e, known);
    }
    if let Some(b) = known {
        return b;
    }
    let own = own_bounds(d, e, None, view);
    if crate::image_lock::is_image_container(e) { displayed_with_facts(d, e, own, view, facts, work) } else { own }
}

/// [`own_bounds`]' box plus the regions the renderer draws `e`'s text in, and the box itself when it
/// draws none. The content comes from the renderer's own value walk
/// ([`cadcraft_render::drawn_content_boxes_scan`]), so a filter, a window proof and the exact hit
/// test cannot disagree about where a value is.
fn displayed_with_facts(
    d: &Drawing,
    e: &Entity,
    own: Bounds2,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> Bounds2 {
    let content = work.with_remaining(|left| spatial::displayed_content_within(d, e, view.anno, view.frozen, facts, left).0);
    match content {
        Some(c) => own.union(&c),
        None => own,
    }
}

/// The strokes and glyph outlines a top-level TEXT, ATTDEF or MTEXT draws, where the renderer
/// places them: turned with the text, at the size it draws at the current annotation scale (none
/// when that scale hides it), upright when it matches the layout's orientation. `None` for any
/// other entity, for a blank MTEXT, which is selected by its frame ([`blank_mtext_box`]), and for
/// text that draws nothing (hidden by the annotation scale, or with no finite point).
///
/// The document's box for text ([`entity_bounds`]) is an estimate from the number of characters
/// (and of lines). It differs from what the fonts draw, and on the side a justified line or an
/// attachment point leaves open it reaches past the text, so a window that held all of a text,
/// turned or not, missed it when it tested only that box (#3731). A selection that must hold the
/// text (a window, a window polygon) takes it when it holds the box, as before, or else when it
/// holds these. A selection that only has to touch the text tests the box alone.
fn drawn_text(d: &Drawing, e: &Entity) -> Option<Vec<Vec<Vec2>>> {
    drawn_text_placed(d, e).map(|(strokes, _, _)| strokes)
}

/// The box a click picks a top-level TEXT or ATTDEF in: around what it draws ([`drawn_text`]) and
/// the point it is placed from (its insertion point, or its alignment point when justified), turned
/// with the line as it is drawn. The document's box ([`entity_bounds`]) reaches well past the
/// letters, since it allows every character the widest glyph's room, so a click in the empty space
/// beside a text took the text over a line drawn there. `None` for any other entity and for text
/// that draws nothing.
fn drawn_text_box(d: &Drawing, e: &Entity) -> Option<Vec<Vec2>> {
    if !matches!(e.kind, EntityKind::Text(_) | EntityKind::AttDef(_)) {
        return None;
    }
    let (strokes, angle, origin) = drawn_text_placed(d, e)?;
    text_box(strokes.into_iter().flatten().chain(origin), angle)
}

/// [`drawn_text`], the angle its line is drawn at (for Aligned and Fit text, the direction from
/// its first point to its second, whatever rotation is stored, as the fonts place it) and, for a
/// single-line text, the point it is placed from.
fn drawn_text_placed(d: &Drawing, e: &Entity) -> Option<(Vec<Vec<Vec2>>, f64, Option<Vec2>)> {
    match &e.kind {
        EntityKind::Text(_) | EntityKind::AttDef(_) => {}
        EntityKind::MText(t) if !is_blank_mtext(t) => {}
        _ => return None,
    }
    let scaled;
    let e = match d.anno_draw(e) {
        cadcraft_doc::AnnoDraw::Plain => e,
        cadcraft_doc::AnnoDraw::Hidden => return None,
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
            scaled = d.anno_placed(e, factor, by);
            &scaled
        }
    };
    let line = |t: &cadcraft_doc::Text, value: &str| {
        let sh = cadcraft_render::place_text_entity(d, t, value).0;
        // The angle the fonts draw the line at (`place` takes a rotation that isn't finite as 0).
        let angle = if matches!(t.halign, cadcraft_doc::HAlign::Aligned | cadcraft_doc::HAlign::Fit) {
            cadcraft_render::fitted_text_entity(d, t, value).rotation
        } else {
            t.rotation
        };
        let strokes = sh.strokes.into_iter().chain(sh.glyphs.into_iter().flatten()).collect::<Vec<_>>();
        (strokes, if angle.is_finite() { angle } else { 0.0 }, Some(t.justify_point()).filter(|p| p.is_finite()))
    };
    let (strokes, angle, origin) = match &e.kind {
        EntityKind::Text(t) if e.common.matches_layout_orientation() => line(&cadcraft_doc::Text { rotation: 0.0, ..t.clone() }, &t.value),
        EntityKind::Text(t) => line(t, &t.value),
        EntityKind::AttDef(a) => line(&a.text, &a.tag),
        EntityKind::MText(t) => {
            let upright;
            let t = if e.common.matches_layout_orientation() && t.rotation != 0.0 {
                upright = cadcraft_doc::MText { rotation: 0.0, ..t.clone() };
                &upright
            } else {
                t
            };
            (cadcraft_render::layout_mtext_entity(d, t).strokes, if t.rotation.is_finite() { t.rotation } else { 0.0 }, None)
        }
        _ => return None,
    };
    // Points that aren't finite are left out; a text left with none draws nothing to hold.
    let strokes: Vec<Vec<Vec2>> =
        strokes.into_iter().map(|s| s.into_iter().filter(|p| p.is_finite()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    (!strokes.is_empty()).then_some((strokes, angle, origin))
}

pub(crate) fn is_infinite(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_))
}

/// Candidates from the spatial index touching `query` (draw order, reversed when `rev`), or every
/// entity of the space when it is too small to index (or the query box isn't finite).
///
/// The index measures every object at the drawing's own annotation scale. A view of another scale
/// draws a top-level annotative object elsewhere — a layout viewport showing a 1:10 reference at
/// 1:5 puts its edge at half the distance — so its stored box alone cannot say which of those the
/// probe reaches. The index's query still supplies every object whose stored box the probe meets
/// (and, with the infinite lines, the same policy as a scan), and the index adds the top-level
/// annotative objects whose *drawn* box the probe meets, measured once per view context and cached
/// with the index. The result is the same set, in draw order, as measuring every object would be,
/// and a plain viewport probes only the objects near the pointer.
#[cfg(test)]
pub(crate) fn candidates<'a>(
    d: &'a Drawing,
    space: &'a Space,
    ix: &'a Option<std::sync::Arc<SpatialIndex>>,
    query: &'a Bounds2,
    infinite: bool,
    rev: bool,
    view: PickView<'a>,
) -> Option<Cands<'a>> {
    let facts = crate::image_lock::facts(d);
    let q = CandidateQuery { d, space, ix, query, infinite, rev, view };
    candidates_with_facts(q, &facts)
}

/// [`candidates`] for a test that only reads the candidate bounds.
#[cfg(test)]
pub(crate) fn candidates_with_facts<'a>(q: CandidateQuery<'a>, facts: &std::sync::Arc<crate::image_lock::PictureFacts>) -> Option<Cands<'a>> {
    candidates_with_facts_in(q, facts, false, std::rc::Rc::new(crate::image_lock::ProbeWork::new()))
}

/// [`candidates_with_facts`] drawing the unmeasured containers' exact bounds from a probe's shared
/// allowance.
fn candidates_with_work<'a>(
    q: CandidateQuery<'a>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &std::rc::Rc<crate::image_lock::ProbeWork>,
) -> Option<Cands<'a>> {
    candidates_with_facts_in(q, facts, false, std::rc::Rc::clone(work))
}

/// Candidates for the deliberate image-edge query: the same set as [`candidates_with_facts`], plus
/// the clipped direct pictures whose edge control can lie outside their stored box. Only this query
/// asks for them, so ordinary picking, windows and snaps keep their stored-box answers.
fn edge_candidates_with_work<'a>(
    q: CandidateQuery<'a>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &std::rc::Rc<crate::image_lock::ProbeWork>,
) -> Option<Cands<'a>> {
    candidates_with_facts_in(q, facts, true, std::rc::Rc::clone(work))
}

fn candidates_with_facts_in<'a>(
    q: CandidateQuery<'a>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    edge_controls: bool,
    work: std::rc::Rc<crate::image_lock::ProbeWork>,
) -> Option<Cands<'a>> {
    let CandidateQuery { d, space, ix, query, infinite, rev, view } = q;
    if let Some(ix) = ix {
        // A container's displayed text can lie outside its stored box, so the stored-box query
        // alone would not find it: the index's cached displayed envelopes add the containers the
        // probe meets. One measurement per view context, not one per pointer probe.
        let envelopes = if edge_controls { ix.edge_envelopes_with(d, view, facts) } else { ix.envelopes_with(d, view, facts) };
        // The stored-box query always runs. An envelope build that stopped before one container
        // leaves that container unmeasured, not the whole space: the index still narrows every
        // object whose stored box the probe meets, and the unmeasured containers are added
        // separately below. A container's stored box cannot enclose a displayed value or an
        // image's own clip control, so those reach the exact test without it.
        if let Some(mut idx) = ix.query(query, infinite) {
            if let cadcraft_doc::AnnoView::Viewport(factor) = view.anno {
                ix.query_annotative(d, factor, d.anno_all_visible(), query, facts, &mut idx);
            }
            envelopes.query(query, &mut idx);
            if edge_controls {
                idx.extend(ix.edge_controls_in(query));
            }
            // The containers the build could not bound. For a picture-only reference the stored
            // box still encloses what the view draws (a painted edge is cut from the placed
            // rectangle), so a probe that misses that box cannot reach it and the exact test is
            // skipped. A reference with displayed text, a top-level annotative object drawn at
            // another scale, and every reference of the deliberate edge query (whose clip control
            // can lie outside the rectangle) keep the exact test whatever the box says.
            for &i in envelopes.unresolved() {
                let Some(e) = ix.entity(i) else { continue };
                let outside = crate::image_lock::may_display_outside_stored_bounds(facts, e)
                    || (edge_controls && crate::image_lock::may_control_outside_stored_bounds(facts, e));
                if outside || ix.bounds(i).intersects(query) {
                    idx.push(i);
                }
            }
            idx.sort_unstable();
            idx.dedup();
            let facts = std::sync::Arc::clone(facts);
            let it = move |i: u32| ix.entity(i).map(|e| (e.as_ref(), ix.probe_bounds(d, view, i, &envelopes, &facts, &work)));
            return Some(if rev { Box::new(idx.into_iter().rev().filter_map(it)) } else { Box::new(idx.into_iter().filter_map(it)) });
        }
        let n = u32::try_from(ix.len()).unwrap_or(u32::MAX);
        let facts = std::sync::Arc::clone(facts);
        let it = move |i: u32| ix.entity(i).map(|e| (e.as_ref(), ix.probe_bounds(d, view, i, &envelopes, &facts, &work)));
        return Some(if rev { Box::new((0..n).rev().filter_map(it)) } else { Box::new((0..n).filter_map(it)) });
    }
    let store = d.space(space)?;
    if rev {
        let ents: Vec<&Entity> = store.iter().map(|e| e.as_ref()).collect();
        Some(Box::new(ents.into_iter().rev().map(|e| (e, None))))
    } else {
        Some(Box::new(store.iter().map(|e| (e.as_ref(), None))))
    }
}

/// The topmost entity within `aperture` of `p`: the one drawn last (on top in the draw order), not
/// the nearest, as AutoCAD 2024 picks (two objects under the pickbox: the one drawn later is
/// picked, and DRAWORDER changes which).
pub fn pick(d: &Drawing, space: &Space, p: Vec2, aperture: f64) -> Option<Handle> {
    pick_in(d, space, &[], p, aperture)
}

/// [`pick`] through a layout viewport: the objects on the layers in `frozen`, the layers frozen
/// in that viewport, are not drawn there and are not picked.
pub fn pick_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, p: Vec2, aperture: f64) -> Option<Handle> {
    let ix = spatial::index(d, space);
    pick_with(d, space, &ix, view.into(), p, aperture)
}

/// Candidates [`pick_with`] takes from the tree and sorts; with more, it reads the index topmost
/// first instead (see [`SpatialIndex::top_down`]).
const PICK_SORTED_MAX: usize = 1024;
/// Entities [`pick_with`] reads topmost first before it sorts the tree's candidates after all: a
/// few microseconds when none of them is a hit.
const PICK_TOP_SCAN: usize = 4096;

pub(crate) fn pick_with<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    view: impl Into<PickView<'a>>,
    p: Vec2,
    aperture: f64,
) -> Option<Handle> {
    pick_scanning(d, space, ix, view, p, aperture, PICK_SORTED_MAX, PICK_TOP_SCAN)
}

/// [`pick_with`] with its limits: up to `sorted_max` candidates are sorted, more are read topmost
/// first, up to `budget` of them, before the rest are sorted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_scanning<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    view: impl Into<PickView<'a>>,
    p: Vec2,
    aperture: f64,
    sorted_max: usize,
    budget: usize,
) -> Option<Handle> {
    let facts = crate::image_lock::facts(d);
    let view = view.into();
    let q = PickScan { d, space, ix, view, p, aperture, sorted_max, budget };
    pick_scanning_with_facts(q, &facts)
}

fn pick_scanning_with_facts<'a>(q: PickScan<'a>, facts: &std::sync::Arc<crate::image_lock::PictureFacts>) -> Option<Handle> {
    let PickScan { d, space, ix, view, p, aperture, sorted_max, budget } = q;
    let probe = Bounds2::new(p, p).expand(aperture);
    let query = probe.expand(aperture);
    // One viewport's boxes, and one check that the cached hit geometry is current, serve every
    // candidate, from whichever of the readings below asks.
    let boxes = std::cell::RefCell::new(ViewportBounds::new(view.frozen));
    // One exact allowance serves every candidate of this probe.
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let _cache = hit_geom_cache::scope(d, view.frozen);
    let hit = |e: &Entity, known: Option<Bounds2>| {
        if !selectable(d, space, e, view) {
            return false;
        }
        if gate(d, e, view, facts, &work) {
            return (is_infinite(e) || bounds_of_with_facts(d, e, known, view, facts, &work).expand(aperture).intersects(&probe))
                && locked_distance(d, e, p, aperture / 4.0, view, facts, &work) <= aperture;
        }
        let Some((resolved, ann)) = selection_geometry(d, e, view) else { return false };
        let e = resolved.as_ref();
        let known = if ann { None } else { known };
        let boxes = &mut *boxes.borrow_mut();
        (is_infinite(e) || touch_box_in(d, e, known, boxes).expand(aperture).intersects(&probe))
            && entity_distance_in(d, e, boxes, p, aperture / 4.0) <= aperture
    };
    // The index's own boxes are the drawing's annotation scale and the stored content of a
    // container, so the candidates a view reaches can lie outside them: its displayed annotation
    // boxes and its displayed container text are added here, as [`candidates`] adds them.
    let envelopes = ix.as_ref().map(|ix| ix.envelopes_with(d, view, facts));
    let mut extra: Vec<u32> = Vec::new();
    if let Some(ix) = ix {
        if let cadcraft_doc::AnnoView::Viewport(factor) = view.anno {
            ix.query_annotative(d, factor, d.anno_all_visible(), &query, facts, &mut extra);
        }
        if let Some(env) = &envelopes {
            env.query(&query, &mut extra);
        }
    }
    // The box to test a candidate by: the one the view displays, not the index's stored box.
    let bounds_at =
        |ix: &SpatialIndex, i: u32| envelopes.as_ref().map_or_else(|| Some(ix.bounds(i)), |env| ix.probe_bounds(d, view, i, env, facts, &work));
    // Candidates come topmost first: the first within the aperture is the one.
    let topmost = |ix: &SpatialIndex, cands: Vec<u32>, below: u32| {
        cands
            .into_iter()
            .rev()
            .filter(|i| *i < below)
            .filter_map(|i| ix.entity(i).map(|e| (e, i)))
            .find(|(e, i)| hit(e, bounds_at(ix, *i)))
            .map(|(e, _)| e.handle)
    };
    // The index's fast paths read its stored boxes only, which cannot hold a reference whose
    // unmeasured content may display outside them: that reference is added by the candidate
    // fallback at the end, so the fast paths are used only when no such reference exists.
    let unmeasured_outside = envelopes.as_ref().is_some_and(|env| {
        env.unresolved()
            .iter()
            .any(|i| ix.as_ref().and_then(|ix| ix.entity(*i)).is_some_and(|e| crate::image_lock::may_display_outside_stored_bounds(facts, e)))
    });
    if let Some(ix) = ix
        && !unmeasured_outside
    {
        match ix.query_at_most(&query, true, sorted_max) {
            Some(Some(cands)) => {
                let mut cands = cands;
                cands.extend(extra);
                cands.sort_unstable();
                cands.dedup();
                return topmost(ix, cands, u32::MAX);
            }
            // Many candidates: the drawing is shown small and the aperture covers much of it. The
            // topmost hit is usually near the top of the draw order: look there first, and sort
            // the tree's candidates only to test the ones below those already examined. A
            // candidate the index's stored boxes do not hold cannot be ranked that way, so its
            // presence sends the query down the full candidate route instead.
            Some(None) if extra.is_empty() => {
                if let Some(mut top) = ix.top_down(&query, true, budget) {
                    if let Some((_, e, _)) = top.by_ref().find(|(i, e, _)| hit(e, bounds_at(ix, *i))) {
                        return Some(e.handle);
                    }
                    let floor = top.floor();
                    if floor == 0 {
                        return None;
                    }
                    return topmost(ix, ix.query(&query, true)?, floor);
                }
            }
            _ => {}
        }
    }
    let q = CandidateQuery { d, space, ix, query: &query, infinite: true, rev: true, view };
    candidates_with_work(q, facts, &work)?.find(|(e, known)| hit(e, *known)).map(|(e, _)| e.handle)
}

/// Every entity within `aperture` of `p`, topmost first (so the first is what [`pick`] chooses):
/// the objects selection cycling lists.
pub fn pick_all(d: &Drawing, space: &Space, p: Vec2, aperture: f64) -> Vec<Handle> {
    pick_all_in(d, space, &[], p, aperture)
}

/// [`pick_all`] through a layout viewport that freezes the layers in `frozen` ([`pick_in`]).
pub fn pick_all_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, p: Vec2, aperture: f64) -> Vec<Handle> {
    let view = view.into();
    let ix = spatial::index(d, space);
    let probe = Bounds2::new(p, p).expand(aperture);
    let facts = crate::image_lock::facts(d);
    let query = probe.expand(aperture);
    let q = CandidateQuery { d, space, ix: &ix, query: &query, infinite: true, rev: true, view };
    // One exact allowance serves the whole cycling list.
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let Some(cands) = candidates_with_work(q, &facts, &work) else { return Vec::new() };
    let mut boxes = ViewportBounds::new(view.frozen);
    let _cache = hit_geom_cache::scope(d, view.frozen);
    cands
        .filter(|(e, known)| {
            if !selectable(d, space, e, view) {
                return false;
            }
            if gate(d, e, view, &facts, &work) {
                return (is_infinite(e) || bounds_of_with_facts(d, e, *known, view, &facts, &work).expand(aperture).intersects(&probe))
                    && locked_distance(d, e, p, aperture / 4.0, view, &facts, &work) <= aperture;
            }
            let Some((resolved, ann)) = selection_geometry(d, e, view) else { return false };
            let e = resolved.as_ref();
            let known = if ann { None } else { *known };
            (is_infinite(e) || touch_box_in(d, e, known, &mut boxes).expand(aperture).intersects(&probe))
                && entity_distance_in(d, e, &mut boxes, p, aperture / 4.0) <= aperture
        })
        .map(|(e, _)| e.handle)
        .collect()
}

/// A deliberate image-edge target: the leaf IMAGE entity a click on an edge finds, and the
/// top-level object that shows it (itself for an image in the drawing, else the reference whose
/// block definition holds it). `owner` names the definition that directly holds the leaf, which
/// is where its lock is stored; every reference of that block shares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageTarget {
    pub top: Handle,
    pub leaf: Handle,
    pub owner: Option<String>,
}

/// The deliberate image-edge target of `d` at `p` in `space` within `aperture`: the topmost
/// candidate whose own image edge (or one of its block definition's image leaves, through every
/// reference) is within the pick box. The candidate order, visibility and the block-depth/cycle
/// limits are [`pick_in`]'s, so an overlap chooses between the same objects as a click and a
/// locked image neither wins one nor hides another eligible object.
///
/// The edge is geometric: the visible clip boundary when clipping is active, else the placed
/// quadrilateral, cut by the references' XCLIP regions and the active viewport's region. Pixels
/// and IMAGEFRAME are not consulted, so an unloaded image and a hidden frame are reached the same
/// way.
pub fn image_edge_target<'a>(
    d: &'a Drawing,
    space: &Space,
    view: impl Into<PickView<'a>>,
    p: Vec2,
    aperture: f64,
    viewport: Option<&cadcraft_render::clip::PolyClip>,
) -> Option<ImageTarget> {
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let q = crate::image_lock::EdgeHit { p, aperture, view: view.into(), viewport };
    image_edge_target_with_work(d, space, None, q, &work)
}

pub(crate) fn image_edge_target_with_work<'a>(
    d: &'a Drawing,
    space: &Space,
    top: Option<Handle>,
    edge: crate::image_lock::EdgeHit<'a>,
    work: &std::rc::Rc<crate::image_lock::ProbeWork>,
) -> Option<ImageTarget> {
    let crate::image_lock::EdgeHit { p, aperture, view, viewport } = edge;
    // Outside the active viewport there is no displayed edge to reach.
    if viewport.is_some_and(|v| !v.contains(p)) {
        return None;
    }
    if let Some(top) = top {
        let e = d.space(space)?.get(top)?;
        if !selectable(d, space, e, view) {
            return None;
        }
        let facts = crate::image_lock::facts(d);
        let (owner, leaf) = work.with_remaining(|left| crate::image_lock::edge_hit_within(d, e, edge, &facts, left))?;
        return Some(ImageTarget { top, leaf, owner });
    }
    let ix = spatial::index(d, space);
    let facts = crate::image_lock::facts(d);
    let probe = Bounds2::new(p, p).expand(aperture);
    let query = probe.expand(aperture);
    let q = CandidateQuery { d, space, ix: &ix, query: &query, infinite: true, rev: true, view };
    // One exact allowance serves every candidate of this deliberate edge query.
    for (e, known) in edge_candidates_with_work(q, &facts, work)? {
        if !selectable(d, space, e, view) {
            continue;
        }
        // A direct picture's own clip can share no area with it and keep the fallback control far
        // outside its placement bounds. The bounded edge walk below is its test; the placement box
        // is no filter for it here. Every other object keeps the stored-box prefilter, except a
        // container, whose image leaf can sit outside the box too: this deliberate query may use
        // the lock's own displayed-content walk to reach it.
        let direct_picture = matches!(e.kind, EntityKind::Image(_));
        let reaches = if crate::image_lock::is_image_container(e) {
            let own = own_bounds(d, e, None, view);
            displayed_with_facts(d, e, own, view, &facts, work)
        } else {
            bounds_of_with_facts(d, e, known, view, &facts, work)
        };
        if !direct_picture && !is_infinite(e) && !reaches.expand(aperture).intersects(&probe) {
            continue;
        }
        let found = work.with_remaining(|left| crate::image_lock::edge_hit_within(d, e, edge, &facts, left));
        if let Some((owner, leaf)) = found {
            return Some(ImageTarget { top: e.handle, leaf, owner });
        }
    }
    None
}

/// The deliberate image edge within the already selected `top` object. Selection cycling can
/// choose a lower overlapping reference, so its image control must resolve that reference's leaf
/// instead of substituting the global topmost reference. A miss stays a miss. The leaf walk,
/// aperture, displayed visibility, ordering and clips are the unfiltered edge query's.
pub fn image_edge_target_on<'a>(
    d: &Drawing,
    space: &Space,
    view: impl Into<PickView<'a>>,
    top: Handle,
    p: Vec2,
    aperture: f64,
    viewport: Option<&cadcraft_render::clip::PolyClip>,
) -> Option<ImageTarget> {
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let q = crate::image_lock::EdgeHit { p, aperture, view: view.into(), viewport };
    image_edge_target_with_work(d, space, Some(top), q, &work)
}

/// Whether PREVIEWFILTER keeps `e` from being highlighted under the cursor: bits 1 objects on
/// locked layers, 2 xrefs, 4 tables, 8 multiline text, 16 hatches, 32 objects in groups.
pub fn preview_filtered(d: &Drawing, e: &Entity, filter: u8) -> bool {
    let on = |bit: u8| filter & bit != 0;
    (on(1) && d.layer(&e.common.layer).is_some_and(|l| l.locked))
        || (on(2) && matches!(&e.kind, EntityKind::Insert(i) if d.block(&i.block).is_some_and(|b| b.xref_path.is_some())))
        || (on(4) && matches!(e.kind, EntityKind::Table(_)))
        || (on(8) && matches!(e.kind, EntityKind::MText(_)))
        || (on(16) && matches!(e.kind, EntityKind::Hatch(_)))
        || (on(32) && d.groups.iter().any(|g| g.members.contains(&e.handle)))
}

fn seg_hits_box(a: Vec2, b: Vec2, bx: &Bounds2) -> bool {
    if bx.contains(a) || bx.contains(b) {
        return true;
    }
    let c = bx.corners();
    (0..4).any(|i| cadcraft_geom::line_line(&Line::new(a, b), &Line::new(c[i], c[(i + 1) % 4])).is_some())
}

/// Window selection (entirely inside) or crossing selection (inside or touching).
pub fn select_window(d: &Drawing, space: &Space, bx: Bounds2, crossing: bool) -> Vec<Handle> {
    select_window_in(d, space, &[], bx, crossing)
}

/// [`select_window`] through a layout viewport: the objects on the layers in `frozen`, the layers
/// frozen in that viewport, are not drawn there and are not selected.
pub fn select_window_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, bx: Bounds2, crossing: bool) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    select_window_with(d, space, &ix, view.into(), bx, crossing)
}

pub(crate) fn select_window_with<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    view: impl Into<PickView<'a>>,
    bx: Bounds2,
    crossing: bool,
) -> Vec<Handle> {
    let view = view.into();
    let facts = crate::image_lock::facts(d);
    let q = CandidateQuery { d, space, ix, query: &bx, infinite: crossing, rev: false, view };
    // One exact allowance serves every candidate of this window.
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let Some(cands) = candidates_with_work(q, &facts, &work) else { return Vec::new() };
    let tol = window_tol(&bx);
    let _cache = hit_geom_cache::scope(d, view.frozen);
    let mut boxes = ViewportBounds::new(view.frozen);
    cands
        .filter(|(e, known)| {
            if !selectable(d, space, e, view) {
                return false;
            }
            if gate(d, e, view, &facts, &work) {
                return locked_in_window(d, e, WindowProbe { known: *known, bx, crossing, tol }, view, &facts, &work);
            }
            let Some((resolved, ann)) = selection_geometry(d, e, view) else { return false };
            let known = if ann { None } else { *known };
            in_window_in(d, resolved.as_ref(), known, &mut boxes, &bx, crossing, tol)
        })
        .map(|(e, _)| e.handle)
        .collect()
}

/// The tessellation tolerance window and crossing tests use for a box.
pub(crate) fn window_tol(bx: &Bounds2) -> f64 {
    (bx.width() + bx.height()).max(1e-9) / 2000.0
}

/// Whether a window box (`crossing` false: entirely inside) or a crossing box (inside or
/// touching its geometry, not just its bounding box) selects `e`.
pub(crate) fn in_window(d: &Drawing, e: &Entity, known: Option<Bounds2>, bx: &Bounds2, crossing: bool, tol: f64) -> bool {
    in_window_in(d, e, known, &mut ViewportBounds::new(&[]), bx, crossing, tol)
}

/// [`in_window`] through the layout viewport `view`: a block reference is inside the box, or
/// touches it, by the parts that viewport draws ([`bounds_in`], [`hit_polylines_in`]).
fn in_window_in<'a>(
    d: &'a Drawing,
    e: &Entity,
    known: Option<Bounds2>,
    view: &mut ViewportBounds<'a>,
    bx: &Bounds2,
    crossing: bool,
    tol: f64,
) -> bool {
    let infinite = is_infinite(e);
    let eb = bounds_in(d, e, known, view);
    if !infinite && bx.contains_box(&eb) {
        return true;
    }
    // A window also holds a text whose box it doesn't hold when it holds what the text draws
    // ([`drawn_text`], #3731). Only a text whose box reaches into the window is shaped.
    if !crossing {
        return !infinite
            && eb.intersects(bx)
            && drawn_text(d, e).is_some_and(|strokes| bx.contains_box(&Bounds2::from_points(strokes.into_iter().flatten())));
    }
    if !infinite && !outline_in(d, e, view, eb).intersects(bx) {
        return false;
    }
    let polys = selection_polylines(d, e, view, tol);
    let hit = polys.iter().any(|pl| {
        if pl.len() == 1 {
            pl.first().is_some_and(|p| bx.contains(*p))
        } else {
            pl.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| seg_hits_box(*a, *b, bx)))
        }
    });
    // A crossing box entirely inside plain text, or inside the text of a dimension, multileader
    // or block reference, selects it; so does one over what a block reference fills.
    if hit
        || (eb.contains_box(bx) && (matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_)) || wholly_inside(d, e, view, tol, &bx.corners())))
        || (matches!(e.kind, EntityKind::Insert(_)) && insert_fill_hits_box(d, e, bx, tol, view.frozen()))
    {
        return true;
    }
    // Likewise inside a blank MTEXT's frame (a multileader's too), where picking also selects it.
    if blank_mtext_box(d, e).is_some_and(|frame| frame.contains_box(bx)) {
        return true;
    }
    // SOLID/TRACE are filled polygons. A crossing window wholly within the
    // fill must select them even when it does not touch their outline. Check
    // the polygon, not just its bounding rectangle (which can cover empty
    // space around triangular solids).
    if matches!(e.kind, EntityKind::Solid(_) | EntityKind::Trace(_)) && eb.contains_box(bx) {
        return e.kind.prims().iter().any(|prim| match prim {
            Prim::Fill(poly) => bx.corners().iter().all(|p| cadcraft_geom::point_in_polygon(poly, *p)),
            _ => false,
        });
    }
    false
}

/// The window and crossing test for an object the view draws a locked picture through ([`gate`]):
/// its own bounding box is not a target.
fn locked_in_window(
    d: &Drawing,
    e: &Entity,
    probe: WindowProbe,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> bool {
    let WindowProbe { known, bx, crossing, tol } = probe;
    let bx = &bx;
    let infinite = is_infinite(e);
    let container = crate::image_lock::is_image_container(e);
    // A container's own box, measured from the drawing: `known` from an indexed candidate carries
    // its displayed content, and that is the box of what it displays, not the proof an ordinary
    // enclosure asks for.
    let own = own_bounds(d, e, if container { None } else { known }, view);
    // The gate found a painted locked picture, so the container's own box is withdrawn: an
    // image-only reference is not reached by crossing its pixels. Real geometry, drawn text and
    // visible image edges remain.
    // Past those answers the query may still reach displayed text outside the object's own box, so
    // the probe is tested against the box that content occupies (measured once here, not per
    // route — the exact test below walks the same regions).
    let widened = if container {
        #[cfg(test)]
        WINDOW_CONTENT_MEASURES.with(|c| c.set(c.get().saturating_add(1)));
        displayed_with_facts(d, e, own, view, facts, work)
    } else {
        own
    };
    if !infinite && !widened.intersects(bx) {
        return false;
    }
    // A whole-object window on a block-content container is proved from the renderer's own display
    // list, text included. That proof does not depend on the picture walk's or the text scan's
    // caps, so a large block that holds a locked picture is still selected when the window
    // encloses everything it draws and the probe's exact allowance can fund the renderer build.
    // Once the allowance is spent, a later gated object whose build refuses has no target in
    // this probe.
    if !crossing && container && !infinite {
        let mut window = RectWindow(bx);
        match drawn_window_proof(d, e, tol, view, facts, &mut window, work) {
            DrawnProof::Refused => return false,
            DrawnProof::Drawn(enclosed) => return enclosed,
            DrawnProof::NotApplicable => {}
        }
    }
    let (polys, edges_complete) = hit_polylines_scan(d, e, tol, view, facts, work);
    // Displayed text may only make a whole-object enclosure stricter. A crossing box takes the
    // drawing's own targets (the drawn strokes), never a value box the drawing does not have.
    let attrs = if crossing {
        cadcraft_render::AttributeBoxScan { boxes: Vec::new(), complete: true, work: 0 }
    } else {
        content_scan(d, e, view, facts, work)
    };
    if crossing {
        let hit = polys.iter().any(|pl| {
            if pl.len() == 1 {
                pl.first().is_some_and(|p| bx.contains(*p))
            } else {
                pl.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| seg_hits_box(*a, *b, bx)))
            }
        });
        if hit {
            return true;
        }
        // A crossing box wholly inside a block's filled content selects the block: its drawn
        // fills and its unlocked pictures' pixels, not a locked picture's interior and not its
        // own bounding rectangle.
        if matches!(e.kind, EntityKind::Insert(_)) && locked_fill_hits_box(d, e, bx, tol, view, work) {
            return true;
        }
        // Likewise inside a blank MTEXT's frame (a multileader's too), where picking also selects it.
        if blank_mtext_box(d, e).is_some_and(|frame| frame.contains_box(bx)) {
            return true;
        }
        // SOLID/TRACE are filled polygons. A crossing window wholly within the
        // fill must select them even when it does not touch their outline. Check
        // the polygon, not just its bounding rectangle (which can cover empty
        // space around triangular solids).
        if matches!(e.kind, EntityKind::Solid(_) | EntityKind::Trace(_)) && own.contains_box(bx) {
            return e.kind.prims().iter().any(|prim| match prim {
                Prim::Fill(poly) => bx.corners().iter().all(|p| cadcraft_geom::point_in_polygon(poly, *p)),
                _ => false,
            });
        }
        return false;
    }
    // A whole-object window: every displayed part of the reference must be inside it — its
    // visible geometry and images' edges, and its eligible text.
    // A scan a limit stopped early is not proof, so it refuses rather than letting a partial list
    // stand for the whole reference. A rectangle is convex, so every edge between two points inside
    // it is inside too, and one shared [`cadcraft_render::WindowProof`] bounds the text proofs.
    // A clip can leave only text, so either eligible text or polylines makes a nonempty proof.
    !infinite
        && edges_complete
        && attrs.complete
        && (!polys.is_empty() || !attrs.boxes.is_empty())
        && polys.iter().flatten().all(|p| bx.contains(*p))
        && cadcraft_render::WindowProof::new(&bx.corners()).is_some_and(|mut proof| attrs.boxes.iter().all(|t| proof.encloses(t)))
}

/// Fence selection: entities crossed by, or running along, the fence polyline.
pub fn select_fence(d: &Drawing, space: &Space, fence: &[Vec2]) -> Vec<Handle> {
    select_fence_in(d, space, &[], fence)
}

/// [`select_fence`] through a layout viewport that freezes the layers in `frozen`
/// ([`select_window_in`]).
pub fn select_fence_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, fence: &[Vec2]) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    select_fence_with(d, space, &ix, view.into(), fence)
}

/// Fence selection for editing commands that work at crossings. Ordinary FENCE also takes
/// collinear edges.
pub(crate) fn select_fence_crossings_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, fence: &[Vec2]) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    fence_hits_with(d, space, &ix, view.into(), fence, false)
}

/// Whether the finite straight segments `a` and `b` are collinear and share more than a point.
/// Collinear allows for rounding: each coordinate can be a few units in its last place off the
/// value drawn, and the subtractions and products below round again. The offset is measured from
/// `line.a` because a point snapped on the line is computed as `line.a + (line.b - line.a) * t`
/// and carries `line.a`'s rounding. A parallel line beside the fence is a miss, except in the
/// small band that the allowance gives; the band is widest near the end that a long sloped line
/// is not drawn from (see ROUNDING).
fn segments_share_length(a: &Line, b: &Line) -> bool {
    /// Units in the last place allowed for each rounding. A point that comes through block
    /// transforms has been rounded a few times; 6 is a margin above that count, not a derived
    /// bound. Beside a diagonal from (0, 0) to (1e12, 1e12), a fence near the origin misses from
    /// an offset of about 0.008 when the line is drawn from the far end, and from 1.6e-14 when it
    /// is drawn from the origin. Beside a short line near (1e12, 1e12), a fence misses from about
    /// 0.003 in both directions.
    const ROUNDING: f64 = 6.0;
    let scale = |v: Vec2| v.x.abs().max(v.y.abs());
    let (da, db) = (a.b - a.a, b.b - b.a);
    let (sa, sb) = (scale(da), scale(db));
    if !(da.is_finite() && db.is_finite() && sa > 0.0 && sb > 0.0) {
        return false;
    }
    let (line, probe, run, length) = if sa >= sb { (a, b, da, sa) } else { (b, a, db, sb) };
    let direction = run / length;
    // The direction's smaller part is rounded to a multiple of the smallest subnormal when it is
    // that small. A horizontal or vertical line has none to round.
    let tilt = if run.x == 0.0 || run.y == 0.0 { 0.0 } else { ROUNDING * f64::from_bits(1) };
    // The coordinate along the line's dominant axis, where the direction is exactly 1 or -1.
    let coord = |p: Vec2| if direction.x.abs() >= direction.y.abs() { p.x } else { p.y };
    let on_line = |point: Vec2| {
        let offset = point - line.a;
        if !offset.is_finite() {
            return false;
        }
        // The distance from the line, times the direction's length (1 to √2).
        let across = (direction.x * offset.y - direction.y * offset.x).abs();
        // `ROUNDING` units in the last place of a magnitude `v`, taken before any sum, so that
        // coordinates near the largest finite value cannot overflow the allowance.
        let relative = |v: f64| ROUNDING * f64::EPSILON * v;
        // The same for a value rounded where it is stored or computed: below the normal range a
        // unit in the last place is the smallest subnormal, not a part of the value.
        let ulps = |v: f64| relative(v).max(ROUNDING * f64::from_bits(1));
        // How far a rounding of the x and the y coordinates of `p` and `q`, or of their
        // difference, moves a point across the line, per unit of rounding.
        let spread = |p: Vec2, q: Vec2| [direction.y.abs() * p.x.abs().max(q.x.abs()), direction.x.abs() * p.y.abs().max(q.y.abs())];
        let ([px, py], [lx, ly]) = (spread(line.a, point), spread(line.a, line.b));
        // Across the line: the rounding of `line.a` and the probe point, and of the offset
        // between them; the direction's, which only the offset's part along the line multiplies,
        // from both ends of the line (over its length, and only as a part of their size: a whole
        // subnormal over a line a few subnormals long would turn it by any angle) and from its
        // smaller part; and the products'.
        let along = coord(offset).abs();
        let allowance = ulps(px)
            + ulps(py)
            + (relative(lx) + relative(ly)) * (along / length)
            + tilt * along
            + ulps((direction.x * offset.y).abs())
            + ulps((direction.y * offset.x).abs());
        allowance.is_finite() && across <= allowance
    };
    if !on_line(probe.a) || !on_line(probe.b) {
        return false;
    }
    // The dominant axis already measures the common interval. It also works for a short
    // segment whose length is smaller than the usual drawing tolerance.
    let (a0, a1, b0, b1) = (coord(a.a), coord(a.b), coord(b.a), coord(b.b));
    a0.min(a1).max(b0.min(b1)) < a0.max(a1).min(b0.max(b1))
}

/// The straight segments `e` draws, for the fence overlap test. Curves stay with the tessellation
/// the crossing test uses: a chord is not a drawn straight segment. A block reference, a
/// dimension or multileader drawn from a block, a tolerance frame, a table, an image and an OLE
/// object's frame draw through the renderer; there a selection-only build leaves curves and text
/// out, so every polyline it returns is a run of drawn straight pieces, a closed block polyline's
/// sides included. A pattern hatch's drawn strokes count too, its boundary sides staying with
/// prims. A ray counts only ahead of its base, and an xline counts on both sides. A SOLID or TRACE
/// draws the sides of its outline.
fn has_straight_overlap(
    d: &Drawing,
    e: &Entity,
    tol: f64,
    view: PickView<'_>,
    fence: &[Line],
    skip_locked_images: bool,
    work: Option<&crate::image_lock::ProbeWork>,
) -> bool {
    let overlaps = |edge: Line| fence.iter().any(|f| segments_share_length(f, &edge));
    let renderer = matches!(
        &e.kind,
        EntityKind::Insert(_)
            | EntityKind::Dimension(_)
            | EntityKind::MLeader(_)
            | EntityKind::Tolerance(_)
            | EntityKind::Table(_)
            | EntityKind::Image(_)
    ) || draws_a_block(e)
        || matches!(&e.kind, EntityKind::Unknown(u) if u.is_ole_frame());
    let hatch = matches!(&e.kind, EntityKind::Hatch(h) if draws_pattern_lines(h));
    if renderer || hatch {
        let opts = cadcraft_render::Options { tolerance: tol, fill: false, image_frames: false, skip_locked_images, ..Default::default() };
        let list = match work {
            Some(work) => work
                .with_remaining(|left| cadcraft_render::build_straight_entities_in_viewport_within(d, std::iter::once(e), &opts, view.frozen, left)),
            None => cadcraft_render::build_straight_entities_in_viewport(d, std::iter::once(e), &opts, view.frozen),
        };
        if work.is_some() && list.truncated {
            // A refused exact build supplies no partial list as an overlap proof.
            return false;
        }
        let drawn = list.prims.iter().any(|p| match p.kind {
            cadcraft_render::Kind::Polyline => list.points(p).windows(2).any(|w| overlaps(Line::new(w[0], w[1]))),
            cadcraft_render::Kind::Infinite { ray } => match list.points(p) {
                [base, dir] => infinite_straight_overlap(*base, *dir, ray, fence),
                _ => false,
            },
            _ => false,
        });
        if renderer {
            // What these types draw comes from the renderer, so a miss there is a miss: prims()
            // could add a spline multileader's chords.
            return drawn;
        }
        if drawn {
            return true;
        }
        // A pattern hatch's boundary sides stay with prims.
    }
    e.kind.prims().into_iter().any(|p| match p {
        Prim::Seg(cadcraft_geom::Segment::Line(l)) => overlaps(l),
        Prim::Infinite { base, dir, ray } => infinite_straight_overlap(base, dir, ray, fence),
        // Each side of the outline, the one back to the first corner included; no diagonal.
        Prim::Fill(outline) => outline.iter().zip(outline.iter().cycle().skip(1)).any(|(a, b)| overlaps(Line::new(*a, *b))),
        _ => false,
    })
}

/// Whether a fence runs along the part of a ray or xline that is drawn. The measured edge starts
/// at the base point and ends at the farthest fence point: a line out to 1e9 would widen the
/// rounding allowance of [`segments_share_length`] with its distance from the base.
fn infinite_straight_overlap(base: Vec2, dir: Vec2, ray: bool, fence: &[Line]) -> bool {
    let directions = if ray { [Some(dir), None] } else { [Some(dir), Some(-dir)] };
    directions.into_iter().flatten().any(|dir| {
        let reach = fence.iter().flat_map(|f| [f.a, f.b]).map(|p| (p - base).dot(dir)).fold(f64::NEG_INFINITY, f64::max);
        // A ray is not drawn behind its base, and a fence touching the base at one point shares
        // no length.
        reach > 0.0 && fence.iter().any(|f| segments_share_length(f, &Line::new(base, base + dir * reach)))
    })
}

pub(crate) fn select_fence_with<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    view: impl Into<PickView<'a>>,
    fence: &[Vec2],
) -> Vec<Handle> {
    fence_hits_with(d, space, ix, view.into(), fence, true)
}

fn fence_hits_with<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    view: PickView<'a>,
    fence: &[Vec2],
    include_overlap: bool,
) -> Vec<Handle> {
    let fb = Bounds2::from_points(fence.iter().copied());
    let tol = (fb.width() + fb.height()).max(1e-9) / 2000.0;
    let probe = fb.expand(tol);
    let fence_lines: Vec<Line> = fence.windows(2).filter_map(|f| Some(Line::new(*f.first()?, *f.get(1)?))).collect();
    if fence_lines.is_empty() {
        return Vec::new();
    }
    let facts = crate::image_lock::facts(d);
    let q = CandidateQuery { d, space, ix, query: &probe, infinite: true, rev: false, view };
    // One exact allowance serves every candidate of this fence.
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let Some(cands) = candidates_with_work(q, &facts, &work) else { return Vec::new() };
    let _cache = hit_geom_cache::scope(d, view.frozen);
    let mut boxes = ViewportBounds::new(view.frozen);
    let mut out = Vec::new();
    for (e, known) in cands {
        if !selectable(d, space, e, view) {
            continue;
        }
        // An object the view draws a locked picture through is crossed on its drawn content and the
        // locked pictures' painted edges.
        let locked = gate(d, e, view, &facts, &work);
        let Some((shown, ann)) = selection_geometry(d, e, view) else { continue };
        let resolved = shown;
        let test_e = resolved.as_ref();
        let known = if ann { None } else { known };
        // Infinite objects have no useful bounds; like window selection, test their geometry directly.
        if !is_infinite(test_e) {
            let reach = if locked { bounds_of_with_facts(d, test_e, known, view, &facts, &work) } else { touch_box_in(d, test_e, known, &mut boxes) };
            if !reach.intersects(&probe) {
                continue;
            }
        }
        let polys = if locked { hit_polylines_scan(d, test_e, tol, view, &facts, &work).0 } else { selection_polylines(d, test_e, &mut boxes, tol) };
        let crossed = if locked {
            polylines_cross(&polys, fence_lines.iter().copied(), fence_lines.len(), &work).unwrap_or(false)
        } else {
            ordinary_fence_crosses(&polys, fence_lines.iter().copied())
        };
        let along = include_overlap
            && !crossed
            && if locked {
                // A locked picture's painted boundary and the container's straight drawn pieces
                // are its overlap targets. The painted edges come only from the locked leaf scan,
                // not from renderer polylines that include arc chords; the straight build draws
                // on the same probe allowance and excludes curves and locked image frames.
                let leaf = work.hits(d, e, view, &facts);
                leaf_edges_overlap(&leaf.0, &fence_lines, &work).unwrap_or(false)
                    || has_straight_overlap(d, test_e, tol, view, &fence_lines, true, Some(&work))
            } else {
                has_straight_overlap(d, test_e, tol, view, &fence_lines, false, None)
            };
        if crossed || along {
            out.push(e.handle);
        }
    }
    out
}

fn probe_affords(work: &crate::image_lock::ProbeWork, cost: usize) -> bool {
    work.with_remaining(|left| {
        let ok = cost <= *left;
        *left = left.saturating_sub(cost);
        ok
    })
}

fn ordinary_fence_crosses(polys: &[Vec<Vec2>], mut edges: impl Iterator<Item = Line>) -> bool {
    edges.any(|edge| {
        polys.iter().any(|pl| {
            pl.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| cadcraft_geom::line_line(&edge, &Line::new(*a, *b)).is_some()))
        })
    })
}

fn polylines_cross(
    polys: &[Vec<Vec2>],
    edges: impl Iterator<Item = Line> + Clone,
    edge_count: usize,
    work: &crate::image_lock::ProbeWork,
) -> Option<bool> {
    for pl in polys {
        for segment in pl.windows(2) {
            if !probe_affords(work, edge_count) {
                return None;
            }
            let (Some(a), Some(b)) = (segment.first(), segment.get(1)) else { continue };
            if edges.clone().any(|edge| cadcraft_geom::line_line(&edge, &Line::new(*a, *b)).is_some()) {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// Whether a locked picture's painted boundary shares length with a fence segment, charged to
/// the probe's shared allowance before each segment it tests. `None` when the allowance refuses
/// the rest, so a refused test cannot report a hit.
fn leaf_edges_overlap(hits: &[crate::image_lock::LeafHit], edges: &[Line], work: &crate::image_lock::ProbeWork) -> Option<bool> {
    for hit in hits {
        for pl in &hit.edges {
            for segment in pl.windows(2) {
                if !probe_affords(work, edges.len()) {
                    return None;
                }
                let (Some(a), Some(b)) = (segment.first(), segment.get(1)) else { continue };
                let seg = Line::new(*a, *b);
                if edges.iter().any(|edge| segments_share_length(edge, &seg)) {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

/// The window polygon and its edges, prepared once for every candidate.
struct PolygonProbe<'p> {
    poly: &'p [Vec2],
    edges: &'p [Line],
    bounds: Bounds2,
    convex: ConvexWindow,
    tol: f64,
    crossing: bool,
}

/// The window or crossing polygon test for an object the view draws a locked picture through
/// ([`gate`]).
fn locked_in_polygon(
    d: &Drawing,
    e: &Entity,
    known: Option<Bounds2>,
    probe: &PolygonProbe<'_>,
    view: PickView<'_>,
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    work: &crate::image_lock::ProbeWork,
) -> bool {
    let PolygonProbe { poly, edges, bounds: pb, convex, tol, crossing } = *probe;
    let infinite = is_infinite(e);
    let eb = bounds_of_with_facts(d, e, known, view, facts, work);
    let container = crate::image_lock::is_image_container(e);
    // A conservative candidate box can reject a disjoint query, but cannot disprove a whole
    // displayed enclosure once protected image content withdraws that box. The complete
    // geometry/text proof below then decides it, just as the rectangular window does.
    if !infinite && !eb.intersects(&pb) {
        return false;
    }
    // the whole-window proof on a container whose own box is withdrawn is the renderer's
    // own display list, text included, so a concave window may enclose a large block that holds
    // a locked picture. When the picture walk stops at a limit, the picture rectangles it could
    // not finish stand in as the sound superset. A list the renderer truncated proves nothing
    // and selects nothing here .
    if !crossing && container && !infinite {
        let mut proof = PolygonProof::new_with(poly, convex);
        match drawn_window_proof(d, e, tol, view, facts, &mut proof, work) {
            DrawnProof::Refused => return false,
            DrawnProof::Drawn(enclosed) => return enclosed,
            DrawnProof::NotApplicable => {}
        }
    }
    let (polys, edges_complete) = hit_polylines_scan(d, e, tol, view, facts, work);
    // A block reference's displayed text is part of what a drafter sees: a window polygon must
    // hold all of it — a concave window may not ignore a label that pokes out of it, because
    // the reference's own bounds are no proof there. A crossing polygon keeps the drawing's
    // own strokes and adds no value box.
    let attrs = if crossing {
        cadcraft_render::AttributeBoxScan { boxes: Vec::new(), complete: true, work: 0 }
    } else {
        content_scan(d, e, view, facts, work)
    };
    let Some(crosses) = polylines_cross(&polys, edges.iter().copied(), edges.len(), work) else { return false };
    if !probe_affords(work, edges.len().saturating_mul(attrs.boxes.len())) {
        return false;
    }
    let crosses = crosses || edges.iter().any(|f| attrs.boxes.iter().any(|t| t.hits_segment(f.a, f.b)));
    if !crosses && !probe_affords(work, polys.iter().fold(0usize, |n, pl| n.saturating_add(pl.len())).saturating_mul(poly.len())) {
        return false;
    }
    let mut pts = polys.iter().flatten();
    if crossing {
        crosses
            || pts.any(|p| point_in_polygon(poly, *p))
            || (matches!(e.kind, EntityKind::Insert(_)) && locked_fill_hits_polygon(d, e, probe, view, work))
    } else {
        // A window polygon encloses the reference only when every displayed part of it is
        // inside: its visible geometry and its eligible text. A scan a limit stopped early is
        // not proof, so it refuses rather than letting a partial list stand for the whole
        // reference — of its text, and of its image edges: a leaf the walk's edge budget left
        // out can sit outside the window like any other displayed part. The window is prepared
        // once for all those boxes, so their proofs share one work allowance instead of each
        // spending a fresh one.
        // Visible text alone still counts when clipping leaves no stroke polylines.
        !crosses
            && (!polys.is_empty() || !attrs.boxes.is_empty())
            && edges_complete
            && pts.all(|p| point_in_polygon(poly, *p))
            && attrs.complete
            && cadcraft_render::WindowProof::new(poly).is_some_and(|mut proof| attrs.boxes.iter().all(|t| proof.encloses(t)))
    }
}

/// Window polygon selection (entities entirely inside `poly`) or crossing polygon selection
/// (inside or crossing its edges). The polygon closes back to its first point.
pub fn select_polygon(d: &Drawing, space: &Space, poly: &[Vec2], crossing: bool) -> Vec<Handle> {
    select_polygon_in(d, space, &[], poly, crossing)
}

/// [`select_polygon`] through a layout viewport that freezes the layers in `frozen`
/// ([`select_window_in`]).
pub fn select_polygon_in<'a>(d: &'a Drawing, space: &Space, view: impl Into<PickView<'a>>, poly: &[Vec2], crossing: bool) -> Vec<Handle> {
    let view = view.into();
    let (Some(first), true) = (poly.first(), poly.len() >= 3) else { return Vec::new() };
    let ix = spatial::index(d, space);
    let pb = Bounds2::from_points(poly.iter().copied());
    let tol = (pb.width() + pb.height()).max(1e-9) / 2000.0;
    let facts = crate::image_lock::facts(d);
    let q = CandidateQuery { d, space, ix: &ix, query: &pb, infinite: crossing, rev: false, view };
    // One exact allowance serves every candidate of this polygon.
    let work = std::rc::Rc::new(crate::image_lock::ProbeWork::new());
    let Some(cands) = candidates_with_work(q, &facts, &work) else { return Vec::new() };
    // Prove the window simple and strictly convex once, for every candidate that may use it.
    let convex = window_convex(poly);
    let edges: Vec<Line> =
        poly.windows(2).filter_map(|w| Some(Line::new(*w.first()?, *w.get(1)?))).chain(poly.last().map(|l| Line::new(*l, *first))).collect();
    let _cache = hit_geom_cache::scope(d, view.frozen);
    let mut boxes = ViewportBounds::new(view.frozen);
    let mut out = Vec::new();
    for (e, known) in cands {
        let infinite = is_infinite(e);
        if !selectable(d, space, e, view) || (infinite && !crossing) {
            continue;
        }
        if gate(d, e, view, &facts, &work) {
            let probe = PolygonProbe { poly, edges: &edges, bounds: pb, convex, tol, crossing };
            if locked_in_polygon(d, e, known, &probe, view, &facts, &work) {
                out.push(e.handle);
            }
            continue;
        }
        let Some((resolved, ann)) = selection_geometry(d, e, view) else { continue };
        let e = resolved.as_ref();
        let known = if ann { None } else { known };
        let eb = if crossing { touch_box_in(d, e, known, &mut boxes) } else { bounds_in(d, e, known, &mut boxes) };
        let boxed = infinite || if crossing { eb.intersects(&pb) } else { pb.contains_box(&eb) };
        let test = |polys: &[Vec<Vec2>]| {
            let crosses = polys.iter().any(|pl| {
                pl.windows(2).any(|w| {
                    w.first().zip(w.get(1)).is_some_and(|(p, q)| edges.iter().any(|f| cadcraft_geom::line_line(f, &Line::new(*p, *q)).is_some()))
                })
            });
            let mut pts = polys.iter().flatten();
            if crossing {
                crosses || pts.any(|p| point_in_polygon(poly, *p))
            } else {
                !crosses && !polys.is_empty() && pts.all(|p| point_in_polygon(poly, *p))
            }
        };
        let mut hit = boxed
            && (test(&selection_polylines(d, e, &mut boxes, tol))
                || (crossing && eb.contains_box(&pb) && wholly_inside(d, e, &mut boxes, tol, poly)));
        // A window polygon also holds a text whose box it doesn't hold when it holds what the text
        // draws ([`drawn_text`], #3731).
        if !hit && !crossing && eb.intersects(&pb) {
            hit = drawn_text(d, e).is_some_and(|strokes| test(&strokes));
        }
        if hit {
            out.push(e.handle);
        }
    }
    out
}

/// The visible objects in `space` of the group called `name` (any case), or `None` when the
/// drawing has no such group.
pub fn select_group(d: &Drawing, space: &Space, name: &str) -> Option<Vec<Handle>> {
    select_group_in(d, space, &[], name)
}

/// [`select_group`] through a viewport: the group's objects on the layers it freezes are left
/// out.
pub fn select_group_in<'a>(d: &Drawing, space: &Space, view: impl Into<PickView<'a>>, name: &str) -> Option<Vec<Handle>> {
    let view = view.into();
    let g = d.groups.iter().find(|g| g.name.eq_ignore_ascii_case(name.trim()))?;
    let store = d.space(space)?;
    Some(g.members.iter().copied().filter(|h| store.get(*h).is_some_and(|e| selectable(d, space, e, view))).collect())
}

/// A selection mode typed at "Select objects", collecting its points before it selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectKind {
    /// `W`: objects entirely inside two corners, whichever order they come in.
    Window,
    /// `C`: objects inside or crossing two corners, whichever order they come in.
    Crossing,
    /// `F`: objects crossed by a series of points; Enter ends it.
    Fence,
    /// `WP`: objects entirely inside a polygon; Enter closes it.
    WPolygon,
    /// `CP`: objects inside or crossing a polygon; Enter closes it.
    CPolygon,
    /// `BOX`: two corners; left to right is a window, right to left a crossing.
    Box,
    /// `G`: the objects of a group, by name.
    Group,
}

/// Most points a fence or polygon collects (typed input is hostile).
pub(crate) const MAX_MODE_POINTS: usize = 10_000;

/// A typed selection mode in progress and the points given so far.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectMode {
    pub kind: SelectKind,
    pub pts: Vec<Vec2>,
}

impl SelectMode {
    /// The mode named by text typed at "Select objects" (`W`, `Window`, `C`, `F`, `WP`, `CP`…).
    pub fn from_keyword(text: &str) -> Option<Self> {
        let kind = match text.trim().to_ascii_lowercase().as_str() {
            "w" | "window" => SelectKind::Window,
            "c" | "crossing" => SelectKind::Crossing,
            "f" | "fence" => SelectKind::Fence,
            "wp" | "wpolygon" => SelectKind::WPolygon,
            "cp" | "cpolygon" => SelectKind::CPolygon,
            "box" => SelectKind::Box,
            "g" | "group" => SelectKind::Group,
            _ => return None,
        };
        Some(SelectMode { kind, pts: Vec::new() })
    }
    fn is_box(&self) -> bool {
        matches!(self.kind, SelectKind::Window | SelectKind::Crossing | SelectKind::Box)
    }
    /// The prompt shown while the mode collects points.
    pub fn prompt(&self) -> Prompt {
        let last = self.pts.last().copied();
        let (first, next) = match self.kind {
            SelectKind::Group => return Prompt::new("Enter group name", Accept::TEXT),
            SelectKind::Window | SelectKind::Crossing | SelectKind::Box => ("Specify first corner", "Specify opposite corner"),
            SelectKind::Fence => ("Specify first fence point", "Specify next fence point"),
            SelectKind::WPolygon | SelectKind::CPolygon => ("Specify first polygon point", "Specify endpoint of line"),
        };
        match last {
            None => Prompt::new(first, Accept::POINT),
            Some(p) if self.is_box() => Prompt::new(next, Accept::POINT).corner(p),
            Some(p) => Prompt::new(next, Accept::POINT).kw(&["Undo"]).base(p),
        }
    }
    /// Add a point. Returns whether the mode is complete (the second corner of W/C).
    pub fn push(&mut self, p: Vec2) -> bool {
        if p.is_finite() && self.pts.len() < MAX_MODE_POINTS {
            self.pts.push(p);
        }
        self.is_box() && self.pts.len() >= 2
    }
    /// The objects the mode selects, or `None` while it has too few points.
    pub fn select(&self, d: &Drawing, space: &Space) -> Option<Vec<Handle>> {
        self.select_in(d, space, &[])
    }
    /// [`SelectMode::select`] through a viewport, in the view the drafter sees it in
    /// ([`PickView`]).
    pub fn select_in<'a>(&self, d: &Drawing, space: &Space, view: impl Into<PickView<'a>>) -> Option<Vec<Handle>> {
        let view = view.into();
        match (self.kind, self.pts.as_slice()) {
            (SelectKind::Window | SelectKind::Crossing, [a, b, ..]) => {
                Some(select_window_in(d, space, view, Bounds2::new(*a, *b), self.kind == SelectKind::Crossing))
            }
            (SelectKind::Box, [a, b, ..]) => Some(select_window_in(d, space, view, Bounds2::new(*a, *b), b.x < a.x)),
            (SelectKind::Fence, pts) if pts.len() >= 2 => Some(select_fence_in(d, space, view, pts)),
            (SelectKind::WPolygon | SelectKind::CPolygon, pts) if pts.len() >= 3 => {
                Some(select_polygon_in(d, space, view, pts, self.kind == SelectKind::CPolygon))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, Hatch, HatchLoop, Image, Raster, RayLine};
    use cadcraft_geom::Vec3;

    #[test]
    fn direct_locked_image_uses_only_the_clip_work_the_probe_paid_for() {
        let mut d = Drawing::new_metric();
        let image = Image {
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            clipping: true,
            clip: vec![Vec2::new(0.5, 0.5), Vec2::new(3.5, 2.5)],
            ..Default::default()
        };
        let expected = crate::image_lock::visible_edge_polylines(&image);
        assert!(!expected.0.is_empty() && expected.1);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        let h = d.add(&Space::Model, common, EntityKind::Image(image)).unwrap();
        let image = d.entity(h).unwrap();
        let facts = crate::image_lock::facts(&d);
        let view = PickView::drawing();

        let spent = crate::image_lock::ProbeWork::default();
        assert!(gate(&d, image, view, &facts, &spent), "an incomplete gate keeps the lock active");
        let charged = crate::image_lock::clip_work_charged();
        let result = hit_polylines_scan(&d, image, 0.01, view, &facts, &spent);
        assert_eq!(crate::image_lock::clip_work_charged(), charged, "the hit test must not start a fresh clip");
        assert!(result.0.is_empty() && !result.1);

        let funded = crate::image_lock::ProbeWork::new();
        let initial = funded.remaining();
        let charged = crate::image_lock::clip_work_charged();
        assert!(gate(&d, image, view, &facts, &funded));
        assert!(funded.remaining() < initial, "the gate pays for the walk");
        let paid = crate::image_lock::clip_work_charged();
        assert!(paid > charged, "the funded walk really clipped the image");
        funded.with_remaining(|left| *left = 0);
        assert_eq!(hit_polylines_scan(&d, image, 0.01, view, &facts, &funded), expected);
        assert_eq!(crate::image_lock::clip_work_charged(), paid, "paid edges remain usable when the allowance runs out");
    }

    /// A block holding a locked picture (so the exact gate opens) and one line or one SOLID
    /// outside the reference's XCLIP. The clip removes that geometry; with `clipped` false the
    /// same reference draws it, which is the target control.
    fn refused_clip_fixture(clipped: bool, solid: bool) -> (Drawing, Handle) {
        let mut d = Drawing::new_metric();
        d.header.set_i64("XCLIPFRAME", 0);
        d.header.set_i64("IMAGEFRAME", 0);
        let mut blk = cadcraft_doc::Block::new("REFUSED_CLIP");
        let mut common = Common::default();
        common.set_image_position_locked(true);
        blk.entities.push(Entity {
            handle: Handle(0x1),
            common,
            kind: EntityKind::Image(Image {
                insert: Vec3::new(20.0, 20.0, 0.0),
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(2.0, 2.0),
                ..Default::default()
            }),
        });
        blk.entities.push(Entity::new(
            Handle(0x2),
            if solid {
                EntityKind::Solid(cadcraft_doc::Solid {
                    corners: [Vec3::new(-5.0, -5.0, 0.0), Vec3::new(-4.0, -5.0, 0.0), Vec3::new(-4.0, -4.0, 0.0), Vec3::new(-5.0, -4.0, 0.0)],
                })
            } else {
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-5.0, -5.0, 0.0), b: Vec3::new(-4.0, -4.0, 0.0) })
            },
        ));
        d.blocks.insert("REFUSED_CLIP".into(), std::sync::Arc::new(blk));
        let clip = clipped.then(|| cadcraft_doc::ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)]));
        let ins = cadcraft_doc::Insert { block: "REFUSED_CLIP".into(), clip, ..cadcraft_doc::Insert::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        (d, h)
    }

    /// A refused XCLIP region must not draw the copy unclipped: the line the clip hides gains no
    /// target on the whole-window or whole-polygon proof, on the crossing scan, or through the
    /// shared point/fence hit path. A full-allowance control confirms the clip really hides it.
    #[test]
    fn a_refused_xclip_region_keeps_a_hidden_line_out_of_every_exact_route() {
        let (d, h) = refused_clip_fixture(true, false);
        let (open, ho) = refused_clip_fixture(false, false);
        let e = d.entity(h).unwrap();
        let view = PickView::drawing();
        let facts = crate::image_lock::facts(&d);
        let tol = 0.01;
        // A crossing box across the middle of the hidden line, and a window around the line.
        let bx = Bounds2::new(Vec2::new(-4.6, -4.6), Vec2::new(-4.3, -4.3));
        let around = Bounds2::new(Vec2::new(-6.0, -6.0), Vec2::new(-3.0, -3.0));

        // The full-allowance control: the exact build clips the line away, so the window proof
        // finds nothing it draws and the crossing scan has no outline.
        let full = crate::image_lock::ProbeWork::new();
        let mut window = RectWindow(&around);
        assert!(matches!(drawn_window_proof(&d, e, tol, view, &facts, &mut window, &full), DrawnProof::Drawn(false)));
        let (polys, complete) = hit_polylines_scan(&d, e, tol, view, &facts, &full);
        assert!(complete && polys.is_empty(), "the clip hides the line ({} outlines)", polys.len());

        // Enough work to visit the reference and reach its XCLIP region, but not to build it: the
        // build is truncated, the balance is spent, and no geometry is returned.
        let refused = crate::image_lock::ProbeWork::new();
        refused.with_remaining(|left| *left = 200);
        let mut window = RectWindow(&around);
        assert!(matches!(drawn_window_proof(&d, e, tol, view, &facts, &mut window, &refused), DrawnProof::Refused));
        assert_eq!(refused.remaining(), 0, "the refused region spent the allowance");
        let poly = [Vec2::new(-6.0, -6.0), Vec2::new(-3.0, -6.0), Vec2::new(-3.0, -3.0), Vec2::new(-6.0, -3.0)];
        let mut proof = PolygonProof::new(&poly);
        assert!(matches!(drawn_window_proof(&d, e, tol, view, &facts, &mut proof, &refused), DrawnProof::Refused));
        let (polys, complete) = hit_polylines_scan(&d, e, tol, view, &facts, &refused);
        assert!(polys.is_empty() && !complete, "a refused copy leaves no unclipped line");
        assert!(hit_polylines_with(&d, e, tol, view, &facts, &refused).is_empty(), "the shared point and fence hit path refuses too");
        assert!(!locked_fill_hits_box(&d, e, &bx, tol, view, &refused), "a refused copy is no fill target");

        // The line is a real target when no clip hides it: a point on it selects its reference,
        // so the refusal above cannot have passed by an absent fixture.
        assert_eq!(pick(&open, &Space::Model, Vec2::new(-4.5, -4.5), 0.05), Some(ho), "the unclipped control selects");
    }

    /// A stored dimension block's label fallback spends the same probe allowance as its geometry
    /// scan. With the allowance spent, the label cannot be laid out and read for free; with a
    /// funded probe the interior label hit is unchanged.
    #[test]
    fn a_spent_probe_cannot_scan_a_stored_dimension_label_for_free() {
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("BIG_LABEL");
        let mut locked = Common::default();
        locked.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(0x51),
            common: locked,
            kind: EntityKind::Image(Image {
                insert: Vec3::new(20.0, 0.0, 0.0),
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        let mtext = cadcraft_doc::MText {
            insert: Vec3::new(0.0, 0.0, 0.0),
            height: 4.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "MMMM".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        block.entities.push(Entity { handle: Handle(0x52), common: Common::default(), kind: EntityKind::MText(mtext.clone()) });
        d.blocks.insert("BIG_LABEL".into(), std::sync::Arc::new(block));
        let dm = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Aligned,
            defpt: Vec3::new(8.0, 6.0, 0.0),
            text_mid: Vec3::new(4.0, 6.0, 0.0),
            p13: Vec3::ZERO,
            p14: Vec3::new(8.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 8.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: Some("BIG_LABEL".into()),
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
            insertion_point: Vec3::ZERO,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
        let strokes = cadcraft_render::layout_mtext_entity(&d, &mtext).strokes;
        let label = Bounds2::from_points(strokes.iter().flatten().copied());
        assert!(!label.is_empty(), "the fixture label draws ink");
        let p = label.center();
        let e = d.entity(h).unwrap();
        let view = PickView::drawing();
        let facts = crate::image_lock::facts(&d);
        let spent = crate::image_lock::ProbeWork::new();
        spent.with_remaining(|left| *left = 0);
        assert!(locked_distance(&d, e, p, 0.01, view, &facts, &spent) > 0.01, "a spent probe must not hit a label whose layout it cannot pay for");
        let funded = crate::image_lock::ProbeWork::new();
        assert_eq!(locked_distance(&d, e, p, 0.01, view, &facts, &funded), 0.0, "a funded probe keeps the label interior hit");
    }

    /// The dimension label fallback copies the drawing's text style to lay out a block label;
    /// its style lookup and copy must be paid from the probe allowance before any layout runs.
    #[test]
    fn a_dimension_label_style_copy_is_charged_before_layout() {
        let mut d = Drawing::new_metric();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "HEAVY".into(), big_font: "X".repeat(65_536), ..Default::default() });
        let mut block = cadcraft_doc::Block::new("HEAVY_LABEL");
        let mut locked = Common::default();
        locked.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(0x61),
            common: locked,
            kind: EntityKind::Image(Image {
                insert: Vec3::new(20.0, 0.0, 0.0),
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        let mtext = cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 4.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "HEAVY".into(),
            contents: "MMMM".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        block.entities.push(Entity { handle: Handle(0x62), common: Common::default(), kind: EntityKind::MText(mtext.clone()) });
        d.blocks.insert("HEAVY_LABEL".into(), std::sync::Arc::new(block));
        let dm = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Aligned,
            defpt: Vec3::new(8.0, 6.0, 0.0),
            text_mid: Vec3::new(4.0, 6.0, 0.0),
            p13: Vec3::ZERO,
            p14: Vec3::new(8.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 8.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: Some("HEAVY_LABEL".into()),
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
            insertion_point: Vec3::ZERO,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
        let strokes = cadcraft_render::layout_mtext_entity(&d, &mtext).strokes;
        let label = Bounds2::from_points(strokes.iter().flatten().copied());
        let p = label.center();
        let e = d.entity(h).unwrap();
        let view = PickView::drawing();
        let facts = crate::image_lock::facts(&d);
        let tight = crate::image_lock::ProbeWork::new();
        tight.with_remaining(|left| *left = 8_192);
        assert!(locked_distance(&d, e, p, 0.01, view, &facts, &tight) > 0.01, "a style lookup past the allowance is refused before layout");
        let funded = crate::image_lock::ProbeWork::new();
        assert_eq!(locked_distance(&d, e, p, 0.01, view, &facts, &funded), 0.0, "a funded probe keeps the label hit");
    }

    /// The same style charge guards the block-reference attribute/text fallback.
    #[test]
    fn a_locked_insert_text_style_copy_is_charged_before_layout() {
        let mut d = Drawing::new_metric();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "HEAVY".into(), big_font: "X".repeat(65_536), ..Default::default() });
        let mut block = cadcraft_doc::Block::new("TEXT_ONLY");
        let mtext = cadcraft_doc::MText {
            insert: Vec3::ZERO,
            height: 4.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "HEAVY".into(),
            contents: "MMMM".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        block.entities.push(Entity { handle: Handle(0x71), common: Common::default(), kind: EntityKind::MText(mtext.clone()) });
        d.blocks.insert("TEXT_ONLY".into(), std::sync::Arc::new(block));
        let ins = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TEXT_ONLY".into(), ..Default::default() }))
            .unwrap();
        let strokes = cadcraft_render::layout_mtext_entity(&d, &mtext).strokes;
        let label = Bounds2::from_points(strokes.iter().flatten().copied());
        let p = label.center();
        let e = d.entity(ins).unwrap();
        let work = crate::image_lock::ProbeWork::new();
        work.with_remaining(|left| *left = 8_192);
        assert!(!locked_insert_text_contains(&d, e, PickView::drawing(), p, &work), "a style lookup past the allowance is refused before layout");
        let funded = crate::image_lock::ProbeWork::new();
        assert!(locked_insert_text_contains(&d, e, PickView::drawing(), p, &funded), "a funded probe keeps the block text target");
    }

    #[test]
    fn a_crossing_polygon_inside_a_fill_still_selects_the_block_with_a_locked_image() {
        let (mut d, h) = refused_clip_fixture(false, true);
        let block = std::sync::Arc::make_mut(d.blocks.get_mut("REFUSED_CLIP").unwrap());
        block.entities.modify(Handle(0x2), |ent| {
            let EntityKind::Solid(solid) = &mut ent.kind else { return };
            solid.corners.swap(2, 3);
        });
        let poly = Bounds2::new(Vec2::new(-4.8, -4.9), Vec2::new(-4.6, -4.8)).corners();
        let picture = Bounds2::new(Vec2::new(20.4, 20.4), Vec2::new(20.6, 20.6)).corners();
        assert_eq!(select_polygon(&d, &Space::Model, &poly, true), vec![h]);
        assert!(select_polygon(&d, &Space::Model, &picture, true).is_empty(), "locked pixels supply no fill target");
    }

    /// A crossing box inside a SOLID that the XCLIP hides is no fill target once the region is
    /// refused, while the unclipped reference's SOLID is a real fill target through the ordinary
    /// route. The clipped reference's full allowance also finds no fill there.
    #[test]
    fn a_refused_xclip_region_leaves_no_fill_target() {
        let (d, h) = refused_clip_fixture(true, true);
        let (open, ho) = refused_clip_fixture(false, true);
        let e = d.entity(h).unwrap();
        let oe = open.entity(ho).unwrap();
        let view = PickView::drawing();
        let tol = 0.01;
        let bx = Bounds2::new(Vec2::new(-4.9, -4.9), Vec2::new(-4.1, -4.1));
        assert!(insert_fill_hits_box(&open, oe, &bx, tol, &[]), "the unclipped SOLID is a fill target");
        let full = crate::image_lock::ProbeWork::new();
        assert!(!locked_fill_hits_box(&d, e, &bx, tol, view, &full), "the clip removes the fill");
        let refused = crate::image_lock::ProbeWork::new();
        refused.with_remaining(|left| *left = 200);
        assert!(!locked_fill_hits_box(&d, e, &bx, tol, view, &refused), "a truncated build is no fill target");
        assert_eq!(refused.remaining(), 0);
    }

    #[test]
    fn a_stopped_reference_build_supplies_no_hit_from_its_prefix() {
        let (mut d, h) = refused_clip_fixture(false, false);
        let block = std::sync::Arc::make_mut(d.blocks.get_mut("REFUSED_CLIP").unwrap());
        block.entities.push(Entity::new(
            Handle(0x950003),
            EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-4.0, -3.0, 0.0), b: Vec3::new(-5.0, -3.0, 0.0) }),
        ));
        let e = d.entity(h).unwrap();
        let opts = cadcraft_render::Options { skip_locked_images: true, linetypes: false, ..Default::default() };
        let full = crate::image_lock::MAX_EXACT_PROBE_WORK;
        let mut remaining = full;
        let whole = cadcraft_render::build_entities_in_viewport_within(&d, std::iter::once(e.as_ref()), &opts, &[], &mut remaining);
        assert!(!whole.truncated && whole.prims.len() >= 2, "the funded reference draws both lines");
        let allowance = full - remaining - 1;
        let mut remaining = allowance;
        let list = cadcraft_render::build_entities_in_viewport_within(&d, std::iter::once(e.as_ref()), &opts, &[], &mut remaining);
        assert!(list.truncated && !list.prims.is_empty(), "the renderer really emitted a prefix before stopping");
        let work = crate::image_lock::ProbeWork::new();
        work.with_remaining(|left| *left = allowance);
        let (hits, complete) = hit_polylines_scan(&d, e, 0.01, PickView::drawing(), &crate::image_lock::facts(&d), &work);
        assert!(hits.is_empty() && !complete, "a stopped display list supplies no hit geometry");
    }

    fn fence_hits(kind: EntityKind, fence: [(f64, f64); 2]) -> usize {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), kind).unwrap();
        let f = [Vec2::new(fence[0].0, fence[0].1), Vec2::new(fence[1].0, fence[1].1)];
        select_fence(&d, &Space::Model, &f).len()
    }

    /// A fence selects an object whose drawn straight segment shares a positive length with
    /// one of its segments, whichever way either runs.
    fn line(a: (f64, f64), b: (f64, f64)) -> EntityKind {
        EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })
    }

    /// A block `name` of `parts`, with handles 10, 11, ….
    fn block_of(name: &str, parts: Vec<EntityKind>) -> cadcraft_doc::Block {
        let mut block = cadcraft_doc::Block::new(name);
        for (i, kind) in parts.into_iter().enumerate() {
            block.entities.push(Entity::new(Handle(10 + u64::try_from(i).unwrap_or(0)), kind));
        }
        block
    }

    /// A reference to block `name` at `at`, uniformly scaled and turned by `rotation`.
    fn insert_of(name: &str, at: (f64, f64), scale: f64, rotation: f64) -> cadcraft_doc::Insert {
        cadcraft_doc::Insert {
            block: name.into(),
            insert: Vec3::new(at.0, at.1, 0.0),
            scale: Vec3::new(scale, scale, 1.0),
            rotation,
            ..Default::default()
        }
    }

    /// How many objects a fence from `a` to `b` takes in `d`, with `frozen` layers left out as a
    /// viewport leaves them out.
    fn fence_hits_in(d: &Drawing, fence: [(f64, f64); 2], frozen: &[&str]) -> usize {
        let f = [Vec2::new(fence[0].0, fence[0].1), Vec2::new(fence[1].0, fence[1].1)];
        let frozen: Vec<String> = frozen.iter().map(|name| (*name).to_string()).collect();
        select_fence_in(d, &Space::Model, &frozen, &f).len()
    }

    /// How many objects a fence from `a` to `b` takes of `block` inserted as `insert`.
    fn block_fence_hits(block: &cadcraft_doc::Block, insert: &cadcraft_doc::Insert, fence: [(f64, f64); 2], frozen: &[&str]) -> usize {
        let mut d = Drawing::new_metric();
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block.clone()));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert.clone())).unwrap();
        fence_hits_in(&d, fence, frozen)
    }

    #[test]
    fn fence_selects_a_line_it_runs_along() {
        let along = line((2.0, 0.0), (8.0, 0.0));
        assert_eq!(fence_hits(along.clone(), [(0.0, 0.0), (10.0, 0.0)]), 1, "same direction");
        assert_eq!(fence_hits(along.clone(), [(10.0, 0.0), (0.0, 0.0)]), 1, "fence reversed");
        assert_eq!(fence_hits(line((8.0, 0.0), (2.0, 0.0)), [(0.0, 0.0), (10.0, 0.0)]), 1, "line reversed");
        assert_eq!(fence_hits(along.clone(), [(0.0, 1e-6), (10.0, 1e-6)]), 0, "a nearby parallel miss");
        assert_eq!(fence_hits(along.clone(), [(5.0, 0.0), (5.0, 0.0)]), 0, "a zero-length probe");
        assert_eq!(fence_hits(along.clone(), [(8.0, 0.0), (12.0, 0.0)]), 0, "only an endpoint in common");
        assert_eq!(fence_hits(along.clone(), [(2.0, 0.0), (5.0, 0.0)]), 1, "both start at the same point");
        assert_eq!(fence_hits(along, [(2.0, 0.0), (8.0, 0.0)]), 1, "both endpoints match");
        let tiny = line((1e6 + 2.0, 0.0), (1e6 + 2.000001, 0.0));
        assert_eq!(fence_hits(tiny, [(0.0, 0.0), (1e6 + 10.0, 0.0)]), 1, "a short overlap on a long fence");
        let translated = line((1e12 + 2.0, 0.001), (1e12 + 8.0, 0.001));
        assert_eq!(fence_hits(translated, [(1e12, 0.0), (1e12 + 10.0, 0.0)]), 0, "a translated parallel miss");
        let long = line((0.0, 0.0), (1.0, 0.0));
        assert_eq!(fence_hits(long, [(0.5, 0.0), (0.5000000001, 0.0)]), 1, "a very short fence inside a line");
    }

    /// A block's arc is a curve, whatever one chord its tessellation at a fence's tolerance
    /// becomes: a fence along that chord does not run along a straight edge of the block.
    #[test]
    fn a_fence_along_a_blocks_arc_chord_does_not_select_it() {
        // Radius 1, from 0 to 0.001 rad: one chord at the tolerance a fence this size has.
        let arc = EntityKind::Arc(cadcraft_doc::Arc { center: Vec3::ZERO, radius: 1.0, start: 0.0, end: 0.001 });
        let block = block_of("arc", vec![arc]);
        let insert = insert_of("arc", (0.0, 0.0), 1.0, 0.0);
        let (x, y) = (0.001f64.cos(), 0.001f64.sin());
        assert_eq!(block_fence_hits(&block, &insert, [(1.0, 0.0), (x, y)], &[]), 0, "along the arc's chord");
        assert_eq!(block_fence_hits(&block, &insert, [(2.0, 0.0005), (0.5, 0.0005)], &[]), 1, "across the arc");
    }

    /// The lock's fence overlap follows only its painted image edges and straight drawn pieces:
    /// an arc chord is never an overlap target merely because the container now has a locked
    /// picture.
    #[test]
    fn a_locked_image_does_not_make_a_block_arc_chord_a_fence_target() {
        let arc = EntityKind::Arc(cadcraft_doc::Arc { center: Vec3::ZERO, radius: 1.0, start: 0.0, end: 0.001 });
        let mut block = block_of("arc_with_picture", vec![arc]);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(20),
            common,
            kind: EntityKind::Image(Image {
                insert: Vec3::new(20.0, 0.0, 0.0),
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        let insert = insert_of("arc_with_picture", (0.0, 0.0), 1.0, 0.0);
        let (x, y) = (0.001f64.cos(), 0.001f64.sin());
        assert_eq!(block_fence_hits(&block, &insert, [(1.0, 0.0), (x, y)], &[]), 0, "the arc chord is not a locked-image straight overlap");
        assert_eq!(block_fence_hits(&block, &insert, [(2.0, 0.0005), (0.5, 0.0005)], &[]), 1, "a crossing fence still takes the block");
    }

    #[test]
    fn a_refused_probe_does_not_start_a_straight_fence_overlap() {
        let mut block = block_of("straight_with_picture", vec![line((0.0, 0.0), (10.0, 0.0))]);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(30),
            common,
            kind: EntityKind::Image(Image {
                insert: Vec3::new(20.0, 0.0, 0.0),
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        let mut d = Drawing::new_metric();
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert_of("straight_with_picture", (0.0, 0.0), 1.0, 0.0))).unwrap();
        let e = d.entity(h).unwrap();
        let fence = [Line::new(Vec2::ZERO, Vec2::new(10.0, 0.0))];
        let view = PickView::drawing();
        let spent = crate::image_lock::ProbeWork::new();
        spent.with_remaining(|left| *left = 0);
        assert!(
            !has_straight_overlap(&d, e, 0.01, view, &fence, true, Some(&spent)),
            "a refused probe must not start an unrestricted straight overlap build"
        );
        let funded = crate::image_lock::ProbeWork::new();
        assert!(has_straight_overlap(&d, e, 0.01, view, &fence, true, Some(&funded)), "the funded straight edge remains an overlap target");
    }

    /// An arc length dimension draws its arc as a run of chords: a fence along the chord does not
    /// run along a straight piece of it.
    #[test]
    fn a_fence_along_a_dimensions_arc_chord_does_not_select_it() {
        let mut d = Drawing::new_metric();
        let dim = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::ArcLength,
            defpt: Vec3::new(100.0, 0.0, 0.0),
            text_mid: Vec3::new(150.0, 150.0, 0.0),
            p13: Vec3::new(100.0, 0.0, 0.0),
            p14: Vec3::new(0.0, 100.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 0.0,
            text_rotation: 0.0,
            user_text_pos: true,
            block: None,
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        // Take one part of a middle chord, clear of the arrowheads and the pick box's sides.
        let geom = cadcraft_render::dimension_in(&d, &dim);
        let arc = &geom.lines[0];
        let mid = arc.len() / 2;
        let (a, b) = (arc[mid - 1], arc[mid]);
        let fence = [a + (b - a) * 0.25, a + (b - a) * 0.75];
        d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
        assert!(select_fence_crossings_in(&d, &Space::Model, &[], &fence).is_empty(), "fixture has no crossings");
        assert!(select_fence(&d, &Space::Model, &fence).is_empty(), "along the arc's chord");
    }

    /// A block's closed polyline draws its sides straight: a fence along one runs along it,
    /// though the renderer draws the closed polyline as one run of five points.
    #[test]
    fn a_fence_along_a_blocks_polyline_side_selects_it() {
        let at = |x, y| cadcraft_geom::PolyVertex::new(Vec2::new(x, y));
        let rectangle = cadcraft_doc::LwPolyline {
            vertices: vec![at(0.0, 0.0), at(10.0, 0.0), at(10.0, 5.0), at(0.0, 5.0)],
            closed: true,
            const_width: 0.0,
            elevation: 0.0,
            plinegen: false,
        };
        let block = block_of("rectangle", vec![EntityKind::LwPolyline(rectangle)]);
        // At (30, 40), a quarter turn and scaled 2: the side from (0,0) to (10,0) runs from
        // (30,40) to (30,60).
        let insert = insert_of("rectangle", (30.0, 40.0), 2.0, std::f64::consts::FRAC_PI_2);
        assert_eq!(block_fence_hits(&block, &insert, [(30.0, 45.0), (30.0, 55.0)], &[]), 1, "along the drawn side");
        assert_eq!(block_fence_hits(&block, &insert, [(29.0, 45.0), (29.0, 55.0)], &[]), 0, "beside it");
    }

    #[test]
    fn a_fence_along_a_blocks_ray_or_xline_selects_only_the_drawn_part() {
        let axis = RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0) };
        for (entity, behind) in [(EntityKind::Ray(axis.clone()), false), (EntityKind::XLine(axis), true)] {
            // Give the block finite bounds on both sides of the base without crossing the fence.
            let block = block_of("axis", vec![entity, line((-10.0, -1.0), (10.0, -1.0)), line((-10.0, 1.0), (10.0, 1.0))]);
            let mut d = Drawing::new_metric();
            d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
            let insert = insert_of("axis", (30.0, 40.0), 2.0, std::f64::consts::FRAC_PI_2);
            let handle = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
            let ahead = [Vec2::new(30.0, 42.0), Vec2::new(30.0, 48.0)];
            let back = [Vec2::new(30.0, 32.0), Vec2::new(30.0, 38.0)];
            assert!(select_fence_crossings_in(&d, &Space::Model, &[], &ahead).is_empty());
            assert_eq!(select_fence(&d, &Space::Model, &ahead), vec![handle]);
            assert_eq!(select_fence(&d, &Space::Model, &back).contains(&handle), behind);
            assert_eq!(fence_hits_in(&d, [(30.001, 42.0), (30.001, 48.0)], &[]), 0, "a parallel miss");
        }
    }

    #[test]
    fn fence_follows_a_quarter_turned_block_edge() {
        let block = block_of("edge", vec![line((0.0, 0.0), (10.0, 0.0))]);
        let insert = insert_of("edge", (0.0, 0.0), 1.0, std::f64::consts::FRAC_PI_2);
        assert_eq!(block_fence_hits(&block, &insert, [(0.0, 2.0), (0.0, 8.0)], &[]), 1);
        assert_eq!(block_fence_hits(&block, &insert, [(1e-8, 2.0), (1e-8, 8.0)], &[]), 0);
        let shifted_edge = block_of("edge", vec![line((30.0, 0.0), (40.0, 0.0))]);
        assert_eq!(block_fence_hits(&shifted_edge, &insert, [(0.0, 32.0), (0.0, 38.0)], &[]), 1);
    }

    #[test]
    fn fence_distinguishes_parallel_misses_on_translated_rotated_blocks() {
        let block = block_of("edge", vec![line((0.0, 0.0), (10.0, 0.0))]);
        let y = 1e12;
        let mut insert = insert_of("edge", (0.0, y), 1.0, std::f64::consts::FRAC_PI_2);
        assert_eq!(block_fence_hits(&block, &insert, [(0.0, y + 2.0), (0.0, y + 8.0)], &[]), 1);
        assert_eq!(block_fence_hits(&block, &insert, [(1e-5, y + 2.0), (1e-5, y + 8.0)], &[]), 0);
        insert.cols = 2;
        insert.col_spacing = 40.0;
        assert_eq!(block_fence_hits(&block, &insert, [(0.0, y + 42.0), (0.0, y + 48.0)], &[]), 1);
    }

    #[test]
    fn fence_follows_a_quarter_turn_composed_from_nested_rotations() {
        let angle = std::f64::consts::FRAC_PI_4;
        let mut d = Drawing::new_metric();
        let edge = block_of("edge", vec![line((0.0, 0.0), (10.0, 0.0))]);
        let inner = EntityKind::Insert(insert_of("edge", (3.0, 3.0), 1.0, angle));
        let outer = block_of("outer", vec![inner]);
        for block in [edge, outer] {
            d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        }
        for y in [0.0, 1e12] {
            let mut sample = d.clone();
            let insert = insert_of("outer", (0.0, y), 1.0, angle);
            sample.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
            assert_eq!(fence_hits_in(&sample, [(0.0, y + 6.0), (0.0, y + 10.0)], &[]), 1);
            assert_eq!(fence_hits_in(&sample, [(1e-5, y + 6.0), (1e-5, y + 10.0)], &[]), 0);
        }
    }

    /// A block's straight edge counts only where it is drawn: a fence along the part an XCLIP
    /// cuts away, or along a line on a frozen layer, takes nothing.
    #[test]
    fn a_fence_along_a_blocks_clipped_or_hidden_edge() {
        let block = block_of("edge", vec![line((0.0, 0.0), (10.0, 0.0))]);
        let mut clip = insert_of("edge", (0.0, 0.0), 1.0, 0.0);
        clip.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(0.0, -1.0), Vec2::new(4.0, 1.0)]));
        assert_eq!(block_fence_hits(&block, &clip, [(1.0, 0.0), (3.0, 0.0)], &[]), 1, "along the part the clip shows");
        assert_eq!(block_fence_hits(&block, &clip, [(5.0, 0.0), (9.0, 0.0)], &[]), 0, "along the part it cuts away");

        let mut hidden = cadcraft_doc::Block::new("hidden");
        let mut on_hidden = Entity::new(Handle(10), line((0.0, 0.0), (10.0, 0.0)));
        on_hidden.common.layer = "Hidden".into();
        hidden.entities.push(on_hidden);
        let insert = insert_of("hidden", (0.0, 0.0), 1.0, 0.0);
        assert_eq!(block_fence_hits(&hidden, &insert, [(5.0, 0.0), (9.0, 0.0)], &["Hidden"]), 0, "the viewport freezes its layer");
        assert_eq!(block_fence_hits(&hidden, &insert, [(5.0, 0.0), (9.0, 0.0)], &[]), 1, "drawn where nothing is frozen");
    }

    /// Decimal coordinates far from the origin are rounded to binary, so a line collinear in the
    /// drawing is a few units in the last place off the fence. A fence along it takes it; a
    /// parallel fence 1e-6 away does not.
    #[test]
    fn a_fence_along_a_line_with_rounded_coordinates_selects_it() {
        let along = line((1_000_000.0, 1_000_000.0), (1_000_010.0, 1_000_003.0));
        assert_eq!(fence_hits(along.clone(), [(1_000_001.0, 1_000_000.3), (1_000_006.0, 1_000_001.8)]), 1, "along it");
        let beside = [(1_000_001.0, 1_000_000.3 + 1e-6), (1_000_006.0, 1_000_001.8 + 1e-6)];
        assert_eq!(fence_hits(along, beside), 0, "a nearby parallel miss");
    }

    /// The same at the sizes drawings have, for a fence between two inner points of a sloped line:
    /// the points are a few units in the last place off it. A fence 1e-5 beside it does not take it.
    #[test]
    fn a_fence_between_two_inner_points_of_a_sloped_line_selects_it() {
        for (x, y) in [(10_000.0, 10_000.0), (500_000.0, 6_250_000.0)] {
            let sloped = line((x + 12.345, y + 67.891), (x + 98.765, y + 23.457));
            let at = |t: f64| (x + 12.345 + 86.42 * t, y + 67.891 - 44.434 * t);
            for (from, to) in [(0.1, 0.9), (0.23, 0.71), (0.37, 0.64)] {
                let (a, b) = (at(from), at(to));
                assert_eq!(fence_hits(sloped.clone(), [a, b]), 1, "along it from {a:?} to {b:?}");
                assert_eq!(fence_hits(sloped.clone(), [(a.0, a.1 + 1e-5), (b.0, b.1 + 1e-5)]), 0, "beside it at {a:?}");
            }
        }
    }

    /// A point snapped with Nearest is computed as `line.a + (line.b - line.a) * t`, so it
    /// carries `line.a`'s rounding even when that end is far away. A fence snapped near the
    /// origin end of a 10,000-long line drawn from its far end still selects the line.
    #[test]
    fn a_fence_snapped_near_the_end_of_a_far_drawn_line_selects_it() {
        let far = (8000.0, 6000.0);
        let near = (0.0, 0.0);
        let geometry = Line::new(Vec2::new(far.0, far.1), Vec2::new(near.0, near.1));
        let fence =
            [geometry.closest(Vec2::new(1.0075185857112956, 0.7556389392839264)), geometry.closest(Vec2::new(6.565257161982117, 4.92394287148727))];
        assert_eq!(fence_hits(line(far, near), [(fence[0].x, fence[0].y), (fence[1].x, fence[1].y)]), 1);
    }

    /// The rounding allowed is across the line only, and comes from the points near the probe:
    /// far along a long horizontal line, or near the base of a long diagonal whose far end is
    /// large, a parallel fence 0.001 away still misses. Far from the origin it is a few units in
    /// the last place of the coordinates: near (1e12, 1e12) a fence 0.005 beside a diagonal
    /// (about 41 of them) misses, whichever end the line starts from. Coordinates near the
    /// largest finite value neither make the allowance unlimited nor overflow it. Near the
    /// smallest, where a unit in the last place is the smallest subnormal and not a part of the
    /// coordinate, a fence along a line still takes it and one 1e-320 beside it misses; a line a
    /// few subnormals long is not turned by that unit, so a fence 1e-16 above it misses.
    #[test]
    fn the_rounding_allowance_takes_no_separate_parallel_line() {
        let long = line((0.0, 0.0), (1e12, 0.0));
        assert_eq!(fence_hits(long.clone(), [(1e12 - 8.0, 0.0), (1e12 - 2.0, 0.0)]), 1, "along it");
        assert_eq!(fence_hits(long, [(1e12 - 8.0, 0.001), (1e12 - 2.0, 0.001)]), 0, "0.001 above it");
        let diagonal = line((0.0, 0.0), (1e12, 1e12));
        assert_eq!(fence_hits(diagonal.clone(), [(2.0, 2.0), (8.0, 8.0)]), 1, "along the diagonal");
        assert_eq!(fence_hits(diagonal, [(2.0, 2.001), (8.0, 8.001)]), 0, "0.001 above the diagonal");
        let t = 1e12;
        for far in [line((t, t), (t + 10.0, t + 10.0)), line((t + 10.0, t + 10.0), (t, t))] {
            assert_eq!(fence_hits(far.clone(), [(t + 2.0, t + 2.0), (t + 8.0, t + 8.0)]), 1, "along the far diagonal");
            assert_eq!(fence_hits(far, [(t + 2.0, t + 2.005), (t + 8.0, t + 8.005)]), 0, "0.005 above the far diagonal");
        }
        let huge = line((0.0, 0.0), (1e308, 1e308));
        assert_eq!(fence_hits(huge.clone(), [(2.0, 2.0), (8.0, 8.0)]), 1, "along a line that ends near the largest value");
        assert_eq!(fence_hits(huge.clone(), [(5e307, 5e307), (7e307, 7e307)]), 1, "along it far out");
        assert_eq!(fence_hits(huge, [(5e307, 6e307), (7e307, 8e307)]), 0, "a parallel 1e307 away");
        let s = 1e-308;
        let tiny = line((0.0, 0.0), (8.0 * s, 3.0 * s));
        assert_eq!(fence_hits(tiny.clone(), [(0.24 * s, 0.09 * s), (6.0 * s, 2.25 * s)]), 1, "along a line near the smallest values");
        assert_eq!(fence_hits(tiny, [(0.24 * s, 0.09 * s + 1e-320), (6.0 * s, 2.25 * s + 1e-320)]), 0, "a parallel 1e-320 away");
        let m = f64::from_bits(1);
        let short = line((0.0, 0.0), (8.0 * m, 0.0));
        assert_eq!(fence_hits(short, [(2.0 * m, 1e-16), (6.0 * m, 1e-16)]), 0, "1e-16 above a line 8 subnormals long");
    }

    /// A direction whose smaller part is subnormal is rounded to a multiple of the smallest
    /// subnormal, and a long offset multiplies that rounding: a fence along such a line still
    /// takes it, and one 1e-13 beside it does not. A horizontal or vertical line has no such part, so
    /// a fence as little as 2^-51 beside a long one misses.
    #[test]
    fn a_fence_along_a_line_with_a_subnormal_slope_selects_it() {
        let (x, y) = (2f64.powi(1023), 3.0 * 2f64.powi(-52));
        let flat = line((0.0, 0.0), (x, y));
        assert_eq!(fence_hits(flat.clone(), [(x / 4.0, y / 4.0), (x / 2.0, y / 2.0)]), 1, "along it");
        assert_eq!(fence_hits(flat, [(x / 4.0, y / 4.0 + 1e-13), (x / 2.0, y / 2.0 + 1e-13)]), 0, "1e-13 beside it");
        let h = 2f64.powi(-51);
        assert_eq!(fence_hits(line((0.0, 0.0), (x, 0.0)), [(x / 4.0, h), (x / 2.0, h)]), 0, "above a horizontal line");
        assert_eq!(fence_hits(line((0.0, 0.0), (0.0, x)), [(h, x / 4.0), (h, x / 2.0)]), 0, "beside a vertical line");
    }

    /// The direction of a side only a few units in the last place long is uncertain, but that moves
    /// a point across it only as far as the point is along it: a fence 1000 units beside the short
    /// first side of a polyline far from the origin misses, and one along it takes the polyline.
    #[test]
    fn a_fence_beside_a_side_a_few_units_long_misses() {
        let (x, unit) = (2f64.powi(32), 2f64.powi(-20));
        let at = |x, y| cadcraft_geom::PolyVertex::new(Vec2::new(x, y));
        let pline = cadcraft_doc::LwPolyline {
            vertices: vec![at(x, 0.0), at(x, 4.0 * unit), at(x - 1.0, 1.0)],
            closed: false,
            elevation: 0.0,
            const_width: 0.0,
            plinegen: false,
        };
        let fence = |x: f64| [(x, unit), (x, 3.0 * unit)];
        assert_eq!(fence_hits(EntityKind::LwPolyline(pline.clone()), fence(x)), 1, "along it");
        assert_eq!(fence_hits(EntityKind::LwPolyline(pline), fence(x - 1000.0 * unit)), 0, "beside it");
    }

    /// The edge of a reference turned a unit off a quarter turn is off the exact axis where it is
    /// drawn far from the base point: a fence along it as drawn takes the reference.
    #[test]
    fn a_fence_along_the_drawn_edge_of_a_nearly_quarter_turned_reference_selects_it() {
        let block = block_of("edge", vec![line((1e12, 0.0), (1e12 + 10.0, 0.0))]);
        let insert = insert_of("edge", (0.0, 0.0), 1.0, f64::from_bits(std::f64::consts::FRAC_PI_2.to_bits() + 1));
        let mut d = Drawing::new_metric();
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        // The edge as the renderer draws it.
        let e = d.model.iter().next().unwrap();
        let list = cadcraft_render::build_entities(&d, std::iter::once(&**e), &cadcraft_render::Options::default());
        let drawn = list.prims.iter().find(|p| p.kind == cadcraft_render::Kind::Polyline).map(|p| list.points(p)).unwrap();
        let (a, b) = (drawn[0], drawn[drawn.len() - 1]);
        assert!(a.x.abs() > 1e-5, "the drawn edge is off the axis: {a:?}");
        let fence = [a + (b - a) * 0.25, a + (b - a) * 0.75].map(|p| (p.x, p.y));
        assert_eq!(fence_hits_in(&d, fence, &[]), 1, "along the drawn edge");
        assert_eq!(fence_hits_in(&d, fence.map(|(x, y)| (x + 1e-6, y)), &[]), 0, "beside the drawn edge");
    }

    /// 16 levels of nested references, with a quarter turn or none, the deepest holding 64 lines,
    /// still reach the outer block's own edge, drawn after its nested reference, within the
    /// block-expansion budget.
    #[test]
    fn deep_nesting_still_reaches_the_outer_edge() {
        for turn in [0.0, 90f64.to_radians()] {
            let mut d = Drawing::new_metric();
            d.blocks.insert("b0".into(), std::sync::Arc::new(block_of("b0", vec![line((0.0, 0.0), (10.0, 0.0)); 64])));
            for level in 1..16 {
                let mut parts = vec![EntityKind::Insert(insert_of(&format!("b{}", level - 1), (0.0, 0.0), 1.0, turn))];
                if level == 15 {
                    parts.push(line((0.0, 100.0), (10.0, 100.0)));
                }
                d.blocks.insert(format!("b{level}"), std::sync::Arc::new(block_of(&format!("b{level}"), parts)));
            }
            d.add(&Space::Model, Common::default(), EntityKind::Insert(insert_of("b15", (0.0, 0.0), 1.0, 0.0))).unwrap();
            assert_eq!(fence_hits_in(&d, [(2.0, 100.0), (8.0, 100.0)], &[]), 1, "the outer edge, nested turns {turn}");
        }
    }

    /// How many objects the two-point `fence` takes in `s`'s model space, and how many it crosses
    /// (what the editing commands take).
    fn session_fence(s: &crate::Session, fence: [Vec2; 2]) -> (usize, usize) {
        let d = s.doc().unwrap();
        (select_fence(d, &Space::Model, &fence).len(), select_fence_crossings_in(d, &Space::Model, &[], &fence).len())
    }

    /// A tolerance frame draws its sides straight: a fence along one takes the frame, as it does
    /// inside a block reference.
    #[test]
    fn a_fence_along_a_tolerance_frame_side_selects_it() {
        let mut s = crate::Session::new();
        s.execute("tolerance", &serde_json::json!({ "at": [0, 0], "symbol": "position", "tol1": "0.1" })).unwrap();
        let d = s.doc().unwrap();
        let e = d.model.iter().next().unwrap();
        // The frame's left side as the renderer draws it: the vertical drawn segment farthest left.
        let list = cadcraft_render::build_entities(d, std::iter::once(&**e), &cadcraft_render::Options::default());
        let segments: Vec<(Vec2, Vec2)> = list
            .prims
            .iter()
            .filter(|p| p.kind == cadcraft_render::Kind::Polyline)
            .flat_map(|p| list.points(p).windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
            .collect();
        let (a, b) = segments
            .into_iter()
            .filter(|(a, b)| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() > 1e-3)
            .min_by(|p, q| p.0.x.total_cmp(&q.0.x))
            .unwrap();
        let fence = [a + (b - a) * 0.25, a + (b - a) * 0.75];
        assert_eq!(session_fence(&s, fence), (1, 0), "along the left side, crossing nothing");
        assert_eq!(session_fence(&s, fence.map(|p| p - Vec2::new(1e-6, 0.0))).0, 0, "beside it");
    }

    /// A SOLID draws the sides of its outline: a fence along one takes it, the side back to the
    /// first corner included, but a fence along a diagonal inside it takes nothing.
    #[test]
    fn a_fence_along_a_solid_side_selects_it() {
        let mut s = crate::Session::new();
        s.execute("solid", &serde_json::json!({ "points": [[0, 0], [10, 0], [0, 10], [10, 10]] })).unwrap();
        let v = Vec2::new;
        assert_eq!(session_fence(&s, [v(2.0, 0.0), v(8.0, 0.0)]), (1, 0), "along the first side");
        assert_eq!(session_fence(&s, [v(0.0, 8.0), v(0.0, 2.0)]), (1, 0), "along the side back to the first corner");
        assert_eq!(session_fence(&s, [v(2.0, -1e-6), v(8.0, -1e-6)]).0, 0, "beside a side");
        assert_eq!(session_fence(&s, [v(2.0, 2.0), v(8.0, 8.0)]).0, 0, "along one diagonal");
        assert_eq!(session_fence(&s, [v(8.0, 2.0), v(2.0, 8.0)]).0, 0, "along the other");
    }

    /// A spline multileader with only an arrow point and a landing draws that leader straight: a
    /// fence along it takes the multileader.
    #[test]
    fn a_fence_along_a_two_point_spline_leader_selects_it() {
        let mut s = crate::Session::new();
        s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [10, 10]], "leaderType": "spline" })).unwrap();
        let v = Vec2::new;
        assert_eq!(session_fence(&s, [v(4.0, 4.0), v(6.0, 6.0)]), (1, 0), "along the leader");
        assert_eq!(session_fence(&s, [v(4.0, 4.0 + 1e-6), v(6.0, 6.0 + 1e-6)]).0, 0, "beside it");
    }

    #[test]
    fn fence_selects_crossed_xline_and_ray() {
        let line = RayLine { base: Vec3::new(0.0, 0.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) };
        for x in [-5.0, 0.0, 5.0] {
            assert_eq!(fence_hits(EntityKind::XLine(line.clone()), [(x, -5.0), (x, 5.0)]), 1, "xline at x={x}");
        }
        assert_eq!(fence_hits(EntityKind::Ray(line.clone()), [(5.0, -5.0), (5.0, 5.0)]), 1);
        assert_eq!(fence_hits(EntityKind::Ray(line.clone()), [(0.0, -5.0), (0.0, 5.0)]), 1);
        assert_eq!(fence_hits(EntityKind::Ray(line.clone()), [(-5.0, -5.0), (-5.0, 5.0)]), 0);
        assert_eq!(fence_hits(EntityKind::XLine(line.clone()), [(0.0, 1.0), (0.0, 5.0)]), 0);
        assert_eq!(fence_hits(EntityKind::Ray(line), [(5.0, 1.0), (5.0, 5.0)]), 0);
    }

    #[test]
    fn a_plain_viewport_query_keeps_spatial_candidate_filtering() {
        let mut d = Drawing::new_metric();
        let mut first = None;
        for i in 0..spatial::MIN_INDEXED * 2 {
            let x = i as f64 * 100.0;
            let h = d
                .add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) }))
                .unwrap();
            if first.is_none() {
                first = Some(h);
            }
        }
        let ix = spatial::index(&d, &Space::Model);
        assert!(ix.is_some(), "this is an indexed drawing, not a small-space fallback");
        let probe = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(1.0, 2.0));
        let mut actual = Vec::new();
        for scale in [1.0, 5.0, 10.0] {
            let view = PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(scale));
            let hs: Vec<_> = candidates(&d, &Space::Model, &ix, &probe, false, false, view).unwrap().map(|(e, _)| e.handle).collect();
            actual.push(hs);
        }
        assert_eq!(actual, vec![vec![first.unwrap()]; 3], "an ordinary viewport probe visits nearby candidates, not every entity in the model");
    }

    /// Two objects under the pickbox: AutoCAD 2024 picks the one drawn last, not the nearer one,
    /// and DRAWORDER changes which (`(ssget pt)` in accoreconsole).
    #[test]
    fn a_pick_takes_the_object_drawn_last() {
        let mut d = Drawing::new_metric();
        let circle = d
            .add(&Space::Model, Common::default(), EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(50.0, 50.0, 0.0), radius: 10.0 }))
            .unwrap();
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(40.5, 45.0, 0.0), b: Vec3::new(40.5, 55.0, 0.0) });
        let line = d.add(&Space::Model, Common::default(), line).unwrap();
        // 0.05 from the circle and 0.45 from the line, both inside an aperture of 1.
        let p = Vec2::new(40.05, 50.0);
        assert_eq!(pick(&d, &Space::Model, p, 1.0), Some(line));
        assert_eq!(pick_all(&d, &Space::Model, p, 1.0), vec![line, circle]);
        d.model.send_to_back(line);
        assert_eq!(pick(&d, &Space::Model, p, 1.0), Some(circle));
        // Only one within reach: that one, whatever the order.
        assert_eq!(pick(&d, &Space::Model, Vec2::new(41.3, 50.0), 1.0), Some(line));
    }

    /// A text whose points are all not finite (its insertion point is NaN) draws nothing a window
    /// polygon could hold: no empty stroke list is passed on for it to hold by default.
    #[test]
    fn text_with_no_finite_point_draws_nothing_to_hold() {
        let mut d = Drawing::new_metric();
        let at = Vec3::new(f64::NAN, f64::NAN, 0.0);
        let t = cadcraft_doc::Text {
            insert: at,
            align_pt: None,
            height: 1.0,
            value: "AB".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_doc::HAlign::Left,
            valign: cadcraft_doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
        let e = d.entity(h).unwrap().as_ref().clone();
        assert!(drawn_text(&d, &e).is_none());
        let square = [Vec2::new(-1e6, -1e6), Vec2::new(1e6, -1e6), Vec2::new(1e6, 1e6), Vec2::new(-1e6, 1e6)];
        assert!(select_polygon(&d, &Space::Model, &square, false).is_empty());
    }

    fn mtext_at(contents: &str, attach: u8, rotation: f64) -> EntityKind {
        EntityKind::MText(cadcraft_doc::MText {
            insert: Vec3::new(0.0, 0.0, 0.0),
            height: 2.5,
            width: 10.0,
            attach,
            rotation,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        })
    }

    /// A blank MTEXT has no strokes and empty drawn bounds, but it is still an object: a click
    /// inside its width x height box picks it, and a click outside does not (#2810).
    #[test]
    fn a_blank_mtext_is_picked_inside_its_box() {
        let blank = |c: &str| matches!(mtext_at(c, 1, 0.0), EntityKind::MText(t) if is_blank_mtext(&t));
        assert!(!blank(r"a\~"));
        assert!(blank(r"\~ \~"));
        for contents in ["", "   ", r"\~ "] {
            let mut d = Drawing::new_metric();
            let h = d.add(&Space::Model, Common::default(), mtext_at(contents, 1, 0.0)).unwrap();
            let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.1);
            assert_eq!(at(5.0, -1.0), Some(h), "{contents:?}");
            assert_eq!(at(0.5, -2.0), Some(h), "{contents:?}");
            assert_eq!(at(5.0, 3.0), None, "above the box, {contents:?}");
            assert_eq!(at(12.0, -1.0), None, "right of the box, {contents:?}");
            assert_eq!(pick_all(&d, &Space::Model, Vec2::new(5.0, -1.0), 0.1), vec![h]);
            let w = Bounds2::new(Vec2::new(4.0, -2.0), Vec2::new(6.0, -1.0));
            assert_eq!(select_window(&d, &Space::Model, w, true), vec![h], "crossing {contents:?}");
        }
    }

    #[test]
    fn a_blank_mleader_text_is_picked_inside_its_box() {
        for contents in ["   ", ""] {
            let mut s = crate::Session::new();
            let result = s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [20, 0]], "text": "   " })).unwrap();
            let h = Handle::parse_hex(result["handle"].as_str().unwrap()).unwrap();
            // The command omits the text object for an empty string. Preserve the box here to
            // exercise a stored empty MTEXT, which can still exist in an imported MLEADER.
            s.doc_mut()
                .unwrap()
                .modify_entity(h, |e| {
                    let EntityKind::MLeader(m) = &mut e.kind else { panic!("mleader") };
                    m.text.as_mut().unwrap().contents = contents.into();
                })
                .unwrap();
            let d = s.doc().unwrap();
            let EntityKind::MLeader(m) = &d.entity(h).unwrap().kind else { panic!("mleader") };
            let t = m.text.as_ref().unwrap();
            let p = t.insert.xy() + Vec2::new(t.height / 2.0, -t.height / 4.0);
            let aperture = t.height / 100.0;
            assert_eq!(pick(d, &Space::Model, p, aperture), Some(h), "{contents:?}");

            let d = s.doc_mut().unwrap();
            for i in 0..spatial::MIN_INDEXED {
                let y = 100.0 + i as f64;
                let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(50.0, y, 0.0), b: Vec3::new(60.0, y, 0.0) });
                d.add(&Space::Model, Common::default(), line).unwrap();
            }
            assert!(spatial::index(d, &Space::Model).is_some());
            assert_eq!(pick(d, &Space::Model, p, aperture), Some(h), "indexed {contents:?}");
        }
    }

    #[test]
    fn a_pick_away_from_normal_mleader_text_and_lines_misses() {
        let mut s = crate::Session::new();
        let result = s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [20, 10]], "text": "Visible" })).unwrap();
        let h = Handle::parse_hex(result["handle"].as_str().unwrap()).unwrap();
        assert_eq!(pick(s.doc().unwrap(), &Space::Model, Vec2::new(2.0, 8.0), 0.05), None);
        // Give the text a wide box: a click inside it, right of the glyphs and off the leader, is
        // still a miss, since only blank text is picked by its frame.
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::MLeader(m) = &mut e.kind else { panic!("mleader") };
                m.text.as_mut().unwrap().width = 5.0;
            })
            .unwrap();
        let d = s.doc().unwrap();
        let EntityKind::MLeader(m) = &d.entity(h).unwrap().kind else { panic!("mleader") };
        let t = m.text.as_ref().unwrap();
        let p = t.insert.xy() + Vec2::new(t.width * 0.8, 0.0);
        assert_eq!(pick(d, &Space::Model, p, 0.02), None, "right of the glyphs, inside the frame");
        assert_eq!(pick(d, &Space::Model, t.insert.xy() + Vec2::new(0.3, 0.0), 0.02), Some(h), "on the glyphs");
    }

    /// Only blank MTEXT has a frame: an annotative non-blank MTEXT and an annotative LINE have none
    /// (and the kind and blankness are decided before any annotation scaling).
    #[test]
    fn only_blank_mtext_has_a_frame_even_when_annotative() {
        let mut d = Drawing::new_metric();
        d.header.set_str("CANNOSCALE", "1:2");
        let half = d.anno_scale("1:2").cloned().unwrap();
        let common = || Common { anno_scales: vec![half.clone()], ..Common::default() };
        let text = d.add(&Space::Model, common(), mtext_at("Visible", 1, 0.0)).unwrap();
        let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(5.0, 0.0, 0.0) });
        let line = d.add(&Space::Model, common(), line).unwrap();
        let blank = d.add(&Space::Model, common(), mtext_at(" ", 1, 0.0)).unwrap();
        for (h, framed) in [(text, false), (line, false), (blank, true)] {
            let e = d.entity(h).unwrap();
            assert_eq!(blank_mtext_frame(&d, e).is_some(), framed);
        }
    }

    /// A multileader whose text is blank, with the text 6 units right of the landing, 4 wide and
    /// 2 high, attached top-left.
    fn blank_mleader(s: &mut crate::Session) -> Handle {
        let result = s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [20, 0]], "text": "   " })).unwrap();
        let h = Handle::parse_hex(result["handle"].as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::MLeader(m) = &mut e.kind else { panic!("mleader") };
                let landing = m.landing;
                let t = m.text.as_mut().unwrap();
                t.insert = landing + Vec3::new(6.0, 0.0, 0.0);
                t.width = 4.0;
                t.height = 2.0;
                t.attach = 1;
                t.rotation = 0.0;
            })
            .unwrap();
        h
    }

    /// A crossing window wholly inside a blank multileader text's box selects it, as a click does.
    #[test]
    fn a_crossing_window_inside_a_blank_mleader_text_box_selects_it() {
        let mut s = crate::Session::new();
        let h = blank_mleader(&mut s);
        let d = s.doc().unwrap();
        let EntityKind::MLeader(m) = &d.entity(h).unwrap().kind else { panic!("mleader") };
        let o = m.text.as_ref().unwrap().insert.xy();
        let inside = Bounds2::new(o + Vec2::new(1.0, -1.5), o + Vec2::new(2.0, -0.5));
        assert_eq!(select_window(d, &Space::Model, inside, true), vec![h]);
        let outside = Bounds2::new(o + Vec2::new(5.0, -1.5), o + Vec2::new(6.0, -0.5));
        assert!(select_window(d, &Space::Model, outside, true).is_empty());
    }

    /// An annotative multileader's blank text is picked where it draws at the current annotation
    /// scale: its size and its offset from the landing both scale.
    #[test]
    fn an_annotative_blank_mleader_text_is_picked_at_its_drawn_offset_and_size() {
        let mut s = crate::Session::new();
        let h = blank_mleader(&mut s);
        let d = s.doc_mut().unwrap();
        d.header.set_str("CANNOSCALE", "1:2");
        let half = d.anno_scale("1:2").cloned().unwrap();
        d.modify_entity(h, |e| e.common.anno_scales = vec![half]).unwrap();
        let d = s.doc().unwrap();
        let EntityKind::MLeader(m) = &d.entity(h).unwrap().kind else { panic!("mleader") };
        let l = m.landing.xy();
        // At 1:2 the box is 8 x 4 from the landing + (12, 0) (top-left): x 12..20, y -4..0.
        let at = |x: f64, y: f64| pick(d, &Space::Model, l + Vec2::new(x, y), 0.02);
        assert_eq!(at(16.0, -1.0), Some(h), "inside the scaled box, outside the unscaled one");
        assert_eq!(at(19.5, -3.5), Some(h), "far corner of the scaled box");
        assert_eq!(at(8.0, -1.0), None, "inside the unscaled box, outside the scaled one");
        assert_eq!(at(22.0, -1.0), None, "right of the scaled box");
    }

    /// The box follows the attachment point and the rotation, and a width of 0 falls back to the
    /// text height.
    #[test]
    fn a_blank_mtext_box_follows_attachment_and_rotation() {
        let mut d = Drawing::new_metric();
        // Middle-centre: the box spans x -5..5, y -1.25..1.25.
        let h = d.add(&Space::Model, Common::default(), mtext_at(" ", 5, 0.0)).unwrap();
        let at = |d: &Drawing, x: f64, y: f64| pick(d, &Space::Model, Vec2::new(x, y), 0.05);
        assert_eq!(at(&d, -4.0, 1.0), Some(h));
        assert_eq!(at(&d, 4.0, -1.0), Some(h));
        assert_eq!(at(&d, 4.0, 2.0), None);
        // Turned a quarter turn about the insertion point: the box spans x -1.25..1.25, y -5..5.
        let mut d = Drawing::new_metric();
        let h = d.add(&Space::Model, Common::default(), mtext_at(" ", 5, std::f64::consts::FRAC_PI_2)).unwrap();
        assert_eq!(at(&d, 1.0, 4.0), Some(h));
        assert_eq!(at(&d, 4.0, 1.0), None);
        // No width: as wide as the text is high.
        let mut d = Drawing::new_metric();
        let EntityKind::MText(mut t) = mtext_at("", 1, 0.0) else { panic!("mtext") };
        t.width = 0.0;
        let h = d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
        assert_eq!(at(&d, 2.0, -1.0), Some(h));
        assert_eq!(at(&d, 5.0, -1.0), None);
    }

    /// A top-level MTEXT that matches the layout orientation is drawn upright, ignoring its stored
    /// rotation, so its frame is the unturned one (the renderer and the extents do the same).
    #[test]
    fn rotated_blank_mtext_matching_layout_orientation_is_picked_in_its_unrotated_frame() {
        let mut d = Drawing::new_metric();
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        let common = Common { xdata: vec![tag(1001, "AcadAnnoPO"), tag(1070, "1")], ..Common::default() };
        let h = d.add(&Space::Model, common, mtext_at(" ", 1, std::f64::consts::FRAC_PI_2)).unwrap();
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.05);
        // Unrotated frame x 0..10, y -2.5..0; the rotated one would be x 0..2.5, y 0..10.
        assert_eq!(at(5.0, -1.0), Some(h), "inside the unrotated frame");
        assert_eq!(at(1.0, 5.0), None, "inside only the rotated frame");
    }

    /// A turned blank MTEXT is hit in its turned box, not in the axis-aligned box around it (whose
    /// empty corners lie off the text).
    #[test]
    fn a_turned_blank_mtext_is_picked_in_its_turned_box() {
        let mut d = Drawing::new_metric();
        let h = d.add(&Space::Model, Common::default(), mtext_at(" ", 1, 30f64.to_radians())).unwrap();
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.05);
        // Local (5, -1.25), the centre of the box.
        assert_eq!(at(4.955, 1.418), Some(h));
        // Inside the box around the turned one, but local (2.87, 2.96) is above the text.
        assert_eq!(at(1.0, 4.0), None);
    }

    /// An annotative blank MTEXT is picked in the box it draws at the current annotation scale,
    /// and not at all while that scale hides it.
    #[test]
    fn an_annotative_blank_mtext_is_picked_at_its_drawn_size() {
        let mut d = Drawing::new_metric();
        d.header.set_str("CANNOSCALE", "1:2");
        let half = d.anno_scale("1:2").cloned().unwrap();
        let common = Common { anno_scales: vec![half], ..Common::default() };
        // Middle-centre at 1:2: twice the size, x -10..10, y -2.5..2.5.
        let h = d.add(&Space::Model, common, mtext_at(" ", 5, 0.0)).unwrap();
        let at = |d: &Drawing, x: f64, y: f64| pick(d, &Space::Model, Vec2::new(x, y), 0.05);
        assert_eq!(at(&d, 8.0, 2.0), Some(h), "inside the scaled box");
        assert_eq!(at(&d, 11.0, 0.0), None, "outside the scaled box");
        let w = Bounds2::new(Vec2::new(7.0, 1.0), Vec2::new(9.0, 2.0));
        assert_eq!(select_window(&d, &Space::Model, w, true), vec![h], "crossing the scaled box");
        // At 1:1 with only supported scales shown, the object is hidden: nothing to pick.
        d.header.set_str("CANNOSCALE", "1:1");
        d.header.set_i64("ANNOALLVISIBLE", 0);
        assert_eq!(at(&d, 0.0, 0.0), None, "hidden");
        let w = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0));
        assert!(select_window(&d, &Space::Model, w, true).is_empty(), "hidden, crossing");
    }

    /// A drawing large enough for the spatial index must still offer a blank MTEXT as a candidate.
    #[test]
    fn a_blank_mtext_is_picked_in_an_indexed_drawing() {
        let mut d = Drawing::new_metric();
        for i in 0..(crate::spatial::MIN_INDEXED + 10) {
            let y = 100.0 + i as f64;
            let l = EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(50.0, y, 0.0), b: Vec3::new(60.0, y, 0.0) });
            d.add(&Space::Model, Common::default(), l).unwrap();
        }
        let h = d.add(&Space::Model, Common::default(), mtext_at("", 1, 0.0)).unwrap();
        assert!(spatial::index(&d, &Space::Model).is_some());
        assert_eq!(pick(&d, &Space::Model, Vec2::new(5.0, -1.0), 0.1), Some(h));
        assert_eq!(pick(&d, &Space::Model, Vec2::new(5.0, 3.0), 0.1), None);
    }

    /// Text with words is still picked by its drawn box only.
    #[test]
    fn a_click_far_from_a_normal_mtext_misses() {
        let mut d = Drawing::new_metric();
        let h = d.add(&Space::Model, Common::default(), mtext_at("AB", 1, 0.0)).unwrap();
        assert_eq!(pick(&d, &Space::Model, Vec2::new(1.0, -1.0), 0.1), Some(h));
        assert_eq!(pick(&d, &Space::Model, Vec2::new(8.0, -1.0), 0.1), None);
        assert_eq!(pick(&d, &Space::Model, Vec2::new(1.0, 5.0), 0.1), None);
    }

    /// An OLE2FRAME draws as its frame, so a click on an edge picks it (review on #2587); a click in
    /// the middle of the frame, or on a frame without both corners, does not.
    #[test]
    fn clicking_an_ole_frame_edge_selects_it() {
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        let frame =
            |tags: Vec<cadcraft_doc::RawTag>| EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() });
        let mut d = Drawing::new_metric();
        let h = d.add(&Space::Model, Common::default(), frame(vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")])).unwrap();
        d.add(&Space::Model, Common::default(), frame(vec![tag(10, "80"), tag(20, "80")])).unwrap();
        let line = d.add(&Space::Model, Common::default(), frame(vec![tag(10, "60"), tag(20, "-19"), tag(11, "60"), tag(21, "-22")])).unwrap();
        assert_eq!(pick(&d, &Space::Model, Vec2::new(32.5, -19.0), 0.2), Some(h), "top edge");
        assert_eq!(pick(&d, &Space::Model, Vec2::new(35.0, -20.5), 0.2), Some(h), "right edge");
        assert_eq!(pick(&d, &Space::Model, Vec2::new(32.5, -20.5), 0.2), None, "inside the frame");
        assert_eq!(pick(&d, &Space::Model, Vec2::new(80.0, 80.0), 0.2), None, "a frame without a second corner");
        assert_eq!(pick(&d, &Space::Model, Vec2::new(60.0, -20.0), 0.2), Some(line), "a frame with no width is drawn as a line and picked as one");
    }

    /// A block holding a diagonal dashed line, inserted at `scale`.
    fn dashed_block(length: f64, scale: f64) -> (Drawing, Handle) {
        let mut d = Drawing::new_imperial();
        d.linetypes.extend(cadcraft_doc::library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
        let mut line =
            Entity::new(Handle(1), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(length, length, 0.0) }));
        line.common.linetype = "DASHED".into();
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(line);
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let insert = cadcraft_doc::Insert {
            block: "B".into(),
            insert: Vec3::new(0.0, 0.0, 0.0),
            scale: Vec3::new(scale, scale, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        (d, h)
    }

    /// Every mouse move over a block hit-tests what it draws. Two blocks with a fine pattern on
    /// long lines (inserted at 0.001) made 5.8 million dashes, and half a second, per move (#1285).
    #[test]
    fn hit_testing_a_block_does_not_lay_out_its_dashes() {
        let (d, h) = dashed_block(20_000.0, 0.001);
        let e = d.entity(h).unwrap();
        let drawn = cadcraft_render::build_entities(&d, std::iter::once(e.as_ref()), &cadcraft_render::Options { text: false, ..Default::default() });
        assert!(drawn.prims.len() > 10_000, "the pattern draws {} dashes", drawn.prims.len());
        // Hit testing uses the line without laying out every dash.
        assert_eq!(hit_polylines(&d, e, 0.01).len(), 1);
    }

    /// A dashed line in a block is hit across its gaps, as one outside a block is.
    #[test]
    fn a_dashed_line_in_a_block_is_picked_in_a_gap() {
        let (d, h) = dashed_block(100.0, 1.0);
        let e = d.entity(h).unwrap();
        let drawn = cadcraft_render::build_entities(&d, std::iter::once(e.as_ref()), &cadcraft_render::Options { text: false, ..Default::default() });
        let (a, b) = (drawn.prims.first().unwrap(), drawn.prims.get(1).unwrap());
        let (end, start) = (*drawn.points(a).last().unwrap(), *drawn.points(b).first().unwrap());
        assert!(end.dist(start) > 0.01, "a gap between the first two dashes");
        let gap = end + (start - end) * 0.5;
        assert_eq!(pick(&d, &Space::Model, gap, end.dist(start) / 8.0), Some(h));
    }

    #[test]
    fn crossing_a_transformed_block_requires_its_drawn_geometry() {
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("two lines");
        for y in [0.0, 5.0] {
            block.entities.push(Entity::new(
                Handle(10 + y as u64),
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) }),
            ));
        }
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        let insert = cadcraft_doc::Insert {
            block: "two lines".into(),
            insert: Vec3::new(30.0, 40.0, 0.0),
            scale: Vec3::new(2.0, 2.0, 1.0),
            rotation: std::f64::consts::FRAC_PI_2,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        let bx = |a, b| Bounds2::new(a, b);
        let empty = bx(Vec2::new(24.0, 48.0), Vec2::new(26.0, 52.0));
        let crossed = bx(Vec2::new(19.0, 48.0), Vec2::new(21.0, 52.0));
        assert!(select_window(&d, &Space::Model, empty, true).is_empty());
        assert_eq!(select_window(&d, &Space::Model, crossed, true), vec![h]);
        assert!(select_window(&d, &Space::Model, crossed, false).is_empty());
        assert_eq!(pick(&d, &Space::Model, Vec2::new(25.0, 40.0), 0.1), None);
    }

    #[test]
    fn crossing_a_block_fill_uses_the_filled_shape() {
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("filled triangle");
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(10.0, 0.0, 0.0);
        let c = Vec3::new(0.0, 10.0, 0.0);
        block.entities.push(Entity::new(Handle(10), EntityKind::Solid(cadcraft_doc::Solid { corners: [a, b, c, c] })));
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        let insert = cadcraft_doc::Insert {
            block: "filled triangle".into(),
            insert: Vec3::new(0.0, 0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        let empty = Bounds2::new(Vec2::new(7.0, 7.0), Vec2::new(8.0, 8.0));
        let filled = Bounds2::new(Vec2::new(2.0, 2.0), Vec2::new(3.0, 3.0));
        assert!(select_window(&d, &Space::Model, empty, true).is_empty());
        assert_eq!(select_window(&d, &Space::Model, filled, true), vec![h]);
    }

    #[test]
    fn crossing_a_block_ray_and_xline_uses_their_direction() {
        for (kind, behind) in [(true, false), (false, true)] {
            let mut d = Drawing::new_metric();
            let mut block = cadcraft_doc::Block::new("infinite");
            let line = RayLine { base: Vec3::new(100.0, 100.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) };
            block.entities.push(Entity::new(Handle(10), if kind { EntityKind::Ray(line) } else { EntityKind::XLine(line) }));
            block
                .entities
                .push(Entity::new(Handle(11), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(200.0, 0.0, 0.0) })));
            block.entities.push(Entity::new(
                Handle(12),
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(200.0, 0.0, 0.0), b: Vec3::new(200.0, 200.0, 0.0) }),
            ));
            block.entities.push(Entity::new(
                Handle(13),
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(200.0, 200.0, 0.0), b: Vec3::new(0.0, 200.0, 0.0) }),
            ));
            block
                .entities
                .push(Entity::new(Handle(14), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(0.0, 200.0, 0.0), b: Vec3::new(0.0, 0.0, 0.0) })));
            d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
            let insert = cadcraft_doc::Insert { block: "infinite".into(), ..Default::default() };
            let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
            let ahead = Bounds2::new(Vec2::new(149.0, 99.0), Vec2::new(151.0, 101.0));
            let back = Bounds2::new(Vec2::new(49.0, 99.0), Vec2::new(51.0, 101.0));
            assert_eq!(select_window(&d, &Space::Model, ahead, true), vec![h]);
            assert_eq!(select_window(&d, &Space::Model, back, true).contains(&h), behind);
        }
    }

    #[test]
    fn crossing_a_block_image_respects_its_clip() {
        let mut d = Drawing::new_metric();
        d.rasters.insert("map.png", std::sync::Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
        let mut block = cadcraft_doc::Block::new("picture");
        block.entities.push(Entity::new(
            Handle(10),
            EntityKind::Image(Image {
                insert: Vec3::ZERO,
                u: Vec3::new(5.0, 0.0, 0.0),
                v: Vec3::new(0.0, 5.0, 0.0),
                size: Vec2::new(2.0, 2.0),
                path: "map.png".into(),
                clipping: true,
                clip: vec![Vec2::new(-0.5, -0.5), Vec2::new(0.5, 1.5)],
                ..Default::default()
            }),
        ));
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        let h = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "picture".into(), ..Default::default() }))
            .unwrap();
        let visible = Bounds2::new(Vec2::new(2.0, 4.0), Vec2::new(3.0, 6.0));
        let hidden = Bounds2::new(Vec2::new(7.0, 4.0), Vec2::new(8.0, 6.0));
        assert_eq!(select_window(&d, &Space::Model, visible, true), vec![h]);
        assert!(select_window(&d, &Space::Model, hidden, true).is_empty());
    }

    /// A line far from the origin, so a space with enough of them is indexed.
    fn far_line(d: &mut Drawing, x: f64) {
        d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) }))
            .unwrap();
    }

    /// An annotative reference of paper height `height` at `at`, supporting `scales`: its block
    /// draws one letter and holds a locked picture, so it is inside the lock gate and the viewport
    /// annotation boxes are the lock's own path.
    fn annotative_text(d: &mut Drawing, at: Vec2, scales: Vec<cadcraft_doc::AnnoScale>, height: f64) -> Handle {
        if d.block("ANNO").is_none() {
            let mut b = cadcraft_doc::Block::new("ANNO");
            b.entities.push(Entity::new(
                Handle(0x93_0001),
                EntityKind::Text(cadcraft_doc::Text {
                    insert: Vec3::ZERO,
                    align_pt: None,
                    height,
                    value: "A".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                }),
            ));
            let mut common = Common::default();
            common.set_image_position_locked(true);
            b.entities.push(Entity {
                handle: Handle(0x93_0002),
                common,
                kind: EntityKind::Image(cadcraft_doc::Image {
                    insert: Vec3::ZERO,
                    u: Vec3::new(0.01, 0.0, 0.0),
                    v: Vec3::new(0.0, 0.01, 0.0),
                    size: Vec2::new(0.02, 0.02),
                    ..Default::default()
                }),
            });
            d.blocks.insert("ANNO".into(), std::sync::Arc::new(b));
        }
        let common = Common { anno_scales: scales, ..Common::default() };
        d.add(
            &Space::Model,
            common,
            EntityKind::Insert(cadcraft_doc::Insert { block: "ANNO".into(), insert: Vec3::new(at.x, at.y, 0.0), ..Default::default() }),
        )
        .unwrap()
    }

    fn handles(d: &Drawing, ix: &Option<std::sync::Arc<SpatialIndex>>, probe: &Bounds2, view: PickView<'_>, rev: bool) -> Vec<Handle> {
        candidates(d, &Space::Model, ix, probe, false, rev, view).unwrap().map(|(e, _)| e.handle).collect()
    }

    /// Ordinary annotative entities (no locked image) are resolved at the view's annotation scale
    /// in every selection route, indexed or not. A 1:5 view of a 1:1 drawing reaches the text's
    /// displayed 1:5 box and not only its old 1:1 box; a 1:1 view of a 1:5 drawing reaches its
    /// smaller displayed box and excludes the old 1:5 position.
    #[test]
    fn ordinary_annotative_selection_uses_the_view_scale_with_and_without_an_index() {
        let five = cadcraft_doc::AnnoScale::new("1:5", 1.0, 5.0);
        let build = |can_scale: &str, indexed: bool| {
            let mut d = Drawing::new_metric();
            d.header.set_str("CANNOSCALE", can_scale);
            let text = cadcraft_doc::Text {
                insert: Vec3::new(20.0, 20.0, 0.0),
                align_pt: None,
                height: 1.0,
                value: "MMMM".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            };
            let h = d
                .add(
                    &Space::Model,
                    Common { anno_scales: vec![cadcraft_doc::AnnoScale::unit(), five.clone()], ..Common::default() },
                    EntityKind::Text(text),
                )
                .unwrap();
            if indexed {
                for n in 0..spatial::MIN_INDEXED {
                    far_line(&mut d, 10_000.0 + n as f64);
                }
            }
            let e = d.entity(h).unwrap();
            let b1 = cadcraft_doc::entity_bounds_in(&d, e.as_ref(), 0, cadcraft_doc::AnnoView::Viewport(1.0));
            let b5 = cadcraft_doc::entity_bounds_in(&d, e.as_ref(), 0, cadcraft_doc::AnnoView::Viewport(5.0));
            (d, h, b1, b5)
        };
        for indexed in [false, true] {
            // Larger view: the displayed 1:5 box extends past the old 1:1 box.
            let (d, h, b1, b5) = build("1:1", indexed);
            assert_eq!(spatial::index(&d, &Space::Model).is_some(), indexed);
            assert!(b1.max.x < b5.max.x, "the fixture separates the drawing and view boxes");
            let p = Vec2::new((b1.max.x + b5.max.x) / 2.0, b1.center().y);
            assert!(b5.contains(p) && !b1.contains(p));
            let view5 = PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(5.0));
            assert_eq!(pick_in(&d, &Space::Model, view5, p, 0.01), Some(h), "indexed {indexed}: pick at the displayed position");
            assert_eq!(pick_all_in(&d, &Space::Model, view5, p, 0.01), vec![h], "indexed {indexed}: cycling list");
            let crossing = Bounds2::new(p - Vec2::new(0.1, 0.1), p + Vec2::new(0.1, 0.1));
            assert_eq!(select_window_in(&d, &Space::Model, view5, crossing, true), vec![h], "indexed {indexed}: crossing window");
            let fence = [Vec2::new(p.x, b5.min.y - 1.0), Vec2::new(p.x, b5.max.y + 1.0)];
            assert_eq!(select_fence_in(&d, &Space::Model, view5, &fence), vec![h], "indexed {indexed}: fence");
            let poly = [
                Vec2::new(b5.max.x - 0.1, b5.center().y - 0.5),
                Vec2::new(b5.max.x + 0.1, b5.center().y - 0.5),
                Vec2::new(b5.max.x + 0.1, b5.center().y + 0.5),
                Vec2::new(b5.max.x - 0.1, b5.center().y + 0.5),
            ];
            assert_eq!(select_polygon_in(&d, &Space::Model, view5, &poly, true), vec![h], "indexed {indexed}: crossing polygon");

            // Smaller view: the displayed 1:1 box is inside the old drawing-scale 1:5 box.
            let (d, h, b1, b5) = build("1:5", indexed);
            assert!(b1.max.x < b5.max.x, "the fixture separates the view and drawing boxes");
            let q = Vec2::new((b1.max.x + b5.max.x) / 2.0, b1.center().y);
            assert!(b5.contains(q) && !b1.contains(q));
            let view1 = PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(1.0));
            assert_eq!(pick_in(&d, &Space::Model, view1, b1.center(), 0.01), Some(h), "indexed {indexed}: visible 1:1 position");
            assert_eq!(pick_in(&d, &Space::Model, view1, q, 0.01), None, "indexed {indexed}: old 1:5 position is not this view's");
            assert!(pick_all_in(&d, &Space::Model, view1, q, 0.01).is_empty());
            let old_box = Bounds2::new(q - Vec2::new(0.1, 0.1), q + Vec2::new(0.1, 0.1));
            assert!(select_window_in(&d, &Space::Model, view1, old_box, true).is_empty());
            let visible_window = Bounds2::new(b1.min - Vec2::new(0.5, 0.5), b1.max + Vec2::new(0.5, 0.5));
            assert_eq!(select_window_in(&d, &Space::Model, view1, visible_window, false), vec![h], "indexed {indexed}: enclosing window");
            let visible_poly = vec![
                Vec2::new(b1.min.x - 0.5, b1.min.y - 0.5),
                Vec2::new(b1.max.x + 0.5, b1.min.y - 0.5),
                Vec2::new(b1.max.x + 0.5, b1.max.y + 0.5),
                Vec2::new(b1.min.x - 0.5, b1.max.y + 0.5),
            ];
            assert_eq!(select_polygon_in(&d, &Space::Model, view1, &visible_poly, false), vec![h], "indexed {indexed}: enclosing polygon");
            assert!(
                select_polygon_in(
                    &d,
                    &Space::Model,
                    view1,
                    &[q - Vec2::new(0.1, 0.1), q + Vec2::new(0.1, -0.1), q + Vec2::new(0.1, 0.1), q + Vec2::new(-0.1, 0.1)],
                    true
                )
                .is_empty()
            );
        }
    }

    /// A viewport's annotation scale moves a top-level annotative object's box, so
    /// the index's own (drawing-scale) query cannot decide alone — but it must not turn a pointer
    /// probe into a walk of the model either. The displayed boxes are cached with the index.
    #[test]
    fn a_viewport_queries_displayed_annotative_bounds_without_walking_the_model() {
        let mut d = Drawing::new_metric();
        for i in 0..spatial::MIN_INDEXED * 2 {
            far_line(&mut d, 1000.0 + i as f64);
        }
        let scales =
            vec![cadcraft_doc::AnnoScale::unit(), cadcraft_doc::AnnoScale::new("1:5", 1.0, 5.0), cadcraft_doc::AnnoScale::new("1:10", 1.0, 10.0)];
        let h = annotative_text(&mut d, Vec2::ZERO, scales, 0.1);
        let ix = spatial::index(&d, &Space::Model);
        assert!(ix.is_some(), "the model is indexed, not scanned");
        // Inside the 1:5 and 1:10 boxes of a 0.1-paper-unit-high text, outside its stored 1:1 box.
        let probe = Bounds2::new(Vec2::new(0.2, 0.2), Vec2::new(0.4, 0.4));
        let view = |factor: f64| PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(factor));
        assert!(handles(&d, &ix, &probe, PickView::drawing(), false).is_empty(), "the stored 1:1 box is not at the probe");
        assert!(handles(&d, &ix, &probe, view(1.0), false).is_empty(), "1:1 draws the text where it is stored");
        assert_eq!(handles(&d, &ix, &probe, view(5.0), false), vec![h], "1:5 draws the text over the probe");
        assert_eq!(handles(&d, &ix, &probe, view(10.0), false), vec![h], "1:10 draws it there too");
        assert_eq!(handles(&d, &ix, &probe, view(10.0), false).len(), 1, "the probe visits nearby candidates, not the 512 lines");
        // The same unchanged content and view reuse the index (and its cached displayed boxes).
        assert!(std::sync::Arc::ptr_eq(ix.as_ref().unwrap(), &spatial::index(&d, &Space::Model).unwrap()), "an unchanged drawing reuses its index");
        // A changed object is measured again from a new index: the cached boxes cannot stand.
        d.modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.insert = Vec3::new(50.0, 0.0, 0.0);
            }
        })
        .unwrap();
        let moved = spatial::index(&d, &Space::Model);
        assert!(!std::sync::Arc::ptr_eq(ix.as_ref().unwrap(), moved.as_ref().unwrap()), "an edit builds a new index");
        assert!(handles(&d, &moved, &probe, view(5.0), false).is_empty(), "the moved annotation is no longer over the probe");
        // A hidden annotative object (unsupported scale, ANNOALLVISIBLE 0) has no displayed box.
        let mut hidden = Drawing::new_metric();
        for i in 0..spatial::MIN_INDEXED * 2 {
            far_line(&mut hidden, 1000.0 + i as f64);
        }
        let h = annotative_text(&mut hidden, Vec2::ZERO, vec![cadcraft_doc::AnnoScale::unit()], 0.1);
        hidden.header.set_i64("ANNOALLVISIBLE", 0);
        let hix = spatial::index(&hidden, &Space::Model);
        assert!(!handles(&hidden, &hix, &probe, view(10.0), false).contains(&h), "a hidden annotative object is no candidate");
    }

    /// A drawing whose objects are all annotative must not turn a viewport probe
    /// into a walk of every displayed annotation. The cached displayed boxes are a tree, so a
    /// warm query examines the few boxes near the probe; the same set, in draw order, as measuring every box would give.
    #[test]
    fn an_annotation_heavy_viewport_query_examines_few_boxes() {
        let mut d = Drawing::new_metric();
        let scales =
            vec![cadcraft_doc::AnnoScale::unit(), cadcraft_doc::AnnoScale::new("1:5", 1.0, 5.0), cadcraft_doc::AnnoScale::new("1:10", 1.0, 10.0)];
        let mut last = None;
        for i in 0..spatial::MIN_INDEXED * 2 {
            let h = annotative_text(&mut d, Vec2::new(i as f64 * 100.0, 0.0), scales.clone(), 0.1);
            last = Some(h);
        }
        let h = last.unwrap();
        let ix = spatial::index(&d, &Space::Model);
        assert!(ix.is_some(), "the model is indexed, not scanned");
        let at = (spatial::MIN_INDEXED * 2 - 1) as f64 * 100.0;
        // Inside the 1:5 box of the last text (0.1 paper units high, 2.25 wide at 1:5).
        let probe = Bounds2::new(Vec2::new(at - 1.0, -1.0), Vec2::new(at + 1.0, 1.0));
        let view = PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(5.0));
        for warm in 0..2 {
            assert_eq!(handles(&d, &ix, &probe, view, false), vec![h], "warm query {warm} finds the nearby annotation");
            let examined = ix.as_ref().unwrap().annotative_examined();
            assert!(
                examined > 0 && examined < spatial::MIN_INDEXED / 4,
                "warm query {warm} examines {examined} displayed boxes of {} annotations, not the model",
                spatial::MIN_INDEXED * 2
            );
        }
    }

    /// The merged index candidates are the scan's set in draw order, at every
    /// viewport factor, so a pick through a viewport chooses the same object a scan does.
    #[test]
    fn viewport_candidates_keep_draw_order_and_match_a_scan() {
        let mut d = Drawing::new_metric();
        let mut blk = cadcraft_doc::Block::new("B");
        blk.entities.push(Entity::new(Handle(0x90_0000), EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: 2.0 })));
        d.blocks.insert("B".into(), std::sync::Arc::new(blk));
        let scales =
            vec![cadcraft_doc::AnnoScale::unit(), cadcraft_doc::AnnoScale::new("1:5", 1.0, 5.0), cadcraft_doc::AnnoScale::new("1:10", 1.0, 10.0)];
        for i in 0..320 {
            let x = 100.0 + i as f64 * 3.0;
            let kind = match i % 5 {
                0 => EntityKind::Text(cadcraft_doc::Text {
                    insert: Vec3::new(x, 10.0, 0.0),
                    align_pt: None,
                    height: 0.25,
                    value: "T".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                }),
                1 => EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), insert: Vec3::new(x, 20.0, 0.0), ..Default::default() }),
                _ => EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 25.0, 0.0), b: Vec3::new(x + 2.0, 25.0, 0.0) }),
            };
            let common = if i % 7 == 0 { Common { anno_scales: scales.clone(), ..Common::default() } } else { Common::default() };
            d.add(&Space::Model, common, kind).unwrap();
        }
        let ix = spatial::index(&d, &Space::Model);
        assert!(ix.is_some());
        for factor in [1.0, 5.0, 10.0] {
            let view = PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(factor));
            let mut hits = 0;
            for k in 0..80 {
                let p = Vec2::new(95.0 + f64::from(k) * 9.0, 10.0 + f64::from(k % 3) * 10.0);
                let a = pick_with(&d, &Space::Model, &ix, view, p, 0.5);
                let b = pick_with(&d, &Space::Model, &None, view, p, 0.5);
                assert_eq!(a, b, "factor {factor} at {p:?}");
                hits += usize::from(a.is_some());
            }
            assert!(hits > 0, "the probes reach drawn objects at factor {factor}");
            let probe = Bounds2::new(Vec2::new(90.0, 0.0), Vec2::new(2000.0, 40.0));
            let fwd = handles(&d, &ix, &probe, view, false);
            let mut rev = handles(&d, &ix, &probe, view, true);
            rev.reverse();
            assert_eq!(fwd, rev, "candidates are in draw order, forward and reversed (factor {factor})");
        }
    }

    /// The fields a plain left-baseline text leaves at their defaults.
    fn plain_text() -> cadcraft_doc::Text {
        cadcraft_doc::Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: String::new(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_doc::HAlign::Left,
            valign: cadcraft_doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }
    }

    /// A block with one short line and one MText value placed well below it, its lines spaced far
    /// apart: the renderer draws the lower paragraph past the box the document estimates for the
    /// reference, so the stored box is not where the value is.
    fn widely_spaced_value(d: &mut Drawing) -> (Handle, Bounds2) {
        let mut blk = cadcraft_doc::Block::new("LABEL_BLOCK");
        blk.entities.push(Entity::new(Handle(0x62_0000), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        // The lock gate is open only when the content can show a locked picture; the picture is
        // small and at the origin, so it does not reach the displayed value the test probes.
        let mut common = Common::default();
        common.set_image_position_locked(true);
        blk.entities.push(Entity {
            handle: Handle(0x62_0001),
            common,
            kind: EntityKind::Image(cadcraft_doc::Image {
                insert: Vec3::ZERO,
                u: Vec3::new(0.2, 0.0, 0.0),
                v: Vec3::new(0.0, 0.2, 0.0),
                size: Vec2::new(0.4, 0.4),
                ..Default::default()
            }),
        });
        d.blocks.insert("LABEL_BLOCK".into(), std::sync::Arc::new(blk));
        let mtext = cadcraft_doc::MText {
            background: None,
            insert: Vec3::new(0.0, 6.0, 0.0),
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "A\\PB".into(),
            line_spacing: 4.0,
            line_spacing_exact: false,
            columns: None,
        };
        let value = cadcraft_doc::Attrib {
            tag: "NOTE".into(),
            text: cadcraft_doc::Text {
                insert: Vec3::new(0.0, 6.0, 0.0),
                height: 1.0,
                value: "A\\PB".into(),
                width_factor: 1.0,
                style: "Standard".into(),
                ..plain_text()
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: cadcraft_doc::AttribProps::default(),
            multiline: Some(cadcraft_doc::MultilineAttrib { mtext: mtext.clone(), read_as: "A\\PB".into() }),
            modes: cadcraft_doc::AttribModes::default(),
        };
        let ins = cadcraft_doc::Insert { block: "LABEL_BLOCK".into(), attribs: vec![value], ..Default::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let drawn = cadcraft_render::layout_mtext_entity(d, &mtext).bounds;
        (h, drawn)
    }

    /// A container's displayed text can lie past the box the document stores for it,
    /// so the candidate filter must probe the renderer's own displayed regions — and must not
    /// measure every container on every pointer probe. The envelopes are measured once per view
    /// context and kept with the index; a warm probe reads them back, and a changed text context is
    /// measured again rather than reusing the old box. The scan route composes the same box, so an
    /// indexed space and a small one admit the same candidate.
    #[test]
    fn a_warm_probe_reuses_the_displayed_content_envelopes() {
        let mut d = Drawing::new_metric();
        for i in 0..spatial::MIN_INDEXED * 2 {
            far_line(&mut d, 1000.0 + i as f64);
        }
        let (h, drawn) = widely_spaced_value(&mut d);
        // On the lower displayed paragraph, past the document's estimate of the reference's box.
        let p = Vec2::new(drawn.center().x, drawn.min.y + 0.5);
        let probe = Bounds2::new(p, p).expand(0.01);
        let stored = entity_bounds(&d, d.entity(h).unwrap().as_ref(), 0);
        assert!(!stored.intersects(&probe), "the displayed paragraph is past the stored box: {stored:?}, {p:?}");
        let ix = spatial::index(&d, &Space::Model);
        assert!(ix.is_some(), "the drawing is indexed, not scanned");
        assert_eq!(handles(&d, &ix, &probe, PickView::drawing(), false), vec![h], "the index finds it through the displayed content");
        assert_eq!(ix.as_ref().unwrap().content_measured(), 1, "the cold probe measured the one container");
        assert_eq!(handles(&d, &ix, &probe, PickView::drawing(), false), vec![h]);
        assert_eq!(ix.as_ref().unwrap().content_measured(), 0, "a warm probe reads the cached envelopes back");
        assert_eq!(pick(&d, &Space::Model, p, 0.01), Some(h), "and the exact test hits it there");
        // The scan route, in a small space the index leaves alone, composes the same box.
        let mut small = Drawing::new_metric();
        let (sh, sdrawn) = widely_spaced_value(&mut small);
        assert!(spatial::index(&small, &Space::Model).is_none(), "this space is scanned, not indexed");
        let sp = Vec2::new(sdrawn.center().x, sdrawn.min.y + 0.5);
        assert_eq!(pick(&small, &Space::Model, sp, 0.01), Some(sh), "a scanned space reaches it too");
        // Another text style changes the layout the envelopes stand for: the cached ones cannot.
        d.text_styles.push(cadcraft_doc::TextStyle { name: "WIDE".into(), width_factor: 2.0, ..Default::default() });
        assert_eq!(handles(&d, &ix, &probe, PickView::drawing(), false), vec![h]);
        assert_eq!(ix.as_ref().unwrap().content_measured(), 1, "a changed text context is measured again");
    }

    #[test]
    fn attribute_display_changes_invalidate_content_envelopes() {
        let mut d = Drawing::new_metric();
        for i in 0..spatial::MIN_INDEXED {
            far_line(&mut d, 1000.0 + i as f64);
        }
        let (h, drawn) = widely_spaced_value(&mut d);
        let p = Vec2::new(drawn.center().x, drawn.min.y + 0.5);
        let probe = Bounds2::new(p, p).expand(0.01);
        let ix = spatial::index(&d, &Space::Model);
        assert_eq!(handles(&d, &ix, &probe, PickView::drawing(), false), vec![h]);
        d.header.set_i64("ATTMODE", 0);
        assert!(handles(&d, &ix, &probe, PickView::drawing(), false).is_empty(), "hidden values must not reuse a visible envelope");
        d.header.set_i64("ATTMODE", 1);
        assert_eq!(handles(&d, &ix, &probe, PickView::drawing(), false), vec![h], "visible values regain their envelope");
    }

    /// A fence along a table border takes the table and one beside it does not; a fence along a
    /// drawn text stroke takes nothing, as does one on a frozen or hidden table.
    #[test]
    fn a_fence_along_a_table_border_selects_it() {
        let mut s = crate::Session::new();
        s.execute("table", &serde_json::json!({ "at": [0, 0], "rows": 2, "cols": 2, "cells": [["A1", "B1"], ["C1", "D1"]] })).unwrap();
        let d = s.doc().unwrap();
        let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).expect("a table");
        let EntityKind::Table(t) = &e.kind else { panic!("expected a table") };
        let g = cadcraft_render::table_geometry(d, t);
        let horizontal: Vec<&cadcraft_render::TableLine> = g.lines.iter().filter(|l| (l.a.y - l.b.y).abs() < 1e-9).collect();
        let top = horizontal.iter().max_by(|p, q| p.a.y.total_cmp(&q.a.y)).expect("a top border");
        let (lo, hi) = (top.a.x.min(top.b.x), top.a.x.max(top.b.x));
        let y = top.a.y;
        let fence = [(lo + (hi - lo) * 0.25, y), (lo + (hi - lo) * 0.75, y)];
        assert_eq!(fence_hits_in(d, fence, &[]), 1, "along the top border");
        assert_eq!(fence_hits_in(d, fence.map(|(x, y)| (x, y + 1e-6)), &[]), 0, "beside it");
        // A fence along a straight stroke of the cell text: text is not an edge.
        let text = g.texts.iter().find(|tx| tx.text == "C1").expect("the C1 text");
        let layout = cadcraft_render::layout_table_text(d, text);
        let segment =
            layout.strokes.iter().flat_map(|s| s.windows(2)).max_by(|a, b| a[0].dist(a[1]).total_cmp(&b[0].dist(b[1]))).expect("a text stroke");
        let (from, to) = (segment[0], segment[1]);
        let text_fence = [from + (to - from) * 0.25, from + (to - from) * 0.75];
        let edges = |sizes: &[f64]| {
            let mut out = vec![0.0];
            for s in sizes {
                out.push(out.last().copied().unwrap_or(0.0) + s);
            }
            out
        };
        let (xs, ys) = (edges(&t.col_widths), edges(&t.row_heights));
        let cell = Bounds2::new(
            Vec2::new(t.insert.x + xs.get(text.col).copied().unwrap_or(0.0), t.insert.y - ys.get(text.row + 1).copied().unwrap_or(0.0)),
            Vec2::new(t.insert.x + xs.get(text.col + 1).copied().unwrap_or(0.0), t.insert.y - ys.get(text.row).copied().unwrap_or(0.0)),
        );
        assert!(cell.contains(text_fence[0]) && cell.contains(text_fence[1]), "the stroke is inside cell ({}, {})", text.row, text.col);
        assert_eq!(fence_hits_in(d, [(text_fence[0].x, text_fence[0].y), (text_fence[1].x, text_fence[1].y)], &[]), 0, "along the text stroke");
        let mut hidden = d.clone();
        hidden.modify_entity(e.handle, |e| e.common.layer = "Hidden".into()).unwrap();
        assert_eq!(fence_hits_in(&hidden, fence, &["Hidden"]), 0, "its layer is frozen");
        hidden.modify_entity(e.handle, |e| e.common.visible = false).unwrap();
        assert_eq!(fence_hits_in(&hidden, fence, &[]), 0, "it is hidden");
    }

    /// A fence along an OLE object's frame side takes it, one beside it does not, and the
    /// editing commands' fence, which takes crossings, does not take the side.
    #[test]
    fn a_fence_along_an_ole_frame_edge_selects_it() {
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        let mut d = Drawing::new_metric();
        let ole = EntityKind::Unknown(cadcraft_doc::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0")],
            graphics: Vec::new(),
        });
        d.add(&Space::Model, Common::default(), ole).unwrap();
        assert_eq!(fence_hits_in(&d, [(2.0, 0.0), (8.0, 0.0)], &[]), 1, "along the bottom side");
        assert_eq!(fence_hits_in(&d, [(2.0, 1e-6), (8.0, 1e-6)], &[]), 0, "beside it");
        let fence = [Vec2::new(2.0, 0.0), Vec2::new(8.0, 0.0)];
        assert!(select_fence_crossings_in(&d, &Space::Model, &[], &fence).is_empty(), "along is not a crossing");
    }

    /// An image draws its frame and, without pixels, two diagonals: a fence along either takes
    /// it, and one beside it does not.
    #[test]
    fn a_fence_along_an_image_frame_or_diagonal_selects_it() {
        for pixels in [false, true] {
            let mut d = Drawing::new_metric();
            let image = Image {
                insert: Vec3::ZERO,
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(20.0, 20.0),
                path: if pixels { "a.png".into() } else { "missing.png".into() },
                ..Default::default()
            };
            if pixels {
                d.rasters.insert("a.png", std::sync::Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
            }
            d.add(&Space::Model, Common::default(), EntityKind::Image(image)).unwrap();
            let frame = [(2.0, 0.0), (8.0, 0.0)];
            assert_eq!(fence_hits_in(&d, frame, &[]), 1, "along the frame, pixels {pixels}");
            assert_eq!(fence_hits_in(&d, frame.map(|(x, y)| (x, y + 1e-6)), &[]), 0, "beside the frame, pixels {pixels}");
            if !pixels {
                let diagonal = [(6.0, 6.0), (14.0, 14.0)];
                assert_eq!(fence_hits_in(&d, diagonal, &[]), 1, "along a drawn diagonal");
                assert_eq!(fence_hits_in(&d, diagonal.map(|(x, y)| (x + 1e-6, y)), &[]), 0, "beside the diagonal");
            }
        }
    }

    /// A locked image is selected along its painted boundary, never along the frame or
    /// missing-pixel diagonals that the lock withdraws from selection.
    #[test]
    fn a_fence_along_a_locked_image_takes_the_painted_edge_not_its_frame_or_diagonal() {
        let base = Image { u: Vec3::new(1.0, 0.0, 0.0), v: Vec3::new(0.0, 1.0, 0.0), size: Vec2::new(20.0, 20.0), ..Default::default() };
        let mut d = Drawing::new_metric();
        d.header.set_i64("IMAGEFRAME", 1);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        let image = Image { clipping: true, clip: vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)], ..base.clone() };
        let h = d.add(&Space::Model, common, EntityKind::Image(image.clone())).unwrap();
        // The frame side cut away by the clip still selects the unlocked picture, not the locked one.
        assert_eq!(
            select_fence(&d, &Space::Model, &[Vec2::new(12.0, 0.0), Vec2::new(18.0, 0.0)]),
            Vec::<Handle>::new(),
            "locked: cut-away frame side is no target"
        );
        let mut unlocked_d = d.clone();
        unlocked_d.model.modify(h, |e| e.common.set_image_position_locked(false));
        assert_eq!(
            select_fence(&unlocked_d, &Space::Model, &[Vec2::new(12.0, 0.0), Vec2::new(18.0, 0.0)]).len(),
            1,
            "unlocked control follows the drawn frame"
        );
        // A painted clip edge selects the locked picture when the fence runs along it.
        let painted = crate::image_lock::visible_edge_polylines(&image).0;
        let segment = painted.iter().flat_map(|pl| pl.windows(2)).find_map(|w| {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { return None };
            let mid = (*a + *b) / 2.0;
            let on_frame = mid.x.abs() < 1e-6 || (mid.x - 20.0).abs() < 1e-6 || mid.y.abs() < 1e-6 || (mid.y - 20.0).abs() < 1e-6;
            (!on_frame).then(|| Line::new(*a, *b))
        });
        let edge = segment.expect("the clip boundary has an inner edge");
        let mid = edge.a.mid(edge.b);
        let half = (edge.b - edge.a) * 0.25;
        assert!(select_fence(&d, &Space::Model, &[mid - half, mid + half]).contains(&h), "locked painted clip edge is a fence target");
        // The missing-image diagonal marker is not painted pixels: an unlocked picture takes it,
        // the locked one does not.
        let mut missing = Drawing::new_metric();
        missing.header.set_i64("IMAGEFRAME", 0);
        let mut locked = Common::default();
        locked.set_image_position_locked(true);
        let hm = missing.add(&Space::Model, locked, EntityKind::Image(base.clone())).unwrap();
        let diagonal = [Vec2::new(6.0, 6.0), Vec2::new(14.0, 14.0)];
        assert!(select_fence(&missing, &Space::Model, &diagonal).is_empty(), "a locked missing-image diagonal is not a target");
        missing.model.modify(hm, |e| e.common.set_image_position_locked(false));
        assert_eq!(select_fence(&missing, &Space::Model, &diagonal).len(), 1, "the unlocked missing-image diagonal remains drawn");
    }

    /// A clipped image still draws its whole frame: a fence along a frame side the clip cuts away
    /// takes it, and one beside it does not.
    #[test]
    fn a_fence_along_the_frame_of_a_clipped_image_selects_it() {
        let mut d = Drawing::new_metric();
        d.rasters.insert("a.png", std::sync::Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
        let image = Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(20.0, 20.0),
            path: "a.png".into(),
            clip: vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)],
            clipping: true,
            ..Default::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Image(image)).unwrap();
        assert_eq!(fence_hits_in(&d, [(2.0, 0.0), (8.0, 0.0)], &[]), 1, "along the cut-away bottom side");
        assert_eq!(fence_hits_in(&d, [(2.0, 1e-6), (8.0, 1e-6)], &[]), 0, "beside it");
    }

    /// A fence along a ray or xline takes only the drawn part: behind a ray's base or touching it
    /// at one point takes nothing, a fence across an xline's base takes it, and so does one
    /// along a sloped xline far from its base.
    #[test]
    fn a_fence_along_a_ray_or_xline_selects_only_what_is_drawn() {
        let of = |r: RayLine, make: fn(RayLine) -> EntityKind| {
            let mut d = Drawing::new_metric();
            d.add(&Space::Model, Common::default(), make(r)).unwrap();
            d
        };
        let line = RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0) };
        let ray = of(line.clone(), EntityKind::Ray);
        assert_eq!(fence_hits_in(&ray, [(2.0, 0.0), (8.0, 0.0)], &[]), 1, "along the ray");
        assert_eq!(fence_hits_in(&ray, [(2.0, 1e-6), (8.0, 1e-6)], &[]), 0, "beside it");
        assert_eq!(fence_hits_in(&ray, [(-8.0, 0.0), (-2.0, 0.0)], &[]), 0, "behind its start");
        assert_eq!(fence_hits_in(&ray, [(-5.0, 0.0), (0.0, 0.0)], &[]), 0, "only its start in common");
        assert_eq!(fence_hits_in(&ray, [(5.0, -1.0), (5.0, 1.0)], &[]), 1, "across it");
        let xline = of(line.clone(), EntityKind::XLine);
        assert_eq!(fence_hits_in(&xline, [(2.0, 0.0), (8.0, 0.0)], &[]), 1, "along it ahead of the base");
        assert_eq!(fence_hits_in(&xline, [(-8.0, 0.0), (-2.0, 0.0)], &[]), 1, "along it behind the base");
        assert_eq!(fence_hits_in(&xline, [(-8.0, 0.0), (8.0, 0.0)], &[]), 1, "through the base point");
        assert_eq!(fence_hits_in(&xline, [(2.0, 1e-6), (8.0, 1e-6)], &[]), 0, "beside it");
        assert_eq!(fence_hits_in(&xline, [(0.0, -1.0), (0.0, 1.0)], &[]), 1, "across the base point");
        for d in [&ray, &xline] {
            let fence = [Vec2::new(2.0, 0.0), Vec2::new(8.0, 0.0)];
            assert!(select_fence_crossings_in(d, &Space::Model, &[], &fence).is_empty(), "along is not a crossing");
        }
        let base = Vec2::new(500_000.0, 6_250_000.0);
        let far = RayLine { base: Vec3::new(base.x, base.y, 0.0), dir: Vec3::new(3.0, 1.0, 0.0) };
        let far_xline = of(far, EntityKind::XLine);
        let at = |t: f64| base + Vec2::new(3.0, 1.0) * t;
        let fence = [(at(316.0).x, at(316.0).y), (at(632.0).x, at(632.0).y)];
        assert_eq!(fence_hits_in(&far_xline, fence, &[]), 1, "along a sloped xline far from its base");
        let n = Vec2::new(-1.0, 3.0).normalized() * 1e-6;
        assert_eq!(fence_hits_in(&far_xline, fence.map(|(x, y)| (x + n.x, y + n.y)), &[]), 0, "beside it");
    }

    /// A pattern hatch of the square `lo`..`hi`, as ANSI31 draws it.
    fn ansi31_square(lo: f64, hi: f64) -> Drawing {
        let vertices = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)].iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect();
        let hatch = Hatch {
            pattern: "ANSI31".into(),
            solid: false,
            loops: vec![HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        };
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        d
    }

    /// The polylines a build of the only object in `d` draws.
    fn drawn(d: &Drawing, fill: bool) -> Vec<Vec<Vec2>> {
        let e = d.model.iter().next().unwrap();
        let list = cadcraft_render::build_entities(
            d,
            std::iter::once(&**e),
            &cadcraft_render::Options { tolerance: 0.005, text: false, fill, ..Default::default() },
        );
        list.prims.iter().map(|p| list.points(p).to_vec()).collect()
    }

    /// A fence along a hatch's pattern stroke takes the hatch, one between two strokes does not,
    /// and one along the boundary does.
    #[test]
    fn a_fence_along_a_hatch_pattern_line_selects_it() {
        let d = ansi31_square(0.0, 10.0);
        let strokes: Vec<Vec<Vec2>> = drawn(&d, false).into_iter().filter(|p| p.len() >= 2).collect();
        let longest = strokes
            .iter()
            .max_by(|p, q| {
                let len = |s: &&Vec<Vec2>| s.first().zip(s.last()).map_or(0.0, |(a, b)| a.dist(*b));
                len(p).total_cmp(&len(q))
            })
            .expect("a pattern stroke");
        let (p0, p1) = (longest[0], longest[longest.len() - 1]);
        let dir = (p1 - p0).normalized();
        let normal = Vec2::new(-dir.y, dir.x);
        let (from, to) = (p0 + (p1 - p0) * 0.25, p0 + (p1 - p0) * 0.75);
        assert_eq!(fence_hits_in(&d, [(from.x, from.y), (to.x, to.y)], &[]), 1, "along a pattern stroke");
        let beside = [(from.x + normal.x * 1e-6, from.y + normal.y * 1e-6), (to.x + normal.x * 1e-6, to.y + normal.y * 1e-6)];
        assert_eq!(fence_hits_in(&d, beside, &[]), 0, "beside it");
        assert!(select_fence_crossings_in(&d, &Space::Model, &[], &[from, to]).is_empty(), "along is not a crossing");
        let c0 = normal.dot(p0);
        let next = strokes
            .iter()
            .filter_map(|s| {
                let c = normal.dot(s[0]);
                ((c - c0).abs() > 1e-9).then_some(c)
            })
            .min_by(|p, q| (p - c0).abs().total_cmp(&(q - c0).abs()))
            .expect("a neighbouring stroke");
        let mid = (from + to) / 2.0 + normal * ((next - c0) / 2.0);
        let half = (to - from) / 2.0;
        assert_eq!(fence_hits_in(&d, [(mid.x - half.x, mid.y - half.y), (mid.x + half.x, mid.y + half.y)], &[]), 0, "between two strokes");
        assert_eq!(fence_hits_in(&d, [(2.0, 0.0), (8.0, 0.0)], &[]), 1, "along the boundary");
    }
}

#[cfg(test)]
mod solid_interior_tests {
    use super::*;

    fn face(kind: bool, triangular: bool) -> Entity {
        let a = Vec2::new(0.0, 0.0).to3(0.0);
        let b = Vec2::new(10.0, 0.0).to3(0.0);
        let c = Vec2::new(0.0, 10.0).to3(0.0);
        let d = if triangular { c } else { Vec2::new(10.0, 10.0).to3(0.0) };
        let solid = cadcraft_doc::Solid { corners: [a, b, c, d] };
        Entity::new(Handle(256), if kind { EntityKind::Solid(solid) } else { EntityKind::Trace(solid) })
    }

    #[test]
    fn crossing_window_inside_solid_and_trace_selects_fill() {
        let inside = Bounds2::new(Vec2::new(4.0, 4.0), Vec2::new(6.0, 6.0));
        for solid in [true, false] {
            let mut d = Drawing::default();
            let e = face(solid, false);
            assert!(in_window(&d, &e, None, &inside, true, 0.01));
            assert!(!in_window(&d, &e, None, &inside, false, 0.01));
            d.model.push(e);
            assert_eq!(select_window(&d, &Space::Model, inside, true), vec![Handle(256)]);
            assert!(select_window(&d, &Space::Model, inside, false).is_empty());
        }
    }

    #[test]
    fn crossing_window_in_triangular_bbox_but_outside_fill_does_not_select() {
        let d = Drawing::default();
        let e = face(true, true);
        let empty = Bounds2::new(Vec2::new(7.0, 7.0), Vec2::new(8.0, 8.0));
        assert!(!in_window(&d, &e, None, &empty, true, 0.01));
        let inside = Bounds2::new(Vec2::new(3.0, 3.0), Vec2::new(4.0, 4.0));
        assert!(in_window(&d, &e, None, &inside, true, 0.01));
    }

    #[test]
    fn pick_in_triangular_bbox_but_outside_fill_does_not_select() {
        let mut d = Drawing::default();
        d.model.push(face(true, true));
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.25);
        // The empty corner of the bounding rectangle, 5.66 from the hypotenuse.
        assert_eq!(at(9.0, 9.0), None);
        // Inside the fill, farther than the aperture from every edge.
        assert_eq!(at(2.0, 2.0), Some(Handle(256)));
        // Outside the fill but within the aperture of the hypotenuse.
        assert_eq!(at(5.1, 5.1), Some(Handle(256)));
    }

    #[test]
    fn a_notched_window_cannot_select_through_filled_text() {
        use cadcraft_doc::Common;
        use cadcraft_geom::Vec3;
        // Only a TrueType glyph is filled; with no system font there is no filled text to test.
        let Some(family) =
            ["Arial", "Helvetica", "DejaVuSans", "Verdana", "LiberationSans-Regular"].into_iter().find(|n| cadcraft_fonts::ttf::find(n).is_some())
        else {
            eprintln!("no system TrueType font; the filled-text control is skipped");
            return;
        };
        let mut d = Drawing::new_metric();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "FILLED_TEXT".into(), font: family.into(), ..Default::default() });
        d.header.set_i64("TEXTFILL", 1);
        let mut block = cadcraft_doc::Block::new("TTEXT");
        block.entities.push(Entity {
            handle: Handle(0x8B0001),
            common: Common::default(),
            kind: EntityKind::Text(cadcraft_doc::Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 8.0,
                value: "A".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "FILLED_TEXT".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            }),
        });
        let mut common = Common::default();
        common.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(0x8B0002),
            common,
            kind: EntityKind::Image(cadcraft_doc::Image {
                insert: Vec3::new(20.0, 0.0, 0.0),
                u: Vec3::new(2.0, 0.0, 0.0),
                v: Vec3::new(0.0, 2.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..cadcraft_doc::Image::default()
            }),
        });
        d.blocks.insert("TTEXT".into(), std::sync::Arc::new(block));
        let h = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TTEXT".into(), ..Default::default() }))
            .unwrap();
        let list = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
        let Some(tri) = list
            .prims
            .iter()
            .filter(|p| matches!(p.kind, cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask))
            .flat_map(|p| list.points(p).chunks(3))
            .find(|t| t.len() == 3)
            .map(|t| [t[0], t[1], t[2]])
        else {
            eprintln!("the font drew no filled triangle; the filled-text control is skipped");
            return;
        };
        let c = (tri[0] + tri[1] + tri[2]) / 3.0;
        // One unit past the centroid, so the centroid is strictly outside the window's notch.
        let nx = (c.x + 1.0).clamp(2.0, 12.0);
        let notched = vec![
            Vec2::new(-1.0, -1.0),
            Vec2::new(31.0, -1.0),
            Vec2::new(31.0, 13.0),
            Vec2::new(-1.0, 13.0),
            Vec2::new(-1.0, c.y + 1.0),
            Vec2::new(nx, c.y + 1.0),
            Vec2::new(nx, c.y - 1.0),
            Vec2::new(-1.0, c.y - 1.0),
        ];
        assert!(!point_in_polygon(&notched, c), "the notch excludes the filled glyph's centroid");
        let probe = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(31.0, 13.0));
        assert!(crate::image_lock::bounds_blocked(&d, d.entity(h).unwrap(), &probe, &[]), "the locked picture withdraws the box");
        assert!(select_polygon(&d, &Space::Model, &notched, false).is_empty(), "the notch cuts into filled triangles");
        let enclosing = vec![
            Vec2::new(-1.0, -1.0),
            Vec2::new(31.0, -1.0),
            Vec2::new(31.0, 12.0),
            Vec2::new(2.0, 12.0),
            Vec2::new(2.0, 14.0),
            Vec2::new(-1.0, 14.0),
        ];
        assert_eq!(select_polygon(&d, &Space::Model, &enclosing, false), vec![h], "a concave window whose notch is above all filled text selects");
    }
}

#[cfg(test)]
mod hatch_pattern_pick_tests {
    use super::*;
    use cadcraft_doc::{Common, Hatch, HatchLoop};
    use cadcraft_geom::{PolyVertex, Vec3};

    fn square(lo: f64, hi: f64, outer: bool) -> HatchLoop {
        let vertices = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)].iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
        HatchLoop { vertices, outer, boundary_flags: None, sources: Vec::new() }
    }

    fn ansi31_hatch(loops: Vec<HatchLoop>) -> Drawing {
        let mut d = Drawing::new_metric();
        let hatch = Hatch {
            pattern: "ANSI31".into(),
            solid: false,
            loops,
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        d
    }

    #[test]
    fn pattern_hatch_is_picked_on_a_visible_stroke() {
        let d = ansi31_hatch(vec![square(0.0, 10.0, true)]);
        // The ANSI31 diagonal passes through the middle of the square.
        assert!(pick(&d, &Space::Model, Vec2::new(5.0, 5.0), 0.05).is_some());
        // The boundary is still pickable and a point outside is not.
        assert!(pick(&d, &Space::Model, Vec2::new(5.0, 0.0), 0.05).is_some());
        assert!(pick(&d, &Space::Model, Vec2::new(15.0, 5.0), 0.05).is_none());
    }

    #[test]
    fn pattern_hatch_island_stays_empty() {
        // The diagonal is clipped to [0,0]-[4,4] and [6,6]-[10,10] around the island.
        let d = ansi31_hatch(vec![square(0.0, 10.0, true), square(4.0, 6.0, false)]);
        assert!(pick(&d, &Space::Model, Vec2::new(1.0, 1.0), 0.05).is_some());
        assert!(pick(&d, &Space::Model, Vec2::new(5.0, 5.0), 0.05).is_none());
    }

    fn solid_hatch(loops: Vec<HatchLoop>, style: u8) -> Drawing {
        let mut d = Drawing::new_metric();
        let hatch = Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops,
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        d
    }

    #[test]
    fn solid_hatch_is_picked_inside_its_fill_not_its_bounding_rectangle() {
        let tri = HatchLoop {
            vertices: [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)].iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect(),
            outer: true,
            boundary_flags: None,
            sources: Vec::new(),
        };
        let d = solid_hatch(vec![tri], 0);
        // The empty corner of the bounding rectangle, 5.66 from the hypotenuse.
        assert!(pick(&d, &Space::Model, Vec2::new(9.0, 9.0), 0.25).is_none());
        assert!(pick(&d, &Space::Model, Vec2::new(2.0, 2.0), 0.25).is_some());
        // Outside the fill but within the aperture of the hypotenuse.
        assert!(pick(&d, &Space::Model, Vec2::new(5.1, 5.1), 0.25).is_some());
    }

    #[test]
    fn solid_hatch_island_follows_the_island_style() {
        let loops = || vec![square(0.0, 10.0, true), square(4.0, 6.0, false)];
        // Normal style leaves the island empty, as it is drawn.
        let d = solid_hatch(loops(), 0);
        assert!(pick(&d, &Space::Model, Vec2::new(5.0, 5.0), 0.05).is_none());
        assert!(pick(&d, &Space::Model, Vec2::new(2.0, 2.0), 0.05).is_some());
        // Ignore style fills over the island.
        let d = solid_hatch(loops(), 2);
        assert!(pick(&d, &Space::Model, Vec2::new(5.0, 5.0), 0.05).is_some());
    }

    /// A window around everything a blank multileader draws (its geometry and its text frame)
    /// selects it, at either annotation scale: the stored insertion points snap offers do not
    /// widen the box a window has to contain (#2810).
    #[test]
    fn window_around_a_blank_multileader_still_selects_it() {
        use cadcraft_geom::Vec3;
        for scale in ["1:2", "2:1"] {
            let mut s = crate::Session::new();
            let r = s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [20, 0]], "text": "   " })).unwrap();
            let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
            let d = s.doc_mut().unwrap();
            d.header.set_str("CANNOSCALE", scale);
            let sc = d.anno_scale(scale).cloned().unwrap();
            d.modify_entity(h, |e| {
                e.common.anno_scales = vec![sc];
                let EntityKind::MLeader(m) = &mut e.kind else { return };
                let landing = m.landing;
                if let Some(t) = m.text.as_mut() {
                    t.insert = landing + Vec3::new(6.0, 0.0, 0.0);
                    t.width = 4.0;
                    t.height = 2.0;
                    t.attach = 1;
                    t.rotation = 0.0;
                }
            })
            .unwrap();
            let d = &*d;
            let e = d.entity(h).unwrap();
            let frame = blank_mtext_box(d, e).expect("a blank multileader has a frame");
            let bx = entity_bounds(d, e, 0).union(&frame).expand(0.01);
            assert!(select_window(d, &Space::Model, bx, false).contains(&h), "scale {scale}");
        }
    }
    #[test]
    fn a_partly_covered_unlocked_reference_builds_no_proof() {
        // A window that only partly covers a reference with no locked picture takes the ordinary
        // lock answer and must not build the whole renderer proof.
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("SAMPLE_NOPROOF");
        block.entities.push(Entity::new(
            Handle(0x900),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(10.0, 0.0, 0.0) }),
        ));
        d.blocks.insert("SAMPLE_NOPROOF".into(), std::sync::Arc::new(block));
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(cadcraft_doc::Insert { block: "SAMPLE_NOPROOF".into(), ..cadcraft_doc::Insert::default() }),
        )
        .unwrap();
        let before = window_proofs();
        let bx = Bounds2::new(Vec2::new(0.5, 0.5), Vec2::new(2.0, 2.0));
        assert!(select_window(&d, &Space::Model, bx, false).is_empty(), "a partly covered reference is not selected");
        assert_eq!(window_proofs(), before, "no whole-window proof is built");
    }

    #[test]
    fn a_window_that_does_not_enclose_an_unlocked_reference_measures_no_content() {
        // A block with no locked picture takes the ordinary window test, which reads its box. A
        // window it does not enclose must not measure any displayed content.
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("SAMPLE_NOWIDEN");
        block.entities.push(Entity::new(
            Handle(0x900),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(10.0, 0.0, 0.0) }),
        ));
        d.blocks.insert("SAMPLE_NOWIDEN".into(), std::sync::Arc::new(block));
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(cadcraft_doc::Insert { block: "SAMPLE_NOWIDEN".into(), ..cadcraft_doc::Insert::default() }),
        )
        .unwrap();
        let before = window_content_measures();
        // Meets the reference's stored box (x 0..10) but does not enclose it.
        let bx = Bounds2::new(Vec2::new(5.0, -1.0), Vec2::new(7.0, 1.0));
        assert!(select_window(&d, &Space::Model, bx, false).is_empty(), "a window over a reference it does not enclose selects nothing");
        assert_eq!(window_content_measures(), before, "the stored-box answer needs no displayed-content measurement");
    }

    #[test]
    fn a_segment_between_two_window_vertices_cannot_run_through_a_notch() {
        // The chord (0,6)-(6,4) has both ends on the concave window's boundary and crosses the
        // notch outside it. Testing only the endpoints (and ignoring touches at them) accepts it;
        // the interval test must refuse.
        let poly = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 6.0),
            Vec2::new(6.0, 6.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(0.0, 4.0),
        ];
        assert!(!drawing_inside_polygon(&poly, &[vec![Vec2::new(0.0, 6.0), Vec2::new(6.0, 4.0)]]), "the notch chord is outside");
        assert!(drawing_inside_polygon(&poly, &[vec![Vec2::new(1.0, 8.0), Vec2::new(9.0, 9.0)]]), "a segment inside stays inside");
    }

    /// A slanted window edge's bounding box can cover many fills that the edge
    /// itself runs far from. A fill under such a box pays one box test per window edge, not the
    /// edge's full per-edge scan and probe work.
    #[test]
    fn a_slanted_edge_skips_a_fill_its_box_covers_but_it_runs_far_from() {
        // The diagonal from (-1000,-1000) to (1000,1000) has the whole square as its bounding
        // box. A fill near the opposite corner (-900, 900) lies inside that box but about 1,273
        // units from the edge's own segment.
        let window = [Vec2::new(-1000.0, -1000.0), Vec2::new(1000.0, 1000.0), Vec2::new(-1000.0, 1000.0)];
        let tri = [Vec2::new(-901.0, 900.0), Vec2::new(-899.0, 900.0), Vec2::new(-900.0, 901.0)];
        let mut sides = PolygonProof::new(&window);
        let mut ruled = PolygonProof::new(&window);
        for _ in 0..10_000 {
            assert!(sides.part(&tri, true));
            assert!(ruled.part(&tri, true));
            assert!(ruled.no_area_outside(&tri), "a fill far from the slanted edge cannot be outside it");
        }
        assert!(
            ruled.work <= sides.work + 10_000 * 6,
            "the edge rule adds {} units over the side tests for 10,000 fills under the slanted edge's box",
            ruled.work - sides.work
        );
        assert!(ruled.cuts.is_none(), "a fill far from the slanted edge never builds the window's cuts");
    }

    /// A fill triangle far from every window edge costs one bounding-box test per
    /// window edge on top of the side tests; the edge rule never builds the window's own cuts or
    /// probes a piece for it.
    #[test]
    fn a_far_fill_triangle_costs_only_a_box_test_each() {
        // A window 2,000 units across whose edges are far from a small fill triangle at the origin.
        let window =
            [Vec2::new(-1000.0, -1000.0), Vec2::new(1000.0, -1000.0), Vec2::new(1000.0, 1000.0), Vec2::new(0.0, 999.0), Vec2::new(-1000.0, 1000.0)];
        let tri = [Vec2::new(0.0, 0.0), Vec2::new(0.001, 0.0), Vec2::new(0.0, 0.001)];
        let mut sides = PolygonProof::new(&window);
        let mut ruled = PolygonProof::new(&window);
        for _ in 0..10_000 {
            assert!(sides.part(&tri, true));
            assert!(ruled.part(&tri, true));
            assert!(ruled.no_area_outside(&tri), "a fill far from every window edge cannot be outside it");
        }
        assert!(
            ruled.work <= sides.work + 10_000 * 8,
            "the edge rule adds {} units over the side tests for 10,000 far triangles",
            ruled.work - sides.work
        );
        assert!(ruled.cuts.is_none(), "a fill far from every window edge never builds the window's cuts");
    }

    /// The rule refuses a hole the window's own outline makes inside a filled
    /// rectangle even though every side and vertex of the rectangle tests inside, and it accepts
    /// the same rectangle when the window holds all of it.
    #[test]
    fn the_edge_rule_refuses_a_hole_inside_a_filled_rectangle() {
        // The outer rectangle (-3,-1)..(13,5) with the diamond (0,2),(4,4),(8,2),(4,0) as a hole,
        // reached by a slit at y = 2: every diamond corner lies on the filled rectangle.
        let window = [
            Vec2::new(-3.0, -1.0),
            Vec2::new(13.0, -1.0),
            Vec2::new(13.0, 5.0),
            Vec2::new(-3.0, 5.0),
            Vec2::new(-3.0, 2.0),
            Vec2::new(0.0, 2.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(8.0, 2.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 2.0),
            Vec2::new(-3.0, 2.0),
        ];
        let rect = [Vec2::new(0.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(8.0, 4.0), Vec2::new(0.0, 4.0)];
        let mut proof = PolygonProof::new(&window);
        assert!(proof.part(&rect, true), "every filled side tests inside");
        assert!(!proof.no_area_outside(&rect), "half the rectangle lies in the window's hole");
        // A rectangle the window holds, away from the diamond hole, is accepted.
        let mut enclosing = PolygonProof::new(&window);
        let held = [Vec2::new(9.0, 0.0), Vec2::new(12.0, 0.0), Vec2::new(12.0, 3.0), Vec2::new(9.0, 3.0)];
        assert!(enclosing.part(&held, true));
        assert!(enclosing.no_area_outside(&held), "the window holds this rectangle, so its area is not outside");
    }

    /// A window hole that only touches a filled corner leaves no paint
    /// outside, so the rule must not refuse it. The slit to the hole runs along the fill's right
    /// side, which must stay inside the window on both of its sides.
    #[test]
    fn a_hole_that_only_touches_the_fill_corner_does_not_refuse() {
        let window = [
            Vec2::new(-3.0, -1.0),
            Vec2::new(7.0, -1.0),
            Vec2::new(7.0, 5.0),
            Vec2::new(-3.0, 5.0),
            Vec2::new(-3.0, 2.0),
            Vec2::new(4.0, 2.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.5, 4.0),
            Vec2::new(4.5, 4.5),
            Vec2::new(4.0, 4.5),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 2.0),
            Vec2::new(-3.0, 2.0),
        ];
        let fill = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)];
        assert!(!cadcraft_geom::point_in_polygon(&window, Vec2::new(4.25, 4.25)), "the hole is outside the window");
        assert!(cadcraft_geom::point_in_polygon(&window, Vec2::new(2.0, 3.0)), "the fill's inside is inside the window");
        let mut proof = PolygonProof::new(&window);
        assert!(proof.part(&fill, true));
        assert!(proof.no_area_outside(&fill), "a hole that only touches the fill's corner leaves no paint outside");
    }

    /// A notch only 1e-4 units wide is still far wider than the probe
    /// distance, so the rule must find the paint it leaves outside.
    #[test]
    fn a_thin_notch_through_the_fill_still_refuses() {
        let window = [
            Vec2::new(-3.0, -1.0),
            Vec2::new(9.0, -1.0),
            Vec2::new(9.0, 5.0),
            Vec2::new(1.0, 5.0),
            Vec2::new(1.0, 3.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0001, 1.0),
            Vec2::new(1.0001, 3.0),
            Vec2::new(1.0, 3.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 5.0),
            Vec2::new(-3.0, 5.0),
        ];
        let fill = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)];
        assert!(proof_part_inside(&window, &fill), "every filled side tests inside the window");
        let mut proof = PolygonProof::new(&window);
        assert!(!proof.no_area_outside(&fill), "the 1e-4-wide notch leaves half the fill inside its hole");
    }

    /// A hostile window whose edges overlap each other past the cut memory bound
    /// refuses instead of keeping an unbounded list of cut parameters.
    #[test]
    fn a_hostile_self_overlapping_window_is_bounded() {
        // 600 vertices alternating between (0,0) and (1,0): every edge lies on the same segment, so
        // every pair yields two overlap ends. 600 edges give 179,700 pairs and about 719,000 cut
        // parameters, past the 262,144-parameter memory bound.
        let n = 600usize;
        let mut poly = Vec::with_capacity(n);
        for k in 0..n {
            poly.push(Vec2::new(if k % 2 == 0 { 0.0 } else { 1.0 }, 0.0));
        }
        let mut work = 0usize;
        assert!(window_edge_cuts(&poly, &mut work).is_none(), "past the cut memory bound the proof refuses rather than growing without bound");
        assert!(work > 0, "the refusal was charged to the shared allowance");
        assert!(work <= MAX_WINDOW_PROOF, "the memory refusal alone stays inside the work allowance");
    }

    /// `part` for a canvas, kept separate so the two self-break tests read as behaviour, not setup.
    #[cfg(test)]
    fn proof_part_inside(window: &[Vec2], fill: &[Vec2]) -> bool {
        PolygonProof::new(window).part(fill, true)
    }

    /// A slanted octagon that passes the proof: simple, strictly convex, one turn direction.
    fn convex_octagon() -> Vec<Vec2> {
        let (hi, top) = (100.0, 90.0);
        let (cx, cy) = ((hi - 4.0) / 2.0, (top - 4.0) / 2.0);
        vec![
            Vec2::new(-hi, cy - 1.0),
            Vec2::new(-hi / 2.0, -top),
            Vec2::new(cx, -top - 3.0),
            Vec2::new(hi * 1.5, -top / 2.0 - 3.0),
            Vec2::new(hi * 2.0, cy + 1.0),
            Vec2::new(hi * 1.4, top * 1.7),
            Vec2::new(cx + 1.0, top * 2.0),
            Vec2::new(-hi / 2.0 - 1.0, top * 1.5),
        ]
    }

    fn proved(poly: &[Vec2]) -> bool {
        window_convex(poly).proved
    }

    /// The convex fill path is taken only for a window proved simple and strictly convex; every
    /// shape that could fool a turn-direction test falls back to the full edge and hole proof.
    #[test]
    fn only_a_proved_simple_convex_window_takes_the_fill_path() {
        let octagon = convex_octagon();
        assert!(proved(&octagon), "the slanted octagon is convex");
        // The same ring the other way round is convex too.
        let mut reversed = octagon.clone();
        reversed.reverse();
        assert!(proved(&reversed), "winding direction alone does not decide convexity");
        // A triangle is convex.
        assert!(proved(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]));
        // A star has five crossings even though its turn direction is consistent.
        let star: Vec<Vec2> = (0..5)
            .map(|k| {
                let a = std::f64::consts::FRAC_PI_2 + (k as f64) * 4.0 * std::f64::consts::PI / 5.0;
                Vec2::new(4.0 + 1.5 * a.cos(), 2.0 + 1.5 * a.sin())
            })
            .collect();
        assert!(!proved(&star), "a star is not simple");
        // A notch: turns change direction.
        assert!(!proved(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(5.0, 5.0), Vec2::new(0.0, 10.0),]));
        // Repeated winding: the same square traversed twice.
        assert!(!proved(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ]));
        // A keyhole/slit: two edges overlap along the corridor.
        assert!(!proved(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(5.0, 10.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(4.0, 5.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(5.0, 4.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(5.0, 10.0),
            Vec2::new(0.0, 10.0),
        ]));
        // Two non-adjacent edges that touch at a point.
        assert!(!proved(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
        ]));
        // Overlapping edges: a flat zero-area ring.
        assert!(!proved(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0)]));
        // A collinear point on a side: the turn there has no certain direction.
        assert!(!proved(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(5.0, 10.0), Vec2::new(0.0, 10.0),]));
        // NaN and an oversized window never take the fast path.
        assert!(!proved(&[Vec2::new(0.0, 0.0), Vec2::new(f64::NAN, 0.0), Vec2::new(0.0, 10.0)]));
        let regular: Vec<Vec2> = (0..=MAX_CONVEX_VERTICES)
            .map(|k| {
                let a = k as f64 * std::f64::consts::TAU / MAX_CONVEX_VERTICES as f64;
                Vec2::new(1000.0 * a.cos(), 1000.0 * a.sin())
            })
            .collect();
        assert!(regular.len() > MAX_CONVEX_VERTICES, "the fixture is oversized");
        assert!(!proved(&regular), "an oversized window keeps the full proof");
    }

    #[test]
    fn a_long_segment_cannot_cross_a_short_notch_in_an_enclosure_proof() {
        let ends = [-1e13, 1e13];
        let window = [
            Vec2::new(-2e13, -4.0),
            Vec2::new(2e13, -4.0),
            Vec2::new(2e13, 4.0),
            Vec2::new(1.0, 4.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(-1.0, -1.0),
            Vec2::new(-1.0, 4.0),
            Vec2::new(-2e13, 4.0),
        ];
        assert!(!segment_inside_polygon(&window, Vec2::new(ends[0], 0.0), Vec2::new(ends[1], 0.0), &mut 0));
        assert!(segment_inside_polygon(&window, Vec2::new(ends[0], -2.0), Vec2::new(ends[1], -2.0), &mut 0));
    }

    /// A fill triangle takes three vertex tests only when the window's proof is convex; one vertex
    /// outside still refuses, and a non-convex window keeps the full part test.
    #[test]
    fn a_convex_window_tests_a_fill_triangles_vertices_only() {
        let octagon = convex_octagon();
        let convex = window_convex(&octagon);
        assert!(convex.proved);
        let mut proof = PolygonProof::new_with(&octagon, convex);
        let inside = [Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 2.0)];
        assert_eq!(proof.convex_triangle(&inside), Some(true), "the vertices are all inside");
        let outside = [Vec2::new(-1.0, 1.0), Vec2::new(200.0, 1.0), Vec2::new(0.0, 2.0)];
        assert_eq!(proof.convex_triangle(&outside), Some(false), "a vertex outside refuses the whole triangle");
        // A concave window has no fast path: the caller must run the full part and hole proof.
        let notch = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(5.0, 5.0), Vec2::new(0.0, 10.0)];
        let mut concave = PolygonProof::new_with(&notch, window_convex(&notch));
        assert_eq!(concave.convex_triangle(&inside), None);
    }

    /// the slanted 60,000-square window proves one convex window, tests 120,000 fill
    /// triangles by their three vertices, and stays inside the unchanged allowance.
    #[test]
    fn sixty_thousand_filled_squares_in_a_slanted_window_stay_within_the_allowance() {
        use cadcraft_doc::{Common, Entity, EntityKind, Handle, Insert, Solid};
        use cadcraft_geom::Vec3;
        let count = 60_000usize;
        let side = (count as f64).sqrt().ceil() as usize;
        let mut b = cadcraft_doc::Block::new("FILLED_SQUARES_BLOCK");
        let mut common = Common::default();
        common.set_image_position_locked(true);
        b.entities.push(Entity {
            handle: Handle(0x900001),
            common,
            kind: EntityKind::Image(cadcraft_doc::Image {
                insert: Vec3::ZERO,
                u: Vec3::new(2.0, 0.0, 0.0),
                v: Vec3::new(0.0, 2.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        for n in 0..count {
            let (x, y) = (10.0 + (n % side) as f64 * 2.0, (n / side) as f64 * 2.0);
            b.entities.push(Entity::new(
                Handle(0xa00000 + n as u64),
                EntityKind::Solid(Solid {
                    corners: [Vec3::new(x, y, 0.0), Vec3::new(x + 1.0, y, 0.0), Vec3::new(x, y + 1.0, 0.0), Vec3::new(x + 1.0, y + 1.0, 0.0)],
                }),
            ));
        }
        let mut d = Drawing::new_metric();
        d.header.set_i64("IMAGEFRAME", 0);
        d.blocks.insert("FILLED_SQUARES_BLOCK".into(), std::sync::Arc::new(b));
        let h = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "FILLED_SQUARES_BLOCK".into(), ..Default::default() }))
            .unwrap();
        let hi = 10.0 + side as f64 * 2.0 + 4.0;
        let top = side as f64 * 2.0 + 4.0;
        let window = convex_octagon_scaled(hi, top);
        let windows = convex_windows();
        let triangles = convex_triangles();
        assert_eq!(select_polygon(&d, &Space::Model, &window, false), vec![h], "the enclosure selects");
        assert_eq!(convex_windows() - windows, 1, "the window is proved once, not once per candidate");
        assert_eq!(convex_triangles() - triangles, 120_000, "every fill triangle takes the three-vertex path");
    }

    /// Two enclosing candidates share the one window proof.
    #[test]
    fn two_candidates_share_one_convex_proof() {
        use cadcraft_doc::{Common, Entity, EntityKind, Handle, Insert};
        let mut d = Drawing::new_metric();
        let mut b = cadcraft_doc::Block::new("SAMPLE_SHARE");
        let mut common = Common::default();
        common.set_image_position_locked(true);
        b.entities.push(Entity {
            handle: Handle(0x910001),
            common,
            kind: EntityKind::Image(cadcraft_doc::Image {
                insert: Vec3::ZERO,
                u: Vec3::new(2.0, 0.0, 0.0),
                v: Vec3::new(0.0, 2.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Default::default()
            }),
        });
        d.blocks.insert("SAMPLE_SHARE".into(), std::sync::Arc::new(b));
        let mut refs = Vec::new();
        for x in [0.0, 30.0] {
            refs.push(
                d.add(
                    &Space::Model,
                    Common::default(),
                    EntityKind::Insert(Insert { block: "SAMPLE_SHARE".into(), insert: Vec3::new(x, 0.0, 0.0), ..Default::default() }),
                )
                .unwrap(),
            );
        }
        let window = convex_octagon();
        let windows = convex_windows();
        let got = select_polygon(&d, &Space::Model, &window, false);
        assert_eq!(got, refs, "both references are enclosed");
        assert_eq!(convex_windows() - windows, 1, "one window, one proof");
    }

    fn convex_octagon_scaled(hi: f64, top: f64) -> Vec<Vec2> {
        let (cx, cy) = ((hi - 4.0) / 2.0, (top - 4.0) / 2.0);
        vec![
            Vec2::new(-hi, cy - 1.0),
            Vec2::new(-hi / 2.0, -top),
            Vec2::new(cx, -top - 3.0),
            Vec2::new(hi * 1.5, -top / 2.0 - 3.0),
            Vec2::new(hi * 2.0, cy + 1.0),
            Vec2::new(hi * 1.4, top * 1.7),
            Vec2::new(cx + 1.0, top * 2.0),
            Vec2::new(-hi / 2.0 - 1.0, top * 1.5),
        ]
    }
}

#[cfg(test)]
mod hit_geom_cache_tests {
    use super::*;
    use cadcraft_doc::{Block, Common, Insert, Line};
    use cadcraft_geom::Vec3;
    use std::sync::Arc;

    fn block_with_line(y: f64, layer: &str) -> Arc<Block> {
        let mut blk = Block::new("ROOM");
        let common = Common { layer: layer.into(), ..Common::default() };
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) });
        blk.entities.push(Entity { handle: Handle(1_000_001), common, kind: line });
        Arc::new(blk)
    }

    fn reference_to(d: &mut Drawing, block: &str, space: &Space) -> Handle {
        let insert = Insert {
            block: block.into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        d.add(space, Common::default(), EntityKind::Insert(insert)).unwrap()
    }

    /// An annotative block reference draws at the annotation scale in model space and 1:1 in a
    /// layout: moved from one to the other unchanged (as CHSPACE moves it with no viewport), it is
    /// picked where it now draws, not where its model-space geometry was cached.
    #[test]
    fn annotative_reference_moved_to_a_layout_is_picked_where_it_draws() {
        let mut d = Drawing::new_metric();
        let mut blk = Block::new("TAG");
        for (a, b) in [(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)), (Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0))] {
            let handle = Handle(1_000_100 + blk.entities.len() as u64);
            blk.entities.push(Entity { handle, common: Common::default(), kind: EntityKind::Line(Line { a, b }) });
        }
        d.blocks.insert("TAG".into(), Arc::new(blk));
        let scale = d.scales.iter().find(|s| (s.factor() - 50.0).abs() < 1e-9).expect("a 1:50 scale").clone();
        d.header.set_str("CANNOSCALE", &scale.name);
        let h = reference_to(&mut d, "TAG", &Space::Model);
        assert!(d.model.modify(h, |e| cadcraft_doc::set_annotative(e, true, &scale)));
        let name = d.layouts.first().expect("a layout").name.clone();
        let layout = Space::Paper(name.clone());
        // Drawn x50 in model space: its vertical leg at x = 500.
        // Every pick the same size, so the layout's picks look up what the model's cached.
        let aperture = 0.5;
        for _ in 0..2 {
            assert_eq!(pick(&d, &Space::Model, Vec2::new(500.0, 250.0), aperture), Some(h));
        }
        let e = d.model.remove(h).expect("in model space");
        d.layouts.iter_mut().find(|l| l.name == name).expect("the layout").entities.push((*e).clone());
        // 1:1 in the layout: its vertical leg at x = 10.
        for _ in 0..2 {
            assert_eq!(pick(&d, &layout, Vec2::new(10.0, 5.0), aperture), Some(h));
            assert_eq!(pick(&d, &layout, Vec2::new(500.0, 250.0), aperture), None);
        }
    }

    /// A crossing, fence or crossing polygon selection that cuts through many block references
    /// (so each is tested on its geometry, not just its box) compares the cache's context with the
    /// drawing once, not once per reference.
    #[test]
    fn a_selection_compares_the_context_once() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("ROOM".into(), block_with_line(0.0, "0"));
        for _ in 0..50 {
            reference_to(&mut d, "ROOM", &Space::Model);
        }
        // Across the middle of every reference's line (0,0)-(10,0), holding none of them whole.
        let across = Bounds2::new(Vec2::new(4.0, -1.0), Vec2::new(6.0, 1.0));
        let poly = [Vec2::new(4.0, -1.0), Vec2::new(6.0, -1.0), Vec2::new(6.0, 1.0), Vec2::new(4.0, 1.0)];
        let selections: [(&str, &dyn Fn(&Drawing) -> usize); 3] = [
            ("crossing", &|d| select_window_in(d, &Space::Model, &[], across, true).len()),
            ("fence", &|d| select_fence_in(d, &Space::Model, &[], &[Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0)]).len()),
            ("crossing polygon", &|d| select_polygon_in(d, &Space::Model, &[], &poly, true).len()),
        ];
        for (name, select) in selections {
            // Once to fill the cache with this drawing's context.
            assert_eq!(select(&d), 50, "{name}");
            hit_geom_cache::COMPARISONS.set(0);
            assert_eq!(select(&d), 50, "{name}");
            assert_eq!(hit_geom_cache::COMPARISONS.get(), 1, "{name}: comparisons");
        }
    }

    /// The cache refers to a drawing's block definitions without keeping them: once the drawing
    /// is closed they are freed, though its geometry was cached.
    #[test]
    fn a_closed_drawing_is_freed() {
        let mut d = Drawing::new_metric();
        let blk = block_with_line(0.0, "0");
        let weak = Arc::downgrade(&blk);
        d.blocks.insert("ROOM".into(), blk);
        let h = reference_to(&mut d, "ROOM", &Space::Model);
        assert_eq!(pick(&d, &Space::Model, Vec2::new(5.0, 0.0), 0.25), Some(h));
        drop(d);
        assert!(weak.upgrade().is_none());
    }

    /// The cursor picks a block reference from cached geometry: whatever changes what the
    /// reference draws (redefining its block, hiding a layer inside it, moving it) is picked as it
    /// now is, never as it was cached, and repeated picks agree.
    #[test]
    fn cached_insert_geometry_follows_every_change() {
        let mut d = Drawing::new_metric();
        d.ensure_layer("WALLS");
        d.blocks.insert("ROOM".into(), block_with_line(0.0, "WALLS"));
        let insert = Insert {
            block: "ROOM".into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        let at = |d: &Drawing, x: f64, y: f64| pick(d, &Space::Model, Vec2::new(x, y), 0.25);
        for _ in 0..2 {
            assert_eq!(at(&d, 5.0, 0.0), Some(h));
            assert_eq!(at(&d, 5.0, 5.0), None);
        }

        // Redefined: the line moved up.
        d.blocks.insert("ROOM".into(), block_with_line(5.0, "WALLS"));
        for _ in 0..2 {
            assert_eq!(at(&d, 5.0, 0.0), None);
            assert_eq!(at(&d, 5.0, 5.0), Some(h));
        }

        // The block's only layer turned off: nothing is drawn, nothing is picked.
        d.layer_mut("WALLS").unwrap().on = false;
        assert_eq!(at(&d, 5.0, 5.0), None);
        d.layer_mut("WALLS").unwrap().on = true;
        assert_eq!(at(&d, 5.0, 5.0), Some(h));

        // The reference itself moved.
        assert!(d.model.modify(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.insert = Vec3::new(0.0, 10.0, 0.0);
            }
        }));
        assert_eq!(at(&d, 5.0, 5.0), None);
        assert_eq!(at(&d, 5.0, 15.0), Some(h));
    }

    /// An image in a block is drawn crossed out until its pixels are loaded: once they are, the
    /// cross is no longer hit.
    #[test]
    fn cached_insert_geometry_follows_image_loading() {
        let mut d = Drawing::new_metric();
        let mut blk = Block::new("PHOTO");
        let image = cadcraft_doc::Image {
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(10.0, 10.0),
            path: "photo.png".into(),
            ..Default::default()
        };
        blk.entities.push(Entity::new(Handle(1_000_002), EntityKind::Image(image)));
        d.blocks.insert("PHOTO".into(), Arc::new(blk));
        let insert = Insert { block: "PHOTO".into(), ..Default::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        // The middle of the image: on the cross, clear of the frame.
        let middle = |d: &Drawing| pick(d, &Space::Model, Vec2::new(5.0, 5.0), 0.25);
        for _ in 0..2 {
            assert_eq!(middle(&d), Some(h), "not loaded: crossed out");
        }
        d.rasters.insert("photo.png", Arc::new(cadcraft_doc::Raster::new(2, 2, vec![255; 16]).unwrap()));
        for _ in 0..2 {
            assert_eq!(middle(&d), None, "loaded: the cross is gone");
        }
    }

    /// The cache keeps where a block's image is, not its pixels: a crossing box inside the image
    /// still takes the reference from cached geometry, and the pixels go with the drawing.
    #[test]
    fn cached_insert_geometry_keeps_no_pixels() {
        let mut d = Drawing::new_metric();
        let mut blk = Block::new("PHOTO");
        let image = cadcraft_doc::Image {
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(10.0, 10.0),
            path: "photo.png".into(),
            ..Default::default()
        };
        blk.entities.push(Entity::new(Handle(1_000_002), EntityKind::Image(image)));
        d.blocks.insert("PHOTO".into(), Arc::new(blk));
        let pixels = Arc::new(cadcraft_doc::Raster::new(2, 2, vec![255; 16]).unwrap());
        d.rasters.insert("photo.png", pixels.clone());
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PHOTO".into(), ..Default::default() })).unwrap();
        let inside = Bounds2::from_points([Vec2::new(4.0, 4.0), Vec2::new(6.0, 6.0)]);
        for _ in 0..2 {
            assert_eq!(select_window(&d, &Space::Model, inside, true), vec![h], "crossing inside the image");
        }
        let pixels = Arc::downgrade(&{ pixels });
        drop(d);
        assert!(pixels.upgrade().is_none(), "the image's pixels are freed with the drawing");
    }

    /// Geometry read while a block reference was hidden (HIDEOBJECTS draws nothing of it) is not
    /// reused once it is shown again.
    #[test]
    fn cached_insert_geometry_follows_hiding() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("ROOM".into(), block_with_line(0.0, "0"));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "ROOM".into(), ..Default::default() })).unwrap();
        let aperture = 0.25;
        d.hidden_objects.insert(h);
        let e = d.entity(h).unwrap();
        assert!(hit_polylines(&d, e, aperture / 4.0).is_empty(), "hidden: nothing drawn");
        d.hidden_objects.remove(&h);
        assert_eq!(pick(&d, &Space::Model, Vec2::new(5.0, 0.0), aperture), Some(h), "shown again");
    }

    /// Text inside a block depends on the fonts installed and substituted, which live outside the
    /// drawing: once they change, kept geometry is drawn again.
    #[test]
    fn cached_geometry_follows_font_changes() {
        let d = Drawing::new_metric();
        let e = Entity::new(Handle(1_000_003), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) }));
        let builds = std::cell::Cell::new(0);
        let build = || {
            builds.set(builds.get() + 1);
            hit_geom_cache::Hit {
                list: Default::default(),
                image_tris: Vec::new(),
                polys: Default::default(),
                bounds: Bounds2::EMPTY,
                text: Vec::new(),
            }
        };
        let _ = hit_geom_cache::get(&d, &e, 0.1, &[], build);
        cadcraft_fonts::ttf::register("hit-geom-cache-test.ttf", Vec::new());
        let _ = hit_geom_cache::get(&d, &e, 0.1, &[], build);
        assert_eq!(builds.get(), 2, "drawn again after the fonts changed");
    }

    /// An object too large to keep (a proxy object carrying megabytes of data) is drawn again each
    /// time rather than kept: the cache's size counts the copy of the object it keeps, not only
    /// the points drawn.
    #[test]
    fn large_objects_are_not_kept() {
        let d = Drawing::new_metric();
        let tags = (0..40_000).map(|i| cadcraft_doc::RawTag { code: 310, value: format!("{i:0>250}") }).collect();
        let large = Entity::new(
            Handle(1_000_005),
            EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags, graphics: Vec::new() }),
        );
        let builds = std::cell::Cell::new(0);
        let build = || {
            builds.set(builds.get() + 1);
            hit_geom_cache::Hit {
                list: Default::default(),
                image_tris: Vec::new(),
                polys: Default::default(),
                bounds: Bounds2::EMPTY,
                text: Vec::new(),
            }
        };
        let frozen: Vec<String> = Vec::new();
        let _ = hit_geom_cache::get(&d, &large, 0.1, &frozen, build);
        let _ = hit_geom_cache::get(&d, &large, 0.1, &frozen, build);
        assert_eq!(builds.get(), 2, "a 10 MB object is drawn each time");

        // In one pick or selection (a scope) it is drawn once, however often it is tested (its
        // polylines, then its text boxes or fills), and not kept after.
        builds.set(0);
        {
            let _scope = hit_geom_cache::scope(&d, &frozen);
            for _ in 0..3 {
                let _ = hit_geom_cache::get(&d, &large, 0.1, &frozen, build);
            }
        }
        assert_eq!(builds.get(), 1, "drawn once in a scope");
        let _ = hit_geom_cache::get(&d, &large, 0.1, &frozen, build);
        assert_eq!(builds.get(), 2, "dropped with the scope");
    }

    /// An object moved from model space into a layout unchanged (its handle kept) is drawn again
    /// there: a dimension's text scales by a negative DIMLFAC only in a layout.
    #[test]
    fn cached_geometry_follows_a_move_to_a_layout() {
        let mut d = Drawing::new_metric();
        let h = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
        let builds = std::cell::Cell::new(0);
        let build = || {
            builds.set(builds.get() + 1);
            hit_geom_cache::Hit {
                list: Default::default(),
                image_tris: Vec::new(),
                polys: Default::default(),
                bounds: Bounds2::EMPTY,
                text: Vec::new(),
            }
        };
        let e = d.entity(h).unwrap().clone();
        let _ = hit_geom_cache::get(&d, &e, 0.1, &[], build);
        let _ = hit_geom_cache::get(&d, &e, 0.1, &[], build);
        assert_eq!(builds.get(), 1, "kept");
        let moved = d.model.remove(h).unwrap();
        d.layouts.first_mut().expect("a layout").entities.push((*moved).clone());
        let _ = hit_geom_cache::get(&d, &e, 0.1, &[], build);
        assert_eq!(builds.get(), 2, "drawn again in the layout");
    }

    /// A dimension is picked from cached geometry too: it follows the dimension when it moves and
    /// its layer when that is turned off.
    #[test]
    fn cached_dimension_geometry_follows_every_change() {
        let mut s = crate::Session::new();
        s.cmdline("dimlinear 0,0 100,0 50,20").unwrap();
        let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        // Picked on the dimension line, clear of its text (which is hit inside its own box).
        let at = |s: &crate::Session, x: f64, y: f64| pick(s.doc().unwrap(), &Space::Model, Vec2::new(x, y), 0.5);
        for _ in 0..2 {
            assert_eq!(at(&s, 20.0, 20.0), Some(h), "on the dimension line");
            assert_eq!(at(&s, 20.0, 50.0), None);
        }

        s.execute("move", &serde_json::json!({ "handles": [h.hex()], "from": [0, 0], "to": [0, 30] })).unwrap();
        for _ in 0..2 {
            assert_eq!(at(&s, 20.0, 20.0), None, "the dimension moved away");
            assert_eq!(at(&s, 20.0, 50.0), Some(h));
        }

        let layer = s.doc().unwrap().entity(h).unwrap().common.layer.clone();
        s.doc_mut().unwrap().layer_mut(&layer).unwrap().on = false;
        assert_eq!(at(&s, 20.0, 50.0), None, "its layer is off");
    }

    /// The box around a dimension's text is kept with its geometry: it follows the text when that
    /// changes, and is back as it was with the text.
    #[test]
    fn cached_dimension_text_follows_the_text() {
        let mut s = crate::Session::new();
        s.cmdline("dimlinear 0,0 100,0 50,20").unwrap();
        let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        // How wide the kept box around its text is, read twice (built, then kept).
        let width = |s: &crate::Session| {
            let d = s.doc().unwrap();
            let e = d.entity(h).unwrap();
            let widths: Vec<f64> = (0..2)
                .map(|_| {
                    let hit = text_outlines(d, e, &mut ViewportBounds::new(&[]), 0.1).unwrap();
                    let b = Bounds2::from_points(hit.text.iter().flatten().copied());
                    b.max.x - b.min.x
                })
                .collect();
            assert_eq!(widths[0], widths[1]);
            widths[0]
        };
        let set_text = |s: &mut crate::Session, text: &str| {
            assert!(s.doc_mut().unwrap().model.modify(h, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.text = text.into();
                }
            }));
        };
        let short = width(&s);
        assert!(short > 0.0);
        set_text(&mut s, "<> AND A LONGER NOTE");
        assert!(width(&s) > short * 2.0, "the box follows the longer text");
        set_text(&mut s, "");
        assert_eq!(width(&s), short, "and the short text again");
    }

    /// Polylines kept flat give back each one as it was, an empty one included.
    #[test]
    fn flat_polylines_keep_each_line() {
        let lines = vec![vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)], Vec::new(), vec![Vec2::new(2.0, 2.0)]];
        let flat: hit_geom_cache::Polylines = lines.clone().into_iter().collect();
        assert_eq!(flat.to_vecs(), lines);
        assert_eq!(flat.iter().count(), 3);
    }
}
