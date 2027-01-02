//! Hit testing and window/crossing selection.

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Prim, Space, ViewportBounds, entity_bounds};
use cadcraft_geom::{Bounds2, Line, Vec2, point_in_polygon};

use hit_geom_cache::Part;

use crate::spatial::{self, SpatialIndex};
use crate::{Accept, Prompt};

/// An entity kept as read whose graphics are a block reference: a dimension drawing its `*D`
/// block (#3438) or a drawing view (#5428).
fn draws_a_block(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::Unknown(u) if u.graphics.iter().any(|g| matches!(g.kind, EntityKind::Insert(_))))
}

/// Whether a hatch draws pattern strokes: not solid, not a gradient and not the SOLID pattern.
fn draws_pattern_lines(h: &cadcraft_doc::Hatch) -> bool {
    !h.solid && h.gradient.is_none() && !h.pattern.eq_ignore_ascii_case("SOLID")
}

/// Polylines approximating an entity for hit testing, tessellated at `tol`.
pub fn hit_polylines(d: &Drawing, e: &Entity, tol: f64) -> Vec<Vec<Vec2>> {
    hit_polylines_in(d, e, &mut ViewportBounds::new(&[]), tol)
}

/// [`hit_polylines`] through the layout viewport `view`: the parts of a block reference on the
/// layers frozen in that viewport are not drawn there, so they are not hit, and the box around a
/// dimension or multileader is the box around the parts that are drawn ([`bounds_in`]). A
/// dimension's definition points stay in the broad-phase bounds, but are not pick lines.
///
/// This is the geometry that is drawn, for the commands that trace or cut along it (HATCH, TRIM,
/// EXTEND, EXTRIM, OFFSET): the frame of an XCLIP boundary is in it only where XCLIPFRAME shows
/// it. Selection also picks a reference by a boundary whose frame is hidden ([`insert_lines`]).
pub(crate) fn hit_polylines_in<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> Vec<Vec<Vec2>> {
    if matches!(e.kind, EntityKind::Insert(_)) {
        return drawn_insert_polylines(d, e, tol, view.frozen());
    }
    match &e.kind {
        EntityKind::Text(_)
        | EntityKind::MText(_)
        | EntityKind::Dimension(_)
        | EntityKind::AttDef(_)
        | EntityKind::Table(_)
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
        EntityKind::Tolerance(t) => frame_lines(cadcraft_render::tolerance_in(d, t)),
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

/// The edges of the triangles a wide polyline's band is drawn with (its sides, ends, joints and
/// diagonals), which picking and selection hit besides its centre line (#1176); with FILLMODE 0,
/// where the band is drawn as its outline, that outline. Empty for any other object. Not part of
/// [`hit_polylines`]: the commands that trace or cut along a polyline follow its centre line. The
/// dashes of a linetype are not laid out: every pick would pay for them.
fn band_edges(d: &Drawing, e: &Entity, tol: f64) -> Vec<Vec<Vec2>> {
    let EntityKind::LwPolyline(p) = &e.kind else { return Vec::new() };
    if p.const_width <= 0.0 && !p.vertices.iter().any(|v| v.start_width > 0.0 || v.end_width > 0.0) {
        return Vec::new();
    }
    let list = cadcraft_render::build_entities(
        d,
        std::iter::once(e),
        &cadcraft_render::Options { tolerance: tol, text: false, linetypes: false, ..Default::default() },
    );
    // With FILLMODE 0 the renderer draws the band as polylines around it, not as triangles.
    let outlined = d.header.i64("FILLMODE", 1) == 0;
    let mut edges = Vec::new();
    for p in &list.prims {
        match p.kind {
            cadcraft_render::Kind::Tris => edges.extend(list.points(p).as_chunks::<3>().0.iter().map(|&[a, b, c]| vec![a, b, c, a])),
            cadcraft_render::Kind::Polyline if outlined => edges.push(list.points(p).to_vec()),
            _ => {}
        }
    }
    edges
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
    // Nothing reads its fills, only the boundaries of them among the polylines.
    hit_geom_cache::get_with(d, e, tol, frozen, Part::Lines, || {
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
                cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => list.fill_boundary(p),
                _ => vec![list.points(p).to_vec()],
            })
            .collect();
        let text = text_outlines_of(d, e, view);
        let (list, image_tris) = hit_geom_cache::fills_only(list);
        hit_geom_cache::Hit { list, image_tris, polys, bounds, text, part: Part::Whole }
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
/// along ([`insert_polylines`]). An active XCLIP boundary is included even where XCLIPFRAME hides
/// its frame: the reference is selected by its boundary, on each copy the renderer draws, at the
/// scale it draws it.
///
/// Building it tessellates the whole block, every nested block and every glyph of its text, and
/// outlines every fill: a floor plan kept as one block took milliseconds per call, and the
/// rollover highlight calls this on every cursor move over the reference. The result is cached
/// (`hit_geom_cache`) for as long as nothing it is built from has changed, with the boxes around
/// its text ([`text_outlines_of`]). The fills are here only while they fit in the cache
/// ([`Part::Lines`]).
fn insert_lines(d: &Drawing, e: &Entity, tol: f64, frozen: &[String]) -> std::sync::Arc<hit_geom_cache::Hit> {
    hit_geom_cache::get_with(d, e, tol, frozen, Part::Lines, || whole_insert_geometry(d, e, tol, frozen))
}

/// The same for a pick: of a reference too large to keep whole, only its text boxes
/// ([`Part::Text`]), its other geometry built near each point tested
/// ([`insert_distance`]). A reference that is [`heavy`] is taken to be one from the start:
/// drawing all of it once only to find it too large cost its first pick up to a second (blocks
/// of 150,000-vertex polylines and wide pattern hatches). One that turns out too large anyway
/// becomes one after its first pick.
fn insert_hit_for_pick(d: &Drawing, e: &Entity, tol: f64, frozen: &[String]) -> std::sync::Arc<hit_geom_cache::Hit> {
    hit_geom_cache::get_with(d, e, tol, frozen, Part::Text, || match &e.kind {
        EntityKind::Insert(ins) if heavy(d, ins) => hit_geom_cache::Hit {
            list: Default::default(),
            image_tris: Vec::new(),
            polys: Default::default(),
            bounds: Bounds2::EMPTY,
            text: text_outlines_of(d, e, &ViewportBounds::new(frozen)),
            part: Part::Text,
        },
        _ => whole_insert_geometry(d, e, tol, frozen),
    })
}

#[cfg(test)]
thread_local! {
    /// Builds of all of a block reference ([`whole_insert_geometry`]) on this thread.
    static WHOLE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The weight ([`object_weight`]) of what a block reference draws from which a pick takes it to
/// be too large to keep ([`insert_hit_for_pick`]): about the number of points that make a kept
/// entry pass [`hit_geom_cache`]'s limit for one object.
const HEAVY: usize = 250_000;

/// Roughly how many points `e` draws, read from the object without drawing it: a polyline's
/// vertices, a hatch's boundary and the pattern lines across it, a spline's control points,
/// a text's glyphs. Only good enough to tell a block of a million points from an ordinary one.
fn object_weight(e: &Entity) -> usize {
    match &e.kind {
        EntityKind::LwPolyline(p) => {
            let wide = p.const_width > 0.0 || p.vertices.iter().any(|v| v.start_width > 0.0 || v.end_width > 0.0);
            p.vertices.len() * if wide { 6 } else { 1 }
        }
        EntityKind::Polyline3d(p) => p.points.len(),
        EntityKind::Spline(s) => 8 * s.control.len().max(s.fit.len()),
        EntityKind::Text(t) => 30 * t.value.len().max(1),
        EntityKind::MText(t) => 30 * t.contents.len().max(10),
        EntityKind::AttDef(_) => 300,
        EntityKind::Tolerance(t) => 30 * t.text.len().max(10),
        EntityKind::Hatch(h) => {
            let boundary: usize = h.loops.iter().map(|l| l.vertices.len()).sum();
            if h.solid {
                return 3 * boundary;
            }
            let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
            let across = if b.is_empty() { 0.0 } else { (b.max - b.min).len() };
            let scale = if h.scale.is_finite() && h.scale > 0.0 { h.scale } else { 1.0 };
            // A pattern line every offset across the hatch, each cut into its dashes and at the
            // boundary; a pattern read by name taken as ANSI31 (one line, 1/8" apart).
            let lines: f64 = if h.pattern_lines.is_empty() {
                across / (3.175 * scale)
            } else {
                h.pattern_lines
                    .iter()
                    .map(|l| across / (l.delta.1.abs() * scale).max(across / 10_000.0).max(1e-9) * (1 + l.dashes.len()) as f64)
                    .sum()
            };
            boundary + (2.0 * lines.min(1e7)) as usize
        }
        _ => 4,
    }
}

/// Whether the reference `ins` draws at least [`HEAVY`] by [`object_weight`], its nested
/// blocks counted in each of their copies. It stops as soon as it knows.
fn heavy(d: &Drawing, ins: &cadcraft_doc::Insert) -> bool {
    fn add(d: &Drawing, ins: &cadcraft_doc::Insert, depth: usize, left: &mut usize) -> bool {
        if depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
            return false;
        }
        let copies = (ins.rows.max(1) as usize).saturating_mul(ins.cols.max(1) as usize);
        // Every copy of an array draws the attributes, also one of a missing or an empty block;
        // one that ATTMODE or a visibility state hides is drawn at none.
        let attmode = d.header.i64("ATTMODE", 1);
        for a in ins.attribs.iter().filter(|a| cadcraft_render::attribute_shown(a.invisible, attmode) && !a.modes.hidden) {
            *left = left.saturating_sub((30 * a.text.value.len().max(1)).saturating_mul(copies));
            if *left == 0 {
                return true;
            }
        }
        let Some(blk) = d.block(&ins.block) else { return false };
        if blk.entities.is_empty() {
            return false;
        }
        for _ in 0..copies {
            for be in blk.entities.iter() {
                // At least 1 each, so an array of empty objects ends the count too.
                *left = left.saturating_sub(object_weight(be).max(1));
                if *left == 0 {
                    return true;
                }
                if let EntityKind::Insert(inner) = &be.kind
                    && add(d, inner, depth + 1, left)
                {
                    return true;
                }
            }
        }
        false
    }
    let mut left = HEAVY;
    add(d, ins, 0, &mut left)
}

/// Distance from `p` to what the block reference `e` draws, as [`insert_lines`] measures it,
/// where it is at most `reach`: beyond that it may be any larger value. For a reference kept
/// only in part ([`insert_hit_for_pick`]) only what can come within `reach` of `p` is drawn
/// ([`cadcraft_render::build_entities_near`], hatch patterns and glyphs only there, as on screen):
/// the objects of its block whose box is farther away are not, so a pick on a block of a million
/// points reads the few near the cursor. With no limit (`reach` infinite, for the distance itself)
/// nothing is left out, and all of it is drawn.
fn insert_distance(d: &Drawing, e: &Entity, tol: f64, frozen: &[String], p: Vec2, reach: f64) -> f64 {
    let hit = if reach.is_finite() { insert_hit_for_pick(d, e, tol, frozen) } else { insert_lines(d, e, tol, frozen) };
    if hit.part != Part::Text {
        return hit.polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min);
    }
    let win = Bounds2::new(p, p).expand(reach);
    let near = drawn_near(d, e, tol, frozen, win);
    insert_polylines_near(&near, Some(win)).iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min)
}

/// What the block reference `e` draws inside `win`, without building all of it: the objects of
/// its block whose box reaches `win`, each whole, hatch patterns only there.
fn drawn_near(d: &Drawing, e: &Entity, tol: f64, frozen: &[String], win: Bounds2) -> cadcraft_render::DisplayList {
    let kept = hit_geom_cache::block_boxes(d, frozen);
    let mut boxes = kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let near = cadcraft_render::build_entities_near(
        d,
        std::iter::once(e),
        // As in the whole build: a hidden XCLIP frame is still picked.
        &cadcraft_render::Options { tolerance: tol, linetypes: false, view: Some(win), clip_frames: true, ..Default::default() },
        frozen,
        win,
        &mut boxes,
    );
    boxes.trim(hit_geom_cache::MAX_IDLE_BOX_BYTES, hit_geom_cache::MAX_BOX_BYTES);
    near
}

/// The hit geometry of a block reference for a test that only asks about what lies inside `win`
/// (a crossing window or a fence): the kept geometry where it has what is asked for, else what
/// the reference draws near `win` ([`drawn_near`]), built once. An array of 30,000 copies of a
/// block with a few texts took half a second to draw for each crossing window over one of them.
struct InsertNear<'a> {
    d: &'a Drawing,
    e: &'a Entity,
    tol: f64,
    frozen: &'a [String],
    win: Bounds2,
    kept: std::sync::Arc<hit_geom_cache::Hit>,
    near: std::cell::OnceCell<hit_geom_cache::Hit>,
}

impl<'a> InsertNear<'a> {
    /// For a block reference `e`; `None` for any other object.
    fn new(d: &'a Drawing, e: &'a Entity, tol: f64, frozen: &'a [String], win: Bounds2) -> Option<Self> {
        if !matches!(e.kind, EntityKind::Insert(_)) {
            return None;
        }
        let kept = insert_hit_for_pick(d, e, tol, frozen);
        // What touches the edge of `win` counts.
        Some(Self { d, e, tol, frozen, win: win.expand(tol), kept, near: std::cell::OnceCell::new() })
    }

    /// Geometry with at least `need` of what the reference draws inside `win`.
    fn with(&self, need: Part) -> &hit_geom_cache::Hit {
        if self.kept.part >= need {
            return &self.kept;
        }
        self.near.get_or_init(|| {
            let list = drawn_near(self.d, self.e, self.tol, self.frozen, self.win);
            let polys = insert_polylines_near(&list, Some(self.win));
            let (list, image_tris) = hit_geom_cache::fills_only(list);
            hit_geom_cache::Hit { list, image_tris, polys, bounds: Bounds2::EMPTY, text: Default::default(), part: Part::Whole }
        })
    }

    /// The polylines and text boxes a crossing window or a fence tests.
    fn polylines(&self) -> Vec<Vec<Vec2>> {
        let mut polys = self.with(Part::Lines).polys.to_vecs();
        polys.extend(self.kept.text.near(Some(self.win)));
        polys
    }
}

/// What the block reference `e` draws, all of it: its hit polylines, fills, images and text
/// boxes ([`insert_lines`]).
fn whole_insert_geometry(d: &Drawing, e: &Entity, tol: f64, frozen: &[String]) -> hit_geom_cache::Hit {
    #[cfg(test)]
    WHOLE_BUILDS.set(WHOLE_BUILDS.get() + 1);
    let list = cadcraft_render::build_entities_in_viewport(
        d,
        std::iter::once(e),
        &cadcraft_render::Options { tolerance: tol, linetypes: false, clip_frames: true, ..Default::default() },
        frozen,
    );
    let text = text_outlines_of(d, e, &ViewportBounds::new(frozen));
    let polys = insert_polylines(&list);
    let (list, image_tris) = hit_geom_cache::fills_only(list);
    hit_geom_cache::Hit { list, image_tris, polys, bounds: Bounds2::EMPTY, text, part: Part::Whole }
}

/// The polylines the block reference `e` draws, as XCLIPFRAME shows the frames of its XCLIP
/// boundaries (see [`hit_polylines_in`]). With the frames shown they are those of
/// [`insert_lines`], kept; with them hidden that geometry has them too (for selection), so
/// a reference that can draw one ([`can_draw_a_clip_frame`]) is drawn again without them, as
/// these commands need it once per object. One that cannot (most of them) has the same
/// polylines either way and keeps using the cached geometry.
fn drawn_insert_polylines(d: &Drawing, e: &Entity, tol: f64, frozen: &[String]) -> Vec<Vec<Vec2>> {
    let clipped = match &e.kind {
        EntityKind::Insert(ins) => can_draw_a_clip_frame(d, ins),
        _ => false,
    };
    if d.header.i64("XCLIPFRAME", 2) != 0 || !clipped {
        return insert_lines(d, e, tol, frozen).polys.to_vecs();
    }
    let list = cadcraft_render::build_entities_in_viewport(
        d,
        std::iter::once(e),
        &cadcraft_render::Options { tolerance: tol, linetypes: false, ..Default::default() },
        frozen,
    );
    insert_polylines(&list).to_vecs()
}

/// Whether the block reference `ins` or a block nested in it (also among the parts of a record
/// kept as read) has an active XCLIP boundary: the only way it can draw a clip frame. Layers
/// that hide the boundary's reference are not looked at, so it errs towards true.
fn can_draw_a_clip_frame(d: &Drawing, ins: &cadcraft_doc::Insert) -> bool {
    fn walk(d: &Drawing, ins: &cadcraft_doc::Insert, depth: usize, seen: &mut std::collections::HashSet<String>) -> bool {
        if ins.clip.as_ref().is_some_and(|c| c.active()) {
            return true;
        }
        // A block already looked into had no clip, whichever reference came to it.
        if depth >= cadcraft_doc::MAX_BLOCK_DEPTH || !seen.insert(ins.block.clone()) {
            return false;
        }
        let Some(blk) = d.block(&ins.block) else { return false };
        blk.entities.iter().any(|be| match &be.kind {
            EntityKind::Insert(inner) => walk(d, inner, depth + 1, seen),
            EntityKind::Unknown(u) => u.graphics.iter().any(|g| matches!(&g.kind, EntityKind::Insert(inner) if walk(d, inner, depth + 1, seen))),
            _ => false,
        })
    }
    walk(d, ins, 0, &mut std::collections::HashSet::new())
}

/// The polylines a block reference is hit along, from what it draws (`list`).
fn insert_polylines(list: &cadcraft_render::DisplayList) -> hit_geom_cache::Polylines {
    insert_polylines_near(list, None)
}

/// [`insert_polylines`] of the primitives whose points reach `near` (all when `None`): the
/// polylines of a primitive, a fill's outline or an image's, lie inside the box of its points,
/// so those of one whose box misses `near` miss it too, and its outline isn't worked out.
fn insert_polylines_near(list: &cadcraft_render::DisplayList, near: Option<Bounds2>) -> hit_geom_cache::Polylines {
    let mut out = hit_geom_cache::Polylines::default();
    for p in &list.prims {
        if let Some(win) = near
            && !matches!(p.kind, cadcraft_render::Kind::Infinite { .. })
            && !Bounds2::from_points(list.points(p).iter().copied()).intersects(&win)
        {
            continue;
        }
        let (polys, infinite) = match p.kind {
            // A fill is drawn without an outline: it is hit on the closed boundary of what it
            // covers, not on each triangle (a SOLID's diagonal is no edge of it).
            cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask => (
                match &near {
                    Some(win) => list.fill_boundary_near(p, win),
                    None => list.fill_boundary(p),
                },
                false,
            ),
            cadcraft_render::Kind::Infinite { ray } => match list.points(p) {
                [base, dir] => {
                    let far = 1e9;
                    (vec![vec![if ray { *base } else { *base - *dir * far }, *base + *dir * far]], true)
                }
                _ => (Vec::new(), true),
            },
            // An image's points are its unclipped corners: it is hit on the outline of what
            // it shows, so a clipped-away part doesn't pick the reference.
            cadcraft_render::Kind::Image { index } => (
                match list.images.get(index as usize) {
                    Some(img) if img.clips.is_empty() => {
                        let [a, b, c, d] = img.corners();
                        vec![vec![a, b, c, d, a]]
                    }
                    Some(img) => shown_image_tris(img).as_chunks::<3>().0.iter().map(|t| vec![t[0], t[1], t[2], t[0]]).collect(),
                    None => Vec::new(),
                },
                false,
            ),
            _ => (vec![list.points(p).to_vec()], false),
        };
        for pl in polys {
            out.push(pl, infinite);
        }
    }
    out.shrink_to_fit();
    out
}

/// Hit geometry of the objects that are slow to draw (block references, dimensions, multileaders,
/// the box around a multiline text):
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
    use cadcraft_render::{BlockBoxes, DisplayList};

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
        pub text: super::TextBoxes,
        /// What of all this is here: the rest is empty.
        pub part: Part,
    }

    impl Hit {
        /// The hit geometry of an object that is hit by its text boxes alone.
        pub fn text_only(text: super::TextBoxes) -> Hit {
            Hit { list: DisplayList::default(), image_tris: Vec::new(), polys: Polylines::default(), bounds: Bounds2::EMPTY, text, part: Part::Whole }
        }
    }

    /// How much of an object's geometry a [`Hit`] has, or a caller needs: the more, the greater.
    /// An object too large to keep whole ([`MAX_ENTRY_BYTES`]) is kept in part.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub(super) enum Part {
        /// The text boxes alone: the other geometry of a block reference is built around the
        /// point a pick tests (`super::insert_distance`). Its fills, images and polylines are empty.
        Text,
        /// The polylines, box and text boxes, without the fills and images: the triangles of a
        /// large fill can take many times what its boundary does.
        Lines,
        Whole,
    }

    /// Polylines kept flat: their points in one allocation rather than one each. A block
    /// reference whose pattern hatches draw a hundred thousand short lines kept a quarter of its
    /// size in the bookkeeping of the separate lists.
    #[derive(Clone, Default)]
    pub(super) struct Polylines {
        pts: Vec<Vec2>,
        ends: Vec<usize>,
        /// The numbers of the polylines that stand for a ray or an infinite line, drawn as a
        /// segment about 1e9 long (none for most blocks).
        infinite: Vec<usize>,
    }

    impl Polylines {
        /// Adds a polyline; `infinite` when it is the segment standing for a ray or an infinite line.
        pub fn push(&mut self, pl: Vec<Vec2>, infinite: bool) {
            self.pts.extend(pl);
            if infinite {
                self.infinite.push(self.ends.len());
            }
            self.ends.push(self.pts.len());
        }

        /// The bytes its points and their bookkeeping take.
        fn bytes(&self) -> usize {
            size_of_val(&*self.pts) + size_of_val(&*self.ends) + size_of_val(&*self.infinite)
        }

        pub fn shrink_to_fit(&mut self) {
            self.pts.shrink_to_fit();
            self.ends.shrink_to_fit();
            self.infinite.shrink_to_fit();
        }

        /// The polylines but those standing for a ray or an infinite line, which have no end to
        /// hold in a window.
        pub fn finite_vecs(&self) -> Vec<Vec<Vec2>> {
            self.iter().enumerate().filter(|(i, _)| !self.infinite.contains(i)).map(|(_, pl)| pl.to_vec()).collect()
        }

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
                out.push(pl, false);
            }
            out.shrink_to_fit();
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

    /// The most the boxes of block objects ([`Cache::boxes`]) may take beside the entries when the
    /// picks have moved on from some of the blocks: those of some 500,000 objects.
    pub(super) const MAX_IDLE_BOX_BYTES: usize = MAX_BYTES;
    /// The most they may take while the picks use them all: those of more than the 2,000,000
    /// objects one build draws of blocks. Past it they are measured again as they are needed.
    pub(super) const MAX_BOX_BYTES: usize = 5 * MAX_BYTES;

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
        let polys = h.polys.bytes() + size_of_val(&*h.image_tris);
        entity + list + polys + h.text.bytes()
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
                fonts: font_revision(),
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
                && self.fonts == font_revision()
        }
    }

    struct Cache {
        context: Context,
        generation: u64,
        entries: HashMap<(Handle, u64), Entry>,
        bytes: usize,
        /// The boxes of block objects measured by picks on references kept in part
        /// ([`Part::Text`]), for the next: they depend on the context alone, so one set serves
        /// every reference and every tolerance (each zoom level has its own). Counted apart from
        /// `bytes`, up to [`MAX_BOX_BYTES`].
        boxes: Arc<Mutex<BlockBoxes>>,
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
        /// In the open [`scope`], the address of the set of block boxes ([`block_boxes`]) that
        /// has been told a pick began (`BlockBoxes::begin_pick`), 0 before. Every scope is one
        /// pick, however many block references it tests.
        static PICK_BEGUN: Cell<usize> = const { Cell::new(0) };
    }

    #[cfg(test)]
    thread_local! {
        /// How many times this thread compared a cache's context with a drawing.
        pub(super) static COMPARISONS: Cell<usize> = const { Cell::new(0) };
    }

    #[cfg(not(test))]
    fn font_revision() -> [u64; 3] {
        cadcraft_fonts::ttf::revision()
    }

    #[cfg(test)]
    thread_local! {
        /// The font revision this thread's cache takes for the current one ([`pin_fonts`]).
        static PINNED_FONTS: Cell<Option<[u64; 3]>> = const { Cell::new(None) };
    }

    /// From here on, this test's cache doesn't see the fonts change. They are shared by the whole
    /// program: a test on another thread that changes them between two lookups starts this
    /// thread's cache over, and a test that counts builds would find one too many.
    #[cfg(test)]
    pub(super) fn pin_fonts() {
        PINNED_FONTS.set(Some(cadcraft_fonts::ttf::revision()));
    }

    #[cfg(test)]
    fn font_revision() -> [u64; 3] {
        PINNED_FONTS.get().unwrap_or_else(cadcraft_fonts::ttf::revision)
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
        *cache = Some(Cache { context: Context::new(d, frozen), generation, entries: HashMap::new(), bytes: 0, boxes: Default::default() });
        generation
    }

    /// While this lives, lookups for `d` through `frozen` compare the context only once, at the
    /// first of them: `d` is borrowed for as long, so it cannot change. Opening a scope costs
    /// nothing, so a pick that finds no slow-to-draw candidate never compares the context (on a
    /// drawing with thousands of blocks that comparison is most of a pick).
    pub(super) struct Scope<'a> {
        previous: Option<(usize, usize, usize, Option<u64>)>,
        previous_large: Option<((u64, (Handle, u64)), Entry)>,
        previous_begun: usize,
        _drawing: PhantomData<&'a Drawing>,
        /// It restores its thread's scope when dropped, so it stays on that thread.
        _thread: PhantomData<*const ()>,
    }

    pub(super) fn scope<'a>(d: &'a Drawing, frozen: &'a [String]) -> Scope<'a> {
        let current = (std::ptr::from_ref(d) as usize, frozen.as_ptr() as usize, frozen.len(), None);
        Scope {
            previous: CURRENT.replace(Some(current)),
            previous_large: LARGE.take(),
            previous_begun: PICK_BEGUN.replace(0),
            _drawing: PhantomData,
            _thread: PhantomData,
        }
    }

    impl Drop for Scope<'_> {
        fn drop(&mut self) {
            CURRENT.set(self.previous);
            LARGE.set(self.previous_large.take());
            PICK_BEGUN.set(self.previous_begun);
        }
    }

    /// [`generation_for`], comparing the context only once in the open [`scope`].
    fn generation_in_scope(d: &Drawing, frozen: &[String]) -> u64 {
        let here = (std::ptr::from_ref(d) as usize, frozen.as_ptr() as usize, frozen.len());
        match CURRENT.get() {
            Some((d_at, f_at, f_len, Some(generation))) if (d_at, f_at, f_len) == here => generation,
            Some((d_at, f_at, f_len, None)) if (d_at, f_at, f_len) == here => {
                let generation = generation_for(d, frozen);
                CURRENT.set(Some((d_at, f_at, f_len, Some(generation))));
                generation
            }
            _ => generation_for(d, frozen),
        }
    }
    /// The geometry of `e` for a caller that reads no more than `need`: the entry kept, or what
    /// `build` gives. An entry kept with less doesn't serve, and more is built (and as much of it
    /// kept as fits, in place of that entry).
    pub(super) fn get_with(d: &Drawing, e: &Entity, tol: f64, frozen: &[String], need: Part, build: impl FnOnce() -> Hit) -> Arc<Hit> {
        let here = (std::ptr::from_ref(d) as usize, frozen.as_ptr() as usize, frozen.len());
        let generation = generation_in_scope(d, frozen);
        let key = (e.handle, tol.to_bits());
        let anno = d.anno_draw(e);
        let paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
        if let Some(c) = lock().as_ref()
            && c.generation == generation
            && let Some(entry) = c.entries.get(&key)
            && entry.is_for(e, &anno, paper)
            && entry.hit.part >= need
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
            // Without its fills it may still fit: a fence reads only the lines, and TRIM's preview
            // asks for them several times on each move. Of a block reference whose lines are too
            // large as well, its text boxes are kept: a pick reads them and builds the rest near
            // the point it tests, rather than all of it each time.
            let kept = |polys: Polylines, part: Part| Hit {
                list: DisplayList::default(),
                image_tris: Vec::new(),
                polys,
                bounds: hit.bounds,
                text: hit.text.clone(),
                part,
            };
            let lines = (hit.polys.bytes() <= MAX_ENTRY_BYTES).then(|| kept(hit.polys.clone(), Part::Lines));
            let text = matches!(e.kind, cadcraft_doc::EntityKind::Insert(_)).then(|| kept(Polylines::default(), Part::Text));
            for less in [lines, text].into_iter().flatten() {
                let size = bytes(e, &less);
                if size <= MAX_ENTRY_BYTES {
                    keep(generation, key, Entry { entity: e.clone(), anno, paper, hit: Arc::new(less), bytes: size });
                    break;
                }
            }
            return hit;
        }
        keep(generation, key, Entry { entity: e.clone(), anno, paper, hit: hit.clone(), bytes: size });
        hit
    }

    /// Keeps `entry` for `key` in the cache of `generation` (none when another generation's
    /// context has replaced it), starting the cache over when it would pass [`MAX_BYTES`].
    fn keep(generation: u64, key: (Handle, u64), entry: Entry) {
        if let Some(c) = lock().as_mut()
            && c.generation == generation
        {
            if c.bytes + entry.bytes > MAX_BYTES {
                c.entries.clear();
                c.bytes = 0;
            }
            let size = entry.bytes;
            if let Some(old) = c.entries.insert(key, entry) {
                c.bytes -= old.bytes;
            }
            c.bytes += size;
        }
    }

    /// The boxes of block objects measured so far for `d` seen through `frozen`
    /// ([`Cache::boxes`]): used only while the block definitions they were measured of are
    /// unchanged, as [`BlockBoxes`] asks. The first time in a [`scope`] (or outside one, each
    /// time) it tells the set that a pick began, so that it spares the blocks of this pick
    /// however many references the pick tests, up to [`MAX_BOX_BYTES`].
    pub(super) fn block_boxes(d: &Drawing, frozen: &[String]) -> Arc<Mutex<BlockBoxes>> {
        let generation = generation_in_scope(d, frozen);
        let boxes: Arc<Mutex<BlockBoxes>> = lock().as_ref().filter(|c| c.generation == generation).map(|c| c.boxes.clone()).unwrap_or_default();
        let at = Arc::as_ptr(&boxes) as usize;
        if CURRENT.get().is_none() || PICK_BEGUN.replace(at) != at {
            boxes.lock().unwrap_or_else(PoisonError::into_inner).begin_pick();
        }
        boxes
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

/// Whether a fill or an image of a block reference reaches into the box `bx`, `list` being what
/// is drawn of it there ([`InsertNear`]).
fn insert_fill_hits_box(list: &hit_geom_cache::Hit, bx: &Bounds2) -> bool {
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

/// [`insert_fill_hits_box`] for a turned window, `poly` going round it.
fn insert_fill_hits_polygon(list: &hit_geom_cache::Hit, poly: &[Vec2]) -> bool {
    let hits = |t: &[Vec2; 3]| {
        poly.iter().any(|q| point_in_polygon(t, *q))
            || t.iter().any(|q| point_in_polygon(poly, *q))
            || (0..3).any(|i| {
                let side = Line::new(t[i], t[(i + 1) % 3]);
                poly.iter().zip(poly.iter().cycle().skip(1)).any(|(a, b)| cadcraft_geom::line_line(&side, &Line::new(*a, *b)).is_some())
            })
    };
    list.image_tris.as_chunks::<3>().0.iter().any(hits)
        || list
            .prims
            .iter()
            .filter(|p| matches!(p.kind, cadcraft_render::Kind::Tris | cadcraft_render::Kind::Mask))
            .any(|p| list.points(p).as_chunks::<3>().0.iter().any(hits))
}

/// Whether a turned crossing window (`poly`, its box `pb`) lies inside what `e` fills without
/// touching its outline: plain text, a blank MTEXT's frame, a SOLID or a TRACE, as the box of
/// [`in_window_in`] does.
fn turned_window_inside(d: &Drawing, e: &Entity, frozen: &[String], eb: &Bounds2, pb: &Bounds2, poly: &[Vec2]) -> bool {
    if blank_mtext_box(d, e).is_some_and(|frame| frame.contains_box(pb)) {
        return true;
    }
    if !eb.contains_box(pb) {
        return false;
    }
    match e.kind {
        EntityKind::Text(_) | EntityKind::MText(_) => in_plain_text(d, e, frozen, poly),
        EntityKind::Solid(_) | EntityKind::Trace(_) => e.kind.prims().iter().any(|prim| match prim {
            Prim::Fill(fill) => poly.iter().all(|p| point_in_polygon(fill, *p)),
            _ => false,
        }),
        _ => false,
    }
}

fn dist_to_polyline(pts: &[Vec2], p: Vec2) -> f64 {
    if pts.len() == 1 {
        return pts.first().map(|q| q.dist(p)).unwrap_or(f64::INFINITY);
    }
    pts.windows(2).filter_map(|w| Some(Line::new(*w.first()?, *w.get(1)?).dist(p))).fold(f64::INFINITY, f64::min)
}

/// Distance from `p` to the entity (0 inside text boxes and solid fills).
pub fn entity_distance(d: &Drawing, e: &Entity, p: Vec2, tol: f64) -> f64 {
    entity_distance_in(d, e, &mut ViewportBounds::new(&[]), p, tol, f64::INFINITY)
}

/// [`entity_distance`] for a caller that only asks whether it is at most `reach`: a greater one
/// may come back as any larger value. Of a very large block only what is near `p` is drawn.
pub(crate) fn entity_distance_within(d: &Drawing, e: &Entity, p: Vec2, tol: f64, reach: f64) -> f64 {
    entity_distance_in(d, e, &mut ViewportBounds::new(&[]), p, tol, reach)
}

/// [`entity_distance`] through the layout viewport `view`: to what that viewport draws of the
/// entity ([`hit_polylines_in`]). A distance over `reach` may come back as any larger value (a
/// pick only asks whether the object is within its aperture).
fn entity_distance_in<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, p: Vec2, tol: f64, reach: f64) -> f64 {
    // A tolerance frame is hit on its lines and inside its cells.
    if let EntityKind::Tolerance(t) = &e.kind {
        let g = cadcraft_render::tolerance_in(d, t);
        if g.rows.iter().any(|r| point_in_polygon(r, p)) {
            return 0.0;
        }
        return frame_lines(g).iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min);
    }
    // A text is hit on and inside the box around what it draws ([`drawn_text_box`]), not the
    // document's box, which reaches past the letters and can count lines that are not drawn.
    let drawn = drawn_text_box(d, e, view.frozen());
    let mut best = if let Some(outline) = &drawn {
        dist_to_polyline(outline, p)
    } else if matches!(e.kind, EntityKind::Insert(_)) {
        // The same polylines as `hit_polylines_in`, measured in place: a large block has tens of
        // thousands, and copying each one out on every cursor move was most of the cost.
        insert_distance(d, e, tol, view.frozen(), p, reach)
    } else if drawn_from_cache(e) {
        // Likewise for a dimension or multileader, nothing when it draws nothing (no box).
        let hit = drawn_geometry(d, e, view, tol);
        if hit.bounds.is_empty() { f64::INFINITY } else { hit.polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min) }
    } else {
        hit_polylines_in(d, e, view, tol).iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min)
    };
    let filled = matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_));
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

/// Whether `p` is on the text of a dimension, multileader or block reference: inside the box
/// around its words, turned with the text, as plain text is hit anywhere inside its box. Their
/// other geometry is hit along its lines, so without this the cursor found the object only
/// between the letters' edges and the lines.
fn in_text<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, p: Vec2) -> bool {
    text_outlines(d, e, view, tol).is_some_and(|hit| hit.text.near(Some(Bounds2::new(p, p))).any(|o| point_in_polygon(&o, p)))
}

/// [`text_outlines_of`] `e`, kept with its hit geometry at `tol` ([`insert_lines`],
/// [`drawn_geometry`]); `None` for an object with no such text.
fn text_outlines<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64) -> Option<std::sync::Arc<hit_geom_cache::Hit>> {
    match e.kind {
        EntityKind::Insert(_) => Some(insert_hit_for_pick(d, e, tol, view.frozen())),
        EntityKind::Dimension(_) | EntityKind::MLeader(_) => Some(drawn_geometry(d, e, view, tol)),
        _ => None,
    }
}

/// The closed outlines of the boxes around an object's text, in drawing coordinates. The boxes a
/// block array repeats are kept for its first copy alone, and a test reads those of the copies
/// near it: placing the boxes of 30,000 copies again took most of the time of a pick, on every
/// move of the pointer over the array.
#[derive(Clone, Default)]
struct TextBoxes {
    single: Vec<Vec<Vec2>>,
    arrays: Vec<TextArray>,
}

/// The text boxes of a block array: those of its first copy, the box around them all, and how the
/// other copies are placed.
#[derive(Clone)]
struct TextArray {
    boxes: Vec<Vec<Vec2>>,
    bounds: Bounds2,
    /// How far each column and each row is from the one before.
    step: (Vec2, Vec2),
    /// Columns and rows, 1 or more each.
    size: (u32, u32),
}

impl TextBoxes {
    /// The boxes that can reach `win` (all of them when `None`). No more than
    /// [`MAX_BLOCK_TEXT_WORK`] copies are looked at, and as many boxes given.
    /// Each is made when it is asked for, so a pick stops at the first box it is in.
    fn near(&self, win: Option<Bounds2>) -> impl Iterator<Item = Vec<Vec2>> + '_ {
        let reaches = move |b: &Bounds2| win.is_none_or(|w| b.intersects(&w));
        let single = self.single.iter().filter(move |o| reaches(&Bounds2::from_points(o.iter().copied()))).cloned();
        let copies = self.arrays.iter().flat_map(move |a| {
            let (cols, rows) = win.map_or((0..a.size.0, 0..a.size.1), |w| a.copies_near(&w));
            // With no column in reach no copy comes out, and the limit below would not count the rows.
            let rows = if cols.is_empty() { 0..0 } else { rows };
            rows.flat_map(move |r| cols.clone().map(move |c| (a, a.offset(c, r))))
        });
        let arrays = copies
            .take(MAX_BLOCK_TEXT_WORK)
            .filter(move |(a, off)| reaches(&Bounds2 { min: a.bounds.min + *off, max: a.bounds.max + *off }))
            .flat_map(|(a, off)| a.boxes.iter().map(move |o| o.iter().map(|q| *q + off).collect()))
            .take(MAX_BLOCK_TEXT_WORK);
        single.chain(arrays)
    }

    /// Add `placed`, the boxes of the first copy of the block reference `ins` in drawing
    /// coordinates, for each of its copies. `to` places the reference in the drawing.
    fn add_copies(&mut self, ins: &cadcraft_doc::Insert, to: cadcraft_geom::Mat3, mut placed: Vec<Vec<Vec2>>) {
        let (rows, cols) = ins.array_size();
        if (rows, cols) == (1, 1) {
            self.single.append(&mut placed);
        } else if !placed.is_empty() {
            // (With no box placed there is none to repeat, only copies to go through.)
            let step = (to.apply_vec(ins.copy_offset(0, 1)), to.apply_vec(ins.copy_offset(1, 0)));
            // Copies on top of each other are one.
            let count = |step: Vec2, n: u32| if step == Vec2::ZERO { 1 } else { n };
            self.arrays.push(TextArray {
                bounds: Bounds2::from_points(placed.iter().flatten().copied()),
                boxes: placed,
                step,
                size: (count(step.0, cols), count(step.1, rows)),
            });
        }
    }

    fn bytes(&self) -> usize {
        let boxes = |b: &[Vec<Vec2>]| b.iter().map(|o| size_of::<Vec<Vec2>>() + size_of_val(&**o)).sum::<usize>();
        boxes(&self.single) + self.arrays.iter().map(|a| size_of::<TextArray>() + boxes(&a.boxes)).sum::<usize>()
    }
}

impl TextArray {
    /// How far the copy in column `c` and row `r` is from the first. A step too long for a number
    /// (infinite) moves nothing in the first column or row, where 0 times it would be no number.
    fn offset(&self, c: u32, r: u32) -> Vec2 {
        let along = |step: Vec2, n: u32| if n == 0 { Vec2::ZERO } else { step * f64::from(n) };
        along(self.step.0, c) + along(self.step.1, r)
    }

    /// The columns and rows that hold every copy whose boxes can reach `win`, and perhaps a few
    /// more.
    fn copies_near(&self, win: &Bounds2) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
        let (cols, rows) = self.size;
        // One row or one column runs along its own step alone: across it there is nothing to count.
        let (col, row) = match self.size {
            (_, 1) => (self.step.0, self.step.0.perp()),
            (1, _) => (self.step.1.perp(), self.step.1),
            _ => self.step,
        };
        let det = col.cross(row);
        // Copies on top of each other or along one line: look at each.
        if det.abs() <= 1e-9 * col.len() * row.len() {
            return (0..cols, 0..rows);
        }
        // The offsets that bring the first copy to `win`, counted in columns and rows.
        let offsets = Bounds2 { min: win.min - self.bounds.max, max: win.max - self.bounds.min };
        let counts = offsets.corners().map(|o| Vec2::new(o.cross(row) / det, col.cross(o) / det));
        if !counts.iter().all(|c| c.is_finite()) {
            return (0..cols, 0..rows);
        }
        let b = Bounds2::from_points(counts);
        // One more on each side for rounding; `as` keeps a number too large at the largest `u32`.
        let range = |lo: f64, hi: f64, n: u32| (lo.floor() - 1.0).max(0.0) as u32..((hi.ceil() + 2.0).max(0.0) as u32).min(n);
        (range(b.min.x, b.max.x, cols), range(b.min.y, b.max.y, rows))
    }
}

/// The outlines (closed, in drawing coordinates) of the boxes around the text of a dimension,
/// multileader or block reference (its attributes, its block's own text and the text of the
/// block references nested in it), turned with the text. Points are picked inside them; window, crossing and fence selection test them with the
/// object's lines.
fn text_outlines_of(d: &Drawing, e: &Entity, view: &ViewportBounds<'_>) -> TextBoxes {
    let single = match &e.kind {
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
        EntityKind::Insert(ins) => return insert_text_outlines(d, e, ins, view),
        _ => Vec::new(),
    };
    TextBoxes { single, arrays: Vec::new() }
}

/// The most work the text boxes of one block reference take per selection test: each attribute,
/// each block object looked at inside a nested block (the objects of the reference's own block
/// are not counted), each nested reference entered (in every copy of a block array) and each box
/// placed counts one. Nested and arrayed references in a hostile file then cost a bounded number
/// of box tests per pick; text past it is picked on its strokes only. An array's own text is
/// placed once however many copies it has, and is bounded by the copies a test looks at
/// ([`TextBoxes::near`]).
const MAX_BLOCK_TEXT_WORK: usize = 100_000;

/// What the text boxes of one block reference have used: the work left, the box of each block
/// object's text in block coordinates (laid out once however many copies and nested references
/// of this one reference draw it), and the boxes placed so far, in drawing coordinates.
struct BlockTextWork {
    left: usize,
    boxes: std::collections::HashMap<*const Entity, Option<Vec<Vec2>>>,
    out: TextBoxes,
}

impl BlockTextWork {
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
fn insert_text_outlines(d: &Drawing, e: &Entity, ins: &cadcraft_doc::Insert, view: &ViewportBounds<'_>) -> TextBoxes {
    let mut work = BlockTextWork { left: MAX_BLOCK_TEXT_WORK, boxes: std::collections::HashMap::new(), out: TextBoxes::default() };
    reference_text_outlines(d, ins, cadcraft_geom::Mat3::IDENTITY, (&e.common.layer, "0"), 0, view, &mut work);
    work.out
}

/// The first attribute definition of each tag in `block`, by its properties.
pub(crate) fn attribute_definitions(block: Option<&std::sync::Arc<cadcraft_doc::Block>>) -> AttributeDefinitions<'_> {
    let mut definitions = std::collections::BTreeMap::new();
    for part in block.into_iter().flat_map(|b| b.entities.iter()) {
        if let EntityKind::AttDef(definition) = &part.kind {
            definitions.entry(cadcraft_doc::TagKey(&definition.tag)).or_insert(&part.common);
        }
    }
    definitions
}
pub(crate) type AttributeDefinitions<'a> = std::collections::BTreeMap<cadcraft_doc::TagKey<'a>, &'a cadcraft_doc::Common>;

/// Whether the attribute `a` of a block reference is drawn under `attmode` (ATTMODE), its block's
/// definitions being `definitions`. `layer` is the layer the reference draws on and `outer` is
/// what layer 0 means where the reference is; `frozen` are the layers frozen in the viewport.
pub(crate) fn attribute_drawn(
    d: &Drawing,
    a: &cadcraft_doc::Attrib,
    definitions: &AttributeDefinitions<'_>,
    (layer, outer): (&str, &str),
    attmode: i64,
    frozen: &[String],
) -> bool {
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
    cadcraft_render::attribute_shown(a.invisible, attmode)
        && !a.modes.hidden
        && definition.is_none_or(|common| common.visible)
        && crate::snap::layer_drawn(d, layer, frozen)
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
    work: &mut BlockTextWork,
) {
    // The renderer's hit geometry already clips these glyphs. An unclipped synthetic box would
    // bring back text that the clip hides. Past the deepest level the renderer draws nothing.
    if ins.clip.as_ref().is_some_and(cadcraft_doc::ClipBoundary::active) || depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return;
    }
    // The attributes ATTDISP shows, as the renderer draws them.
    let attmode = d.header.i64("ATTMODE", 1);
    let block = d.block(&ins.block);
    let definitions = attribute_definitions(block);
    let mut attributes: Vec<Vec<Vec2>> = Vec::new();
    for a in &ins.attribs {
        if !work.take() {
            break;
        }
        let shown = attribute_drawn(d, a, &definitions, (layer, outer), attmode, view.frozen());
        if let Some(o) = shown.then(|| attribute_box(d, a)).flatten() {
            attributes.push(o.into_iter().map(|q| to.apply(q)).collect());
        }
    }
    // Every copy of an array shows them, also when the block is missing.
    work.out.add_copies(ins, to, attributes);
    let Some(blk) = block else { return };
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
        if !crate::snap::drawn_inside(d, be, layer, view.frozen()) {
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
        let o = work.boxes.entry(std::ptr::from_ref::<Entity>(be)).or_insert_with(|| match &be.kind {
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
        });
        boxes.extend(o.clone());
    }
    // The block's own boxes before any nested reference is entered, so the work a large nested
    // reference takes cannot leave them out. Those of an array are placed for its first copy, the
    // others being moved from it.
    if !boxes.is_empty()
        && let Some(first) = ins.copy_transforms(blk.base.xy()).next()
    {
        let m = to.then_before(first);
        let mut placed = Vec::with_capacity(boxes.len());
        for o in &boxes {
            // Each box placed is one unit of work.
            if !work.take() {
                break;
            }
            placed.push(o.iter().map(|q| m.apply(*q)).collect::<Vec<Vec2>>());
        }
        work.out.add_copies(ins, to, placed);
    }
    // Every nested reference entered takes one unit of work, so a huge array costs no more than
    // the work left.
    if !nested_refs.is_empty() {
        for copy in ins.copy_transforms(blk.base.xy()) {
            let m = to.then_before(copy);
            for &(nested, inner) in &nested_refs {
                // Each nested reference entered is one unit of work.
                if !work.take() {
                    return;
                }
                reference_text_outlines(d, nested, m, (inner, layer), depth + 1, view, work);
            }
        }
    }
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

fn closed(c: [Vec2; 4]) -> Vec<Vec2> {
    vec![c[0], c[1], c[2], c[3], c[0]]
}

/// What window, crossing and fence selection test: the object's hit geometry, the edges of a wide
/// polyline's band ([`band_edges`]) and, for a dimension, multileader or block reference, the boxes
/// around its text (so a fence across a block's text selects it although the block also draws lines
/// elsewhere).
/// Of a block reference (`near`) only what can lie where the test looks.
fn selection_polylines<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, near: Option<&InsertNear<'_>>) -> Vec<Vec<Vec2>> {
    near.map_or_else(|| selection_polylines_of(d, e, view, tol, false), InsertNear::polylines)
}

/// All of [`selection_polylines`], for a window that must hold them (`finite` true) leaving out a block
/// reference's rays and infinite lines, as the box of [`in_window_in`] does: the bounds of a block
/// do not reach along them, so nothing of them has to lie inside the window.
fn selection_polylines_of<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, finite: bool) -> Vec<Vec<Vec2>> {
    let mut polys = if matches!(e.kind, EntityKind::Insert(_)) {
        // Including the boundary of an XCLIP whose frame is hidden: it selects the reference.
        let hit = insert_lines(d, e, tol, view.frozen());
        if finite { hit.polys.finite_vecs() } else { hit.polys.to_vecs() }
    } else if matches!(e.kind, EntityKind::MText(_))
        && let Some(outline) = drawn_text_box(d, e, view.frozen())
    {
        // Only a selection: a hatch filled again around an MTEXT traces its document box.
        vec![outline]
    } else {
        hit_polylines_in(d, e, view, tol)
    };
    polys.extend(band_edges(d, e, tol));
    if let Some(hit) = text_outlines(d, e, view, tol) {
        polys.extend(hit.text.near(None));
    }
    polys
}

/// Whether the crossing window with corners `pts`, inside the box of the TEXT or MTEXT `e`, selects
/// it: for an MTEXT the window has to lie inside what is drawn ([`drawn_text_box`]), as its box can
/// count lines that are not.
fn in_plain_text(d: &Drawing, e: &Entity, frozen: &[String], pts: &[Vec2]) -> bool {
    match e.kind {
        EntityKind::Text(_) => true,
        EntityKind::MText(_) => drawn_text_box(d, e, frozen).is_none_or(|o| pts.iter().all(|p| point_in_polygon(&o, *p))),
        _ => false,
    }
}

/// Whether the points `pts` (a crossing box's corners or a crossing polygon) lie wholly inside
/// the text of a dimension, multileader or block reference (one box around its text), or inside
/// what a block reference fills (its SOLIDs, TRACEs, solid hatches and wipeouts, as
/// [`insert_fill_hits_box`] counts them for a crossing window), as a crossing inside
/// plain text or a SOLID selects it. Their empty space, which their bounding box also covers,
/// selects nothing.
fn wholly_inside<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, pts: &[Vec2], near: Option<&InsertNear<'_>>) -> bool {
    if !matches!(e.kind, EntityKind::Dimension(_) | EntityKind::Insert(_) | EntityKind::MLeader(_)) || pts.is_empty() {
        return false;
    }
    let around = Bounds2::from_points(pts.iter().copied());
    if text_outlines(d, e, view, tol).is_some_and(|hit| hit.text.near(Some(around)).any(|o| pts.iter().all(|p| point_in_polygon(&o, *p)))) {
        return true;
    }
    let Some(near) = near else { return false };
    let list = near.with(Part::Whole);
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

/// Whether the drawing shows `e`: it is visible ([`Drawing::is_visible`]), or it is a block
/// reference on a layer that is off whose block has something on a layer of its own that is on,
/// which the renderer still draws. `frozen` are the layers frozen in the viewport looked through;
/// whether the layer of `e` itself is one of them is the caller's to check.
pub(crate) fn shown(d: &Drawing, e: &Entity, frozen: &[String]) -> bool {
    Shown::new(d, frozen).shows(e)
}

/// Answers [`shown`] and [`selectable`] for the many objects of one query. A layer of furniture
/// turned off can hold thousands of references to a large block: its objects are gone through
/// once for each layer the references are on, not once for each reference.
pub(crate) struct Shown<'a> {
    d: &'a Drawing,
    frozen: &'a [String],
    /// Whether anything of a block itself is drawn, by the block, the layer of its reference and
    /// the tags of the reference's attributes (which take the place of the block's constant ones).
    blocks: std::cell::RefCell<std::collections::HashMap<(String, String, Vec<String>), bool>>,
    definitions: std::cell::RefCell<std::collections::HashMap<String, AttributeDefinitions<'a>>>,
}

impl<'a> Shown<'a> {
    pub(crate) fn new(d: &'a Drawing, frozen: &'a [String]) -> Self {
        Shown { d, frozen, blocks: Default::default(), definitions: Default::default() }
    }
    /// [`shown`].
    pub(crate) fn shows(&self, e: &Entity) -> bool {
        self.d.is_visible(e) || matches!(&e.kind, EntityKind::Insert(ins) if self.d.in_extents(e) && self.draws(&e.common.layer, ins))
    }
    /// Whether the block reference `ins`, on `layer`, draws anything: an object of its block or of
    /// one nested in it, or an attribute.
    fn draws(&self, layer: &str, ins: &cadcraft_doc::Insert) -> bool {
        let (d, frozen) = (self.d, self.frozen);
        let key = (ins.block.clone(), layer.to_string(), ins.attribs.iter().map(|a| a.tag.clone()).collect());
        let of_block = || crate::snap::block_draws(d, ins, layer, frozen, 0, &mut { crate::snap::MAX_BLOCK_LEAVES });
        if *self.blocks.borrow_mut().entry(key).or_insert_with(of_block) {
            return true;
        }
        if ins.attribs.is_empty() {
            return false;
        }
        let mut definitions = self.definitions.borrow_mut();
        let definitions = definitions.entry(ins.block.clone()).or_insert_with(|| attribute_definitions(d.block(&ins.block)));
        crate::snap::attributes_draw(d, ins, definitions, (layer, "0"), frozen)
    }
    /// [`selectable`] in `space`.
    pub(crate) fn selectable(&self, space: &Space, e: &Entity) -> bool {
        !on_frozen_layer(self.frozen, e)
            && (!kept_as_read(&e.kind) || (proxies_pickable() && is_drawn_proxy(&e.kind)))
            && !is_sheet_viewport(space, e)
            && self.shows(e)
    }
}

/// Whether a selection can take `e`: the drawing shows it ([`shown`]), it is not
/// on one of the layers in `frozen`, the layers frozen in the layout viewport the selection is
/// made through ([`crate::DocState::viewport_frozen`]; empty anywhere else), and commands can
/// edit it. A viewport shows model space, so `frozen` goes with a selection in model space only.
/// A layout's own viewport (id 1) is neither drawn nor selected ([`is_sheet_viewport`]). A proxy (or
/// another record CADCraft keeps as it was read) is drawn and snapped to, but never
/// selected: commands can't edit it, and saving writes its record as it was read.
pub(crate) fn selectable(d: &Drawing, space: &Space, e: &Entity, frozen: &[String]) -> bool {
    Shown::new(d, frozen).selectable(space, e)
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

/// Whether an MTEXT's contents draw nothing (empty, or only spaces, `\~` and formatting codes that
/// draw no line, see [`cadcraft_geom::is_blank_mtext`]): it has no glyph strokes, and the
/// document's bounds for it are empty so it stays out of the drawing extents. The same test as those bounds use, so a text without bounds always has a frame.
fn is_blank_mtext(t: &cadcraft_doc::MText) -> bool {
    cadcraft_geom::is_blank_mtext(&t.contents)
}

/// The frame a blank MTEXT is picked in (#2810), for a top-level MTEXT and for a multileader's
/// MTEXT content: its insertion point, rotation and the box before turning (`x0, x1, y0, y1`
/// about the insertion point): its width (the text height when it has none) by its text height
/// (the one it is laid out at, [`Drawing::mtext_height`]), placed by its attachment point, at the
/// size it draws at the current annotation scale (the shared `anno_scaled`, which also moves a
/// multileader's text about its landing). `None` for any other entity, a multileader without text
/// content, a blank MTEXT without a usable position, or an annotative one the current annotation
/// scale hides.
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
    // A text stored without a height (0, read as 1e-9) is framed at the height it is laid out at.
    let h = d.mtext_height(t);
    if !t.insert.xy().is_finite() || !t.rotation.is_finite() {
        return None;
    }
    let w = if t.width.is_finite() && t.width > 0.0 { t.width } else { h };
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

/// The box of a dimension drawn from its definition whose text can stand past the document's box
/// ([`entity_bounds`]), which has room only beside the definition points
/// ([`cadcraft_render::dimension_past_its_box`] says which: a linear or aligned one that may move
/// its text off the dimension line, and any whose text style fixes the height of its text). The
/// text's part is its turned box, which a pick tests. `None` for any other object; a dimension
/// drawn from its block is measured by the block.
fn moved_dimension_box(d: &Drawing, e: &Entity) -> Option<Bounds2> {
    let dm = cadcraft_render::dimension_past_its_box(d, e, || d.anno_shown(e))?;
    let g = cadcraft_render::dimension_in_space(d, &dm, d.space_of(e.handle).is_some_and(|s| s.is_paper()));
    let text = text_box(g.text.iter().chain(g.text_glyphs.iter().flatten()).flatten().copied(), g.text_angle);
    Some(Bounds2::from_points(g.lines.iter().chain(&text).flatten().copied().filter(|p| p.is_finite())))
}

/// The lines a feature control frame draws around its cells; a frame with no text is the point it
/// stands at.
fn frame_lines(g: cadcraft_doc::GdtLayout) -> Vec<Vec<Vec2>> {
    if g.rows.is_empty() {
        return vec![closed(g.bounds.corners())];
    }
    g.frame.into_iter().filter_map(|p| if let cadcraft_doc::GdtPrim::Line(l) = p { Some(l) } else { None }).collect()
}

/// Drawn bounds extended by the text a dimension moves off its line, by what the dimensions in a
/// block reference's blocks draw past its box ([`cadcraft_render::dimension_room`]) and by a blank
/// MTEXT frame, including a multileader's text content. A tolerance frame's are measured with its
/// font: the document's box ([`entity_bounds`]) only estimates the width of its text. Use the same
/// bounds for a scan and for the spatial index.
pub(crate) fn pick_bounds(d: &Drawing, e: &Entity, drawn: Bounds2) -> Bounds2 {
    pick_bounds_with(d, e, drawn, |ins, paper| room_cache::dimension_room(d, ins, paper))
}

/// [`pick_bounds`] with `room` giving what the dimensions in the blocks of a block reference draw
/// past its box, of the reference as it draws and whether it is in paper space.
pub(crate) fn pick_bounds_with(d: &Drawing, e: &Entity, drawn: Bounds2, room: impl FnOnce(&cadcraft_doc::Insert, bool) -> Bounds2) -> Bounds2 {
    if let EntityKind::Tolerance(t) = &e.kind {
        let frame = cadcraft_render::tolerance_in(d, t).bounds;
        return if frame.min.is_finite() && frame.max.is_finite() { frame } else { drawn };
    }
    let drawn = moved_dimension_box(d, e).map_or(drawn, |b| drawn.union(&b));
    let drawn = drawn.union(&reference_room(d, e, room));
    match blank_mtext_box(d, e) {
        Some(frame) => drawn.union(&frame),
        None => drawn,
    }
}

/// What the dimensions in the blocks of top-level block reference `e` draw past its box, from
/// `room` ([`pick_bounds_with`]) with the reference as it draws at the current annotation scale;
/// empty for any other object and for a reference that scale hides.
fn reference_room(d: &Drawing, e: &Entity, room: impl FnOnce(&cadcraft_doc::Insert, bool) -> Bounds2) -> Bounds2 {
    let EntityKind::Insert(stored) = &e.kind else { return Bounds2::EMPTY };
    let paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
    match d.anno_draw(e) {
        cadcraft_doc::AnnoDraw::Plain => room(stored, paper),
        cadcraft_doc::AnnoDraw::Hidden => Bounds2::EMPTY,
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => match &d.anno_placed(e, factor, by).kind {
            EntityKind::Insert(scaled) => room(scaled, paper),
            _ => Bounds2::EMPTY,
        },
    }
}

/// The room the dimensions of block definitions take past the boxes the document gives them
/// ([`cadcraft_render::DimensionRoom`]), kept between calls: measuring it lays out the text of
/// each such dimension, and a pick in a space too small to index ([`spatial::MIN_INDEXED`])
/// measures each block reference again. Reused only while what it was measured from is the
/// same: every block definition (by identity, as [`hit_geom_cache`] keys its entries), the
/// header, the layers, the text and dimension styles and the fonts.
mod room_cache {
    use std::sync::{Arc, Mutex, PoisonError, Weak};

    use cadcraft_doc::{Block, DimStyle, Drawing, Header, Insert, Layer, NamedList, TextStyle};
    use cadcraft_geom::Bounds2;
    use cadcraft_render::DimensionRoom;

    /// What the room depends on besides the block references.
    struct Context {
        /// Every block definition by name and identity: an allocation outlives its block while a
        /// `Weak` to it lives, so no other block can take its address.
        blocks: Vec<(String, Weak<Block>)>,
        header: Header,
        layers: NamedList<Layer>,
        text_styles: NamedList<TextStyle>,
        dim_styles: NamedList<DimStyle>,
        fonts: [u64; 3],
    }

    impl Context {
        fn new(d: &Drawing) -> Context {
            Context {
                blocks: d.blocks.iter().map(|(name, b)| (name.clone(), Arc::downgrade(b))).collect(),
                header: d.header.clone(),
                layers: d.layers.clone(),
                text_styles: d.text_styles.clone(),
                dim_styles: d.dim_styles.clone(),
                fonts: cadcraft_fonts::ttf::revision(),
            }
        }

        fn matches(&self, d: &Drawing) -> bool {
            self.blocks.len() == d.blocks.len()
                && self.blocks.iter().zip(d.blocks.iter()).all(|((ka, a), (kb, b))| ka == kb && Weak::as_ptr(a) == Arc::as_ptr(b))
                && self.header == d.header
                && self.layers == d.layers
                && self.text_styles == d.text_styles
                && self.dim_styles == d.dim_styles
                && self.fonts == cadcraft_fonts::ttf::revision()
        }
    }

    static CACHE: Mutex<Option<(Context, DimensionRoom)>> = Mutex::new(None);

    /// [`cadcraft_render::dimension_room`] of `ins` in `d`, from what earlier calls measured of
    /// the same blocks.
    pub(super) fn dimension_room(d: &Drawing, ins: &Insert, paper: bool) -> Bounds2 {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if !cache.as_ref().is_some_and(|(context, _)| context.matches(d)) {
            *cache = Some((Context::new(d), DimensionRoom::default()));
        }
        match cache.as_mut() {
            Some((_, room)) => cadcraft_render::dimension_room(d, ins, paper, room),
            None => Bounds2::EMPTY,
        }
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
/// holds these. A selection that only has to touch an MTEXT tests the box around these
/// ([`drawn_text_box`]).
fn drawn_text(d: &Drawing, e: &Entity) -> Option<Vec<Vec<Vec2>>> {
    // A text frame is drawn too: its corners go with the letters.
    let framed = matches!(&e.kind, EntityKind::MText(t) if e.mtext_as_drawn(t).framed());
    drawn_text_placed(d, e, framed).map(|(mut strokes, _, corners)| {
        if framed {
            strokes.push(corners);
        }
        strokes
    })
}

/// Whether the block reference `ins` carries attributes or draws text or a tolerance frame
/// (directly or in a nested block, including inside a proxy's graphics).
fn insert_has_text_or_tolerance(d: &Drawing, ins: &cadcraft_doc::Insert) -> bool {
    fn walk(d: &Drawing, ins: &cadcraft_doc::Insert, depth: usize, seen: &mut std::collections::HashSet<String>) -> bool {
        if !ins.attribs.is_empty() {
            return true;
        }
        if depth >= cadcraft_doc::MAX_BLOCK_DEPTH || !seen.insert(ins.block.to_ascii_uppercase()) {
            return false;
        }
        let Some(blk) = d.block(&ins.block) else { return false };
        blk.entities.iter().any(|be| has_part(d, be, depth, seen))
    }
    fn has_part(d: &Drawing, be: &Entity, depth: usize, seen: &mut std::collections::HashSet<String>) -> bool {
        match &be.kind {
            EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Tolerance(_) => true,
            EntityKind::Insert(inner) => walk(d, inner, depth + 1, seen),
            EntityKind::Unknown(u) => u.graphics.iter().any(|g| has_part(d, g, depth, seen)),
            _ => false,
        }
    }
    walk(d, ins, 0, &mut std::collections::HashSet::new())
}

/// Drawn finite polylines for an entity whose document box ([`entity_bounds`]) can overestimate
/// what is actually drawn: top-level text, tolerance frames, and block references holding them.
/// Heavy references are skipped so hostile arrays or deep block trees stay bounded.
fn window_drawn_polylines(d: &Drawing, e: &Entity, view: &ViewportBounds<'_>, tol: f64) -> Option<Vec<Vec<Vec2>>> {
    if let Some(strokes) = drawn_text(d, e) {
        return Some(strokes);
    }
    let polys = match &e.kind {
        EntityKind::Tolerance(_) if object_weight(e) < HEAVY => {
            let list = cadcraft_render::build_entities(
                d,
                std::iter::once(e),
                &cadcraft_render::Options { tolerance: tol, linetypes: false, ..Default::default() },
            );
            insert_polylines(&list).finite_vecs()
        }
        EntityKind::Insert(ins) if insert_has_text_or_tolerance(d, ins) && !heavy(d, ins) => {
            insert_lines(d, e, tol, view.frozen()).polys.finite_vecs()
        }
        _ => return None,
    };
    (!polys.is_empty() && polys.iter().any(|pl| !pl.is_empty()) && polys.iter().flatten().all(|p| p.is_finite())).then_some(polys)
}

/// The box a click picks a top-level TEXT, ATTDEF or MTEXT in, turned with the line as it is
/// drawn: around what it draws ([`drawn_text`]) and the point a single line is placed from (its
/// insertion point, or its alignment point when justified) or the background of an MTEXT, which
/// hides what is behind it. The document's box ([`entity_bounds`]) reaches well past the letters,
/// since it allows every character the widest glyph's room, so a click in the empty space beside a
/// text, or below the last line of an MTEXT, took the text over a line drawn there. `None` for any
/// other entity and for text that draws nothing or, for an MTEXT, is blank.
///
/// An MTEXT's is kept (`hit_geom_cache`, for the layers in `frozen`): laying out a long note takes
/// milliseconds, and the rollover highlight asks on every cursor move over it.
fn drawn_text_box(d: &Drawing, e: &Entity, frozen: &[String]) -> Option<Vec<Vec2>> {
    let outline = || {
        let (strokes, angle, more) = drawn_text_placed(d, e, true)?;
        text_box(strokes.into_iter().flatten().chain(more), angle)
    };
    match e.kind {
        EntityKind::Text(_) | EntityKind::AttDef(_) => outline(),
        // The box is the same at every tolerance.
        EntityKind::MText(_) => {
            let boxes = || TextBoxes { single: outline().into_iter().collect(), arrays: Vec::new() };
            let hit = hit_geom_cache::get_with(d, e, 0.0, frozen, Part::Text, || hit_geom_cache::Hit::text_only(boxes()));
            hit.text.near(None).next()
        }
        _ => None,
    }
}

/// [`drawn_text`], the angle its line is drawn at (for Aligned and Fit text, the direction from
/// its first point to its second, whatever rotation is stored, as the fonts place it) and what
/// else its pick box holds: the point a single-line text is placed from and, if `background` asks
/// for it, the corners of the background of an MTEXT.
fn drawn_text_placed(d: &Drawing, e: &Entity, background: bool) -> Option<(Vec<Vec<Vec2>>, f64, Vec<Vec2>)> {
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
        (strokes, if angle.is_finite() { angle } else { 0.0 }, vec![t.justify_point()])
    };
    let (strokes, angle, more) = match &e.kind {
        EntityKind::Text(t) if e.common.matches_layout_orientation() => line(&cadcraft_doc::Text { rotation: 0.0, ..t.clone() }, &t.value),
        EntityKind::Text(t) => line(t, &t.value),
        EntityKind::AttDef(a) => line(&a.text, &a.tag),
        EntityKind::MText(t) => {
            let t = &*e.mtext_as_drawn(t);
            let upright;
            let t = if e.common.matches_layout_orientation() && t.rotation != 0.0 {
                upright = cadcraft_doc::MText { rotation: 0.0, ..t.clone() };
                &upright
            } else {
                t
            };
            let l = cadcraft_render::layout_mtext_entity(d, t);
            let corners = if background { cadcraft_render::mtext_background(d, t, &l) } else { Vec::new() };
            (l.strokes, if t.rotation.is_finite() { t.rotation } else { 0.0 }, corners)
        }
        _ => return None,
    };
    // Points that aren't finite are left out; a text left with none draws nothing to hold.
    let strokes: Vec<Vec<Vec2>> =
        strokes.into_iter().map(|s| s.into_iter().filter(|p| p.is_finite()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    (!strokes.is_empty()).then_some((strokes, angle, more))
}

pub(crate) fn is_infinite(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_))
}

/// Candidates from the spatial index touching `query` (draw order, reversed when `rev`), or every
/// entity of the space when it is too small to index (or the query box isn't finite).
pub(crate) fn candidates<'a>(
    d: &'a Drawing,
    space: &Space,
    ix: &'a Option<std::sync::Arc<SpatialIndex>>,
    query: &Bounds2,
    infinite: bool,
    rev: bool,
) -> Option<Cands<'a>> {
    if let Some(ix) = ix
        && let Some(c) = ix.query(query, infinite)
    {
        let it = move |i: u32| ix.entity(i).map(|e| (e.as_ref(), Some(ix.bounds(i))));
        return Some(if rev { Box::new(c.into_iter().rev().filter_map(it)) } else { Box::new(c.into_iter().filter_map(it)) });
    }
    let store = d.space(space)?;
    if rev {
        let ents: Vec<&Entity> = store.iter().map(|e| e.as_ref()).collect();
        Some(Box::new(ents.into_iter().rev().map(|e| (e, None))))
    } else {
        Some(Box::new(store.iter().map(|e| (e.as_ref(), None))))
    }
}

/// Whether a pick at `p` takes `e`: its hit geometry ([`entity_distance`]) or an edge of a wide
/// polyline's band ([`band_edges`]) is within `aperture`.
fn pick_hits<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, p: Vec2, aperture: f64) -> bool {
    let tol = pick_tolerance(aperture);
    entity_distance_in(d, e, view, p, tol, aperture) <= aperture || band_edges(d, e, tol).iter().any(|pl| dist_to_polyline(pl, p) <= aperture)
}

/// The topmost entity within `aperture` of `p`: the one drawn last (on top in the draw order), not
/// the nearest, as AutoCAD 2024 picks (two objects under the pickbox: the one drawn later is
/// picked, and DRAWORDER changes which).
pub fn pick(d: &Drawing, space: &Space, p: Vec2, aperture: f64) -> Option<Handle> {
    pick_in(d, space, &[], p, aperture)
}

/// [`pick`] through a layout viewport: the objects on the layers in `frozen`, the layers frozen
/// in that viewport, are not drawn there and are not picked.
pub fn pick_in(d: &Drawing, space: &Space, frozen: &[String], p: Vec2, aperture: f64) -> Option<Handle> {
    let ix = spatial::index(d, space);
    pick_with(d, space, &ix, frozen, p, aperture)
}

/// The chord tolerance a pick with `aperture` measures at: a quarter of the aperture or finer,
/// the same over each twofold zoom. The hit geometry kept between picks belongs to a tolerance
/// ([`hit_geom_cache`]): following the zoom exactly, every wheel notch would make all of it again.
fn pick_tolerance(aperture: f64) -> f64 {
    let quarter = aperture / 4.0;
    // The power of two from the exponent bits: `log2` rounds up to it just below one.
    if quarter.is_normal() && quarter > 0.0 { f64::from_bits(quarter.to_bits() & f64::INFINITY.to_bits()) } else { quarter }
}

/// Candidates [`pick_with`] takes from the tree and sorts; with more, it reads the index topmost
/// first instead (see [`SpatialIndex::top_down`]).
const PICK_SORTED_MAX: usize = 1024;
/// Entities [`pick_with`] reads topmost first before it sorts the tree's candidates after all: a
/// few microseconds when none of them is a hit.
const PICK_TOP_SCAN: usize = 4096;

pub(crate) fn pick_with(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    frozen: &[String],
    p: Vec2,
    aperture: f64,
) -> Option<Handle> {
    pick_scanning(d, space, ix, frozen, p, aperture, PICK_SORTED_MAX, PICK_TOP_SCAN)
}

/// [`pick_with`] with its limits: up to `sorted_max` candidates are sorted, more are read topmost
/// first, up to `budget` of them, before the rest are sorted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_scanning(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    frozen: &[String],
    p: Vec2,
    aperture: f64,
    sorted_max: usize,
    budget: usize,
) -> Option<Handle> {
    let probe = Bounds2::new(p, p).expand(aperture);
    let query = probe.expand(aperture);
    // One viewport's boxes, and one check that the cached hit geometry is current, serve every
    // candidate, from whichever of the readings below asks.
    let view = std::cell::RefCell::new(ViewportBounds::new(frozen));
    let _cache = hit_geom_cache::scope(d, frozen);
    let shown = Shown::new(d, frozen);
    let hit = |e: &Entity, known: Option<Bounds2>| {
        let view = &mut *view.borrow_mut();
        shown.selectable(space, e)
            && (is_infinite(e) || touch_box_in(d, e, known, view).expand(aperture).intersects(&probe))
            && pick_hits(d, e, view, p, aperture)
    };
    // Candidates come topmost first: the first within the aperture is the one.
    let topmost = |ix: &SpatialIndex, cands: Vec<u32>, below: u32| {
        cands
            .into_iter()
            .rev()
            .filter(|i| *i < below)
            .filter_map(|i| ix.entity(i).map(|e| (e, ix.bounds(i))))
            .find(|(e, b)| hit(e, Some(*b)))
            .map(|(e, _)| e.handle)
    };
    if let Some(ix) = ix {
        match ix.query_at_most(&query, true, sorted_max) {
            Some(Some(cands)) => return topmost(ix, cands, u32::MAX),
            // Many candidates: the drawing is shown small and the aperture covers much of it. The
            // topmost hit is usually near the top of the draw order: look there first, and sort
            // the tree's candidates only to test the ones below those already examined.
            Some(None) => {
                if let Some(mut top) = ix.top_down(&query, true, budget) {
                    if let Some((_, e, _)) = top.by_ref().find(|(_, e, b)| hit(e, Some(*b))) {
                        return Some(e.handle);
                    }
                    let floor = top.floor();
                    if floor == 0 {
                        return None;
                    }
                    return topmost(ix, ix.query(&query, true)?, floor);
                }
            }
            None => {}
        }
    }
    candidates(d, space, ix, &query, true, true)?.find(|(e, known)| hit(e, *known)).map(|(e, _)| e.handle)
}

/// Every entity within `aperture` of `p`, topmost first (so the first is what [`pick`] chooses):
/// the objects selection cycling lists.
pub fn pick_all(d: &Drawing, space: &Space, p: Vec2, aperture: f64) -> Vec<Handle> {
    pick_all_in(d, space, &[], p, aperture)
}

/// [`pick_all`] through a layout viewport that freezes the layers in `frozen` ([`pick_in`]).
pub fn pick_all_in(d: &Drawing, space: &Space, frozen: &[String], p: Vec2, aperture: f64) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    let probe = Bounds2::new(p, p).expand(aperture);
    let Some(cands) = candidates(d, space, &ix, &probe.expand(aperture), true, true) else { return Vec::new() };
    let mut view = ViewportBounds::new(frozen);
    let _cache = hit_geom_cache::scope(d, frozen);
    let shown = Shown::new(d, frozen);
    cands
        .filter(|(e, known)| {
            shown.selectable(space, e)
                && (is_infinite(e) || touch_box_in(d, e, *known, &mut view).expand(aperture).intersects(&probe))
                && pick_hits(d, e, &mut view, p, aperture)
        })
        .map(|(e, _)| e.handle)
        .collect()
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
pub fn select_window_in(d: &Drawing, space: &Space, frozen: &[String], bx: Bounds2, crossing: bool) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    select_window_with(d, space, &ix, frozen, bx, crossing)
}

pub(crate) fn select_window_with(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    frozen: &[String],
    bx: Bounds2,
    crossing: bool,
) -> Vec<Handle> {
    let Some(cands) = candidates(d, space, ix, &bx, crossing, false) else { return Vec::new() };
    let tol = window_tol(&bx);
    let _cache = hit_geom_cache::scope(d, frozen);
    let mut view = ViewportBounds::new(frozen);
    let shown = Shown::new(d, frozen);
    cands
        .filter(|(e, known)| shown.selectable(space, e) && in_window_in(d, e, *known, &mut view, &bx, crossing, tol))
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
    // A window also holds a text, tolerance frame, or block reference holding them whose box it
    // doesn't hold when it holds what is actually drawn ([`window_drawn_polylines`], #3731, #4950).
    if !crossing {
        return !infinite
            && eb.intersects(bx)
            && window_drawn_polylines(d, e, view, tol).is_some_and(|polys| {
                let b = Bounds2::from_points(polys.into_iter().flatten());
                !b.is_empty() && bx.contains_box(&b)
            });
    }
    if !infinite && !outline_in(d, e, view, eb).intersects(bx) {
        return false;
    }
    let near = InsertNear::new(d, e, tol, view.frozen(), *bx);
    let polys = selection_polylines(d, e, view, tol, near.as_ref());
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
        || (eb.contains_box(bx)
            && (in_plain_text(d, e, view.frozen(), &bx.corners()) || wholly_inside(d, e, view, tol, &bx.corners(), near.as_ref())))
        || near.as_ref().is_some_and(|near| insert_fill_hits_box(near.with(Part::Whole), bx))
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

/// Fence selection: entities crossed by, or running along, the fence polyline.
pub fn select_fence(d: &Drawing, space: &Space, fence: &[Vec2]) -> Vec<Handle> {
    select_fence_in(d, space, &[], fence)
}

/// [`select_fence`] through a layout viewport that freezes the layers in `frozen`
/// ([`select_window_in`]).
pub fn select_fence_in(d: &Drawing, space: &Space, frozen: &[String], fence: &[Vec2]) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    select_fence_with(d, space, &ix, frozen, fence)
}

/// Fence selection for editing commands that work at crossings. Ordinary FENCE also takes
/// collinear edges.
pub(crate) fn select_fence_crossings_in(d: &Drawing, space: &Space, frozen: &[String], fence: &[Vec2]) -> Vec<Handle> {
    let ix = spatial::index(d, space);
    fence_hits_with(d, space, &ix, frozen, fence, false)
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
/// draws the sides of its outline. A wide polyline's band counts along its straight sides and the
/// ends of an open polyline ([`straight_band_overlap`]).
fn has_straight_overlap(d: &Drawing, e: &Entity, tol: f64, frozen: &[String], fence: &[Line]) -> bool {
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
        let list = cadcraft_render::build_straight_entities_in_viewport(
            d,
            std::iter::once(e),
            &cadcraft_render::Options { tolerance: tol, fill: false, ..Default::default() },
            frozen,
        );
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
    if let EntityKind::LwPolyline(p) = &e.kind
        && straight_band_overlap(d, e, p, tol, &overlaps)
    {
        return true;
    }
    e.kind.prims().into_iter().any(|p| match p {
        Prim::Seg(cadcraft_geom::Segment::Line(l)) => overlaps(l),
        Prim::Infinite { base, dir, ray } => infinite_straight_overlap(base, dir, ray, fence),
        // Each side of the outline, the one back to the first corner included; no diagonal.
        Prim::Fill(outline) => outline.iter().zip(outline.iter().cycle().skip(1)).any(|(a, b)| overlaps(Line::new(*a, *b))),
        _ => false,
    })
}

/// The lines the straight sides of the band of wide polyline `p` lie on, and the lines across the
/// two ends of an open one: the band's edges that a fence can run along. Its curved segments have
/// none (their band edges are chords), and nor have the joints between segments, which are inside
/// the band, or a segment without width.
fn straight_band_lines(p: &cadcraft_doc::LwPolyline) -> Vec<Line> {
    let pl = cadcraft_geom::Polyline { vertices: p.vertices.clone(), closed: p.closed };
    let drawn = |w: f64| if w.is_finite() { w.max(0.0) } else { 0.0 };
    let segments = pl.segments();
    let mut lines = Vec::new();
    for (i, (seg, (start, end))) in segments.iter().zip(pl.segment_widths()).enumerate() {
        let cadcraft_geom::Segment::Line(l) = seg else { continue };
        // The constant width wins, as when drawing.
        let (h0, h1) = if p.const_width > 0.0 { (p.const_width / 2.0, p.const_width / 2.0) } else { (drawn(start) / 2.0, drawn(end) / 2.0) };
        let dir = (l.b - l.a).normalized();
        if (h0 <= 0.0 && h1 <= 0.0) || !dir.is_finite() {
            continue;
        }
        let n = dir.perp();
        lines.push(Line::new(l.a + n * h0, l.b + n * h1));
        lines.push(Line::new(l.a - n * h0, l.b - n * h1));
        if !p.closed && i == 0 {
            lines.push(Line::new(l.a + n * h0, l.a - n * h0));
        }
        if !p.closed && i + 1 == segments.len() {
            lines.push(Line::new(l.b + n * h1, l.b - n * h1));
        }
    }
    lines
}

/// Whether a fence runs along a straight edge of the band of wide polyline `p` (`overlaps` says
/// whether it shares length with an edge): the edges of [`band_edges`] that lie on a line of
/// [`straight_band_lines`]. The chords of a curved segment's band and the diagonals inside the
/// band are not along a line of one, so they do not count; the piece of a side that runs on into
/// the band of the next segment, inside a corner, does.
fn straight_band_overlap(d: &Drawing, e: &Entity, p: &cadcraft_doc::LwPolyline, tol: f64, overlaps: &impl Fn(Line) -> bool) -> bool {
    let lines = straight_band_lines(p);
    if lines.is_empty() {
        return false;
    }
    // A point is on a line when it is within a rounding of the coordinates it was made from.
    let on = |q: Vec2, l: &Line| {
        let run = l.b - l.a;
        let reach = [l.a.x, l.a.y, l.b.x, l.b.y].into_iter().fold(run.len(), |m, v| m.max(v.abs())).max(1.0);
        run.len() > 0.0 && run.cross(q - l.a).abs() / run.len() <= reach * 1e-9
    };
    band_edges(d, e, tol).iter().any(|pl| {
        pl.windows(2).any(|w| match w {
            [a, b] => lines.iter().any(|l| on(*a, l) && on(*b, l)) && overlaps(Line::new(*a, *b)),
            _ => false,
        })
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

pub(crate) fn select_fence_with(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    frozen: &[String],
    fence: &[Vec2],
) -> Vec<Handle> {
    fence_hits_with(d, space, ix, frozen, fence, true)
}

fn fence_hits_with(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<SpatialIndex>>,
    frozen: &[String],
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
    let Some(cands) = candidates(d, space, ix, &probe, true, false) else { return Vec::new() };
    let _cache = hit_geom_cache::scope(d, frozen);
    let mut view = ViewportBounds::new(frozen);
    let shown = Shown::new(d, frozen);
    let mut out = Vec::new();
    for (e, known) in cands {
        // Infinite objects have no useful bounds; like window selection, test their geometry directly.
        if !shown.selectable(space, e) || (!is_infinite(e) && !touch_box_in(d, e, known, &mut view).intersects(&probe)) {
            continue;
        }
        let near = InsertNear::new(d, e, tol, frozen, probe);
        let polys = selection_polylines(d, e, &mut view, tol, near.as_ref());
        let crossed = fence_lines.iter().any(|fl| {
            polys.iter().any(|pl| {
                pl.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(p, q)| cadcraft_geom::line_line(fl, &Line::new(*p, *q)).is_some()))
            })
        });
        let along = include_overlap && !crossed && has_straight_overlap(d, e, tol, frozen, &fence_lines);
        if crossed || along {
            out.push(e.handle);
        }
    }
    out
}

/// Window polygon selection (entities entirely inside `poly`) or crossing polygon selection
/// (inside or crossing its edges). The polygon closes back to its first point.
pub fn select_polygon(d: &Drawing, space: &Space, poly: &[Vec2], crossing: bool) -> Vec<Handle> {
    select_polygon_in(d, space, &[], poly, crossing)
}

/// [`select_polygon`] through a layout viewport that freezes the layers in `frozen`
/// ([`select_window_in`]).
pub fn select_polygon_in(d: &Drawing, space: &Space, frozen: &[String], poly: &[Vec2], crossing: bool) -> Vec<Handle> {
    polygon_hits(d, space, frozen, poly, crossing, false)
}

/// A selection window turned in the drawing (a drag in a twisted view), `corners` going round it.
/// It takes what the box of [`select_window_in`] takes: a window holds what touches its sides from
/// inside, and a crossing window inside a fill or a text selects it.
pub(crate) fn select_turned_window_in(d: &Drawing, space: &Space, frozen: &[String], corners: &[Vec2; 4], crossing: bool) -> Vec<Handle> {
    polygon_hits(d, space, frozen, corners, crossing, true)
}

/// [`select_polygon_in`]; with `turned_window`, by the rules of [`select_turned_window_in`].
fn polygon_hits(d: &Drawing, space: &Space, frozen: &[String], poly: &[Vec2], crossing: bool, turned_window: bool) -> Vec<Handle> {
    let (Some(first), true) = (poly.first(), poly.len() >= 3) else { return Vec::new() };
    let ix = spatial::index(d, space);
    let pb = Bounds2::from_points(poly.iter().copied());
    let tol = (pb.width() + pb.height()).max(1e-9) / 2000.0;
    // The rounding a turned window's corners carry: what is this near a side is on it.
    let reach = poly.iter().fold(0.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let eps = if turned_window { ((pb.width() + pb.height()) * 1e-9).max(reach * f64::EPSILON * 16.0) } else { 0.0 };
    let probe = pb.expand(eps);
    let Some(cands) = candidates(d, space, &ix, &probe, crossing, false) else { return Vec::new() };
    let edges: Vec<Line> =
        poly.windows(2).filter_map(|w| Some(Line::new(*w.first()?, *w.get(1)?))).chain(poly.last().map(|l| Line::new(*l, *first))).collect();
    let _cache = hit_geom_cache::scope(d, frozen);
    let mut view = ViewportBounds::new(frozen);
    let shown = Shown::new(d, frozen);
    let mut out = Vec::new();
    for (e, known) in cands {
        let infinite = is_infinite(e);
        if !shown.selectable(space, e) || (infinite && !crossing) {
            continue;
        }
        let eb = if crossing { touch_box_in(d, e, known, &mut view) } else { bounds_in(d, e, known, &mut view) };
        let boxed = infinite || if crossing { eb.intersects(&probe) } else { probe.contains_box(&eb) };
        let inside = |p: Vec2| point_in_polygon(poly, p) || (turned_window && edges.iter().any(|f| f.dist(p) <= eps));
        let test = |polys: &[Vec<Vec2>]| {
            let crosses = polys.iter().any(|pl| {
                pl.windows(2).any(|w| {
                    w.first().zip(w.get(1)).is_some_and(|(p, q)| edges.iter().any(|f| cadcraft_geom::line_line(f, &Line::new(*p, *q)).is_some()))
                })
            });
            let mut pts = polys.iter().flatten();
            if crossing {
                crosses || pts.any(|p| inside(*p))
            } else {
                // A window is convex: with every point inside it, nothing leaves it.
                (turned_window || !crosses) && !polys.is_empty() && pts.all(|p| inside(*p))
            }
        };
        // A crossing polygon reads what lies in its box; a window polygon has to hold all of it.
        let near = if boxed && crossing { InsertNear::new(d, e, tol, frozen, probe) } else { None };
        let mut hit = boxed
            && if crossing {
                test(&selection_polylines(d, e, &mut view, tol, near.as_ref()))
                    || (eb.contains_box(&pb) && wholly_inside(d, e, &mut view, tol, poly, near.as_ref()))
            } else {
                test(&selection_polylines_of(d, e, &mut view, tol, turned_window))
            };
        // A window polygon also holds a text, tolerance frame, or block reference holding them
        // whose box it doesn't hold when it holds what is actually drawn (#3731, #4950).
        if !hit && !crossing && eb.intersects(&probe) {
            hit = window_drawn_polylines(d, e, &view, tol).is_some_and(|polys| test(&polys));
        }
        if !hit && turned_window && crossing {
            hit = turned_window_inside(d, e, view.frozen(), &eb, &pb, poly)
                || near.as_ref().is_some_and(|near| insert_fill_hits_polygon(near.with(Part::Whole), poly));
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

/// [`select_group`] through a layout viewport that freezes the layers in `frozen`: the group's
/// objects on those layers are left out.
pub fn select_group_in(d: &Drawing, space: &Space, frozen: &[String], name: &str) -> Option<Vec<Handle>> {
    let g = d.groups.iter().find(|g| g.name.eq_ignore_ascii_case(name.trim()))?;
    let store = d.space(space)?;
    let shown = Shown::new(d, frozen);
    Some(g.members.iter().copied().filter(|h| store.get(*h).is_some_and(|e| shown.selectable(space, e))).collect())
}

/// The area a selection was made with: a window's box, or a polygon closed back to its first
/// point. STRETCH moves the vertices inside it.
#[derive(Clone, Debug, PartialEq)]
pub enum SelectArea {
    Box(Bounds2),
    Polygon(Vec<Vec2>),
}

impl SelectArea {
    pub fn contains(&self, p: Vec2) -> bool {
        match self {
            SelectArea::Box(bx) => bx.contains(p),
            SelectArea::Polygon(poly) => point_in_polygon(poly, p),
        }
    }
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
            SelectKind::Group => return Prompt::new("Enter group name", Accept::TEXT).quoted_name(),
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
    /// [`SelectMode::select`] through a layout viewport: the objects on the layers in `frozen`,
    /// the layers frozen in that viewport, are not drawn there and are not selected.
    pub fn select_in(&self, d: &Drawing, space: &Space, frozen: &[String]) -> Option<Vec<Handle>> {
        match (self.kind, self.pts.as_slice()) {
            (SelectKind::Window | SelectKind::Crossing, [a, b, ..]) => {
                Some(select_window_in(d, space, frozen, Bounds2::new(*a, *b), self.kind == SelectKind::Crossing))
            }
            (SelectKind::Box, [a, b, ..]) => Some(select_window_in(d, space, frozen, Bounds2::new(*a, *b), b.x < a.x)),
            (SelectKind::Fence, pts) if pts.len() >= 2 => Some(select_fence_in(d, space, frozen, pts)),
            (SelectKind::WPolygon | SelectKind::CPolygon, pts) if pts.len() >= 3 => {
                Some(select_polygon_in(d, space, frozen, pts, self.kind == SelectKind::CPolygon))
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

    /// Text that DIMTMOVE 1 or 2 moves off the dimension line is picked where it is drawn, also
    /// past the room the document's box has round the definition points (#2513).
    #[test]
    fn text_a_dimension_moves_off_its_line_is_picked_on_it() {
        for text_move in [1, 2] {
            for line in [0.30, -0.30] {
                let mut d = Drawing::new_metric();
                let mut style = cadcraft_doc::DimStyle { name: "Plan".into(), ..Default::default() };
                (style.scale, style.text_height, style.text_gap, style.arrow_size) = (50.0, 0.0025, 0.0008, 0.0015);
                (style.ext_extend, style.text_above, style.decimals, style.text_move) = (0.0015, 1, 2, text_move);
                (style.text_inside_horizontal, style.text_outside_horizontal) = (false, false);
                d.dim_styles.push(style);
                let dim = cadcraft_doc::Dimension {
                    kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
                    defpt: Vec3::new(0.0, line, 0.0),
                    text_mid: Vec3::ZERO,
                    p13: Vec3::ZERO,
                    p14: Vec3::new(0.10, 0.0, 0.0),
                    p15: Vec3::ZERO,
                    p16: Vec3::ZERO,
                    text: String::new(),
                    style: "Plan".into(),
                    measurement: 0.0,
                    text_rotation: 0.0,
                    user_text_pos: false,
                    block: None,
                    insertion_point: Vec3::ZERO,
                    overrides: Default::default(),
                    assoc: Vec::new(),
                    marks: Default::default(),
                };
                let text = Bounds2::from_points(cadcraft_render::dimension_in(&d, &dim).text.iter().flatten().copied());
                let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
                for part in [0.1, 0.5, 0.9] {
                    let p = text.min + Vec2::new(text.width() * part, text.height() / 2.0);
                    assert_eq!(pick(&d, &Space::Model, p, 1e-4), Some(h), "DIMTMOVE {text_move}, line at {line}, {part} along the text");
                }
            }
        }
    }

    /// A short dimension as Revit exports have it, its text style fixing the height and DIMSCALE
    /// 304.8, is picked along the text drawn beside it, and its box ends near it: with the height
    /// scaled too, the box was 195 m wide and every pick in a plan tested every dimension.
    #[test]
    fn a_dimension_with_a_fixed_text_height_is_picked_on_its_text_and_boxed_near_it() {
        let mut d = Drawing::new_metric();
        d.text_styles[0].height = 125.0;
        let text_style = d.text_styles[0].name.clone();
        let style =
            cadcraft_doc::DimStyle { name: "Revit".into(), text_style, scale: 304.8, text_height: 127.9, arrow_size: 0.52, ..Default::default() };
        d.dim_styles.push(style);
        let dim = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
            defpt: Vec3::new(400.0, 700.0, 0.0),
            text_mid: Vec3::ZERO,
            p13: Vec3::ZERO,
            p14: Vec3::new(400.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: "400 AS SHOWN ON PLAN".into(),
            style: "Revit".into(),
            measurement: 400.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        let geom = cadcraft_render::dimension_in(&d, &dim);
        let text = Bounds2::from_points(geom.text.iter().chain(geom.text_glyphs.iter().flatten()).flatten().copied());
        let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
        for part in [0.1, 0.5, 0.9] {
            let p = text.min + Vec2::new(text.width() * part, text.height() / 2.0);
            assert_eq!(pick(&d, &Space::Model, p, 1.0), Some(h), "{part} along the text");
        }
        let e = d.model.iter().next().unwrap();
        let kept = bounds_of(&d, e, None);
        assert!(kept.contains_box(&text), "{kept:?} holds {text:?}");
        assert!(kept.width() < 10_000.0 && kept.height() < 10_000.0, "{kept:?}");
    }

    /// A block reference holding, a block further down, a short dimension drawn from its
    /// definition whose long text has the height its text style fixes is picked and crossed on
    /// the end of that text, which stands past the box the document gives the reference, whether
    /// the space is scanned or indexed.
    #[test]
    fn a_reference_is_picked_on_the_fixed_height_text_of_a_dimension_nested_in_it() {
        let mut d = Drawing::new_metric();
        d.text_styles[0].height = 125.0;
        let text_style = d.text_styles[0].name.clone();
        let style =
            cadcraft_doc::DimStyle { name: "Revit".into(), text_style, scale: 304.8, text_height: 127.9, arrow_size: 0.52, ..Default::default() };
        d.dim_styles.push(style);
        let dim = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
            defpt: Vec3::new(400.0, 700.0, 0.0),
            text_mid: Vec3::ZERO,
            p13: Vec3::ZERO,
            p14: Vec3::new(400.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: "400 AS SHOWN ON PLAN".into(),
            style: "Revit".into(),
            measurement: 400.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        let geom = cadcraft_render::dimension_in(&d, &dim);
        d.blocks.insert("DIM".into(), std::sync::Arc::new(block_of("DIM", vec![EntityKind::Dimension(dim)])));
        let inner = insert_of("DIM", (1000.0, 0.0), 1.0, 0.0);
        let outer = insert_of("PLAN", (5000.0, 2000.0), 2.0, 0.0);
        let to_world = outer.transform(Vec2::ZERO).then_before(inner.transform(Vec2::ZERO));
        d.blocks.insert("PLAN".into(), std::sync::Arc::new(block_of("PLAN", vec![EntityKind::Insert(inner)])));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(outer)).unwrap();
        // The far end of the text, a point of a letter drawn there.
        let far = geom.text.iter().chain(geom.text_glyphs.iter().flatten()).flatten().copied().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        let p = to_world.apply(far);
        let e = d.model.iter().next().unwrap().clone();
        assert!(!entity_bounds(&d, &e, 0).expand(10.0).contains(p), "{p:?} is past the box of the reference");
        let crossing = Bounds2::new(p - Vec2::new(1.0, 1.0), p + Vec2::new(1.0, 1.0));
        assert_eq!(pick(&d, &Space::Model, p, 1.0), Some(h), "scanned");
        assert_eq!(select_window(&d, &Space::Model, crossing, true), vec![h], "scanned");
        for i in 0..spatial::MIN_INDEXED {
            let x = 100.0 * i as f64;
            d.add(&Space::Model, Common::default(), line((x, -1e5), (x + 50.0, -1e5))).unwrap();
        }
        assert!(spatial::index(&d, &Space::Model).is_some());
        assert_eq!(pick(&d, &Space::Model, p, 1.0), Some(h), "indexed");
        assert_eq!(select_window(&d, &Space::Model, crossing, true), vec![h], "indexed");
    }

    /// An annotative dimension keeps its block and draws from its definition at the annotation
    /// scale: it is picked along what it draws, here extension lines that reach far past the
    /// dimension line, not in the box of the block.
    #[test]
    fn an_annotative_dimension_that_keeps_its_block_is_picked_where_it_draws() {
        let mut d = Drawing::new_metric();
        d.text_styles[0].height = 1.0;
        let text_style = d.text_styles[0].name.clone();
        let style = cadcraft_doc::DimStyle { name: "Far".into(), text_style, scale: 1.0, arrow_size: 0.18, ext_extend: 20.0, ..Default::default() };
        d.dim_styles.push(style);
        d.blocks.insert("*D1".into(), std::sync::Arc::new(cadcraft_doc::Block::new("*D1")));
        let dim = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
            defpt: Vec3::new(10.0, 1.0, 0.0),
            text_mid: Vec3::ZERO,
            p13: Vec3::ZERO,
            p14: Vec3::new(10.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Far".into(),
            measurement: 10.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: Some("*D1".into()),
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
        let scale = d.current_anno_scale();
        assert!(d.model.modify(h, |e| cadcraft_doc::set_annotative(e, true, &scale)));
        let e = d.model.iter().next().unwrap().clone();
        let EntityKind::Dimension(shown) = d.anno_shown(&e) else { panic!("a dimension") };
        assert!(shown.block.is_none(), "drawn from its definition");
        let geom = cadcraft_render::dimension_in(&d, &shown);
        let drawn = Bounds2::from_points(geom.lines.iter().flatten().copied());
        assert!(drawn.max.y > 20.0, "{drawn:?}");
        assert!(bounds_of(&d, &e, None).contains_box(&drawn));
        assert_eq!(pick(&d, &Space::Model, Vec2::new(0.0, 15.0), 0.01), Some(h));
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
        for contents in ["", "   ", r"\~ ", r"\~\L", r"{\fArial|b0|i0|c0|p34;}"] {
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

    /// A formatting-only MTEXT stored without a height (read as 1e-9) takes no room in the extents,
    /// so its frame, at the height it is laid out at, is what picks it.
    #[test]
    fn a_blank_mtext_without_a_stored_height_is_picked_at_its_layout_height() {
        let mut d = Drawing::new_metric();
        let EntityKind::MText(mut t) = mtext_at(r"{\L}", 1, 0.0) else { panic!("mtext") };
        t.height = 1e-9;
        let height = d.mtext_height(&t);
        let h = d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
        assert_eq!(pick(&d, &Space::Model, Vec2::new(5.0, -height / 2.0), height / 100.0), Some(h));
    }

    #[test]
    fn a_blank_mleader_text_is_picked_inside_its_box() {
        for contents in ["   ", "", r"{\fArial|b0|i0|c0|p34;}"] {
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
}

#[cfg(test)]
mod hatch_pattern_pick_tests {
    use super::*;
    use cadcraft_doc::{Common, Hatch, HatchLoop};
    use cadcraft_geom::PolyVertex;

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
}

#[cfg(test)]
mod xclip_selection_tests {
    use super::*;
    use cadcraft_doc::{Block, ClipBoundary, Common, Insert, Layer, Line as DocLine};
    use cadcraft_geom::Vec3;

    fn insert_with_line(name: &str, a: (f64, f64), b: (f64, f64), layer: &str, clip: ClipBoundary) -> (Drawing, Handle) {
        let mut d = Drawing::new_metric();
        if layer != "0" {
            d.layers.push(Layer::new(layer));
        }
        let mut blk = Block::new(name);
        blk.base = Vec3::new(a.0, a.1, 0.0);
        let common = Common { layer: layer.into(), ..Default::default() };
        blk.entities.push(Entity {
            handle: Handle(10),
            common,
            kind: EntityKind::Line(DocLine { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }),
        });
        d.blocks.insert(name.into(), std::sync::Arc::new(blk));
        let h = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(Insert {
                    block: name.into(),
                    insert: Vec3::new(a.0, a.1, 0.0),
                    scale: Vec3::new(1.0, 1.0, 1.0),
                    rotation: 0.0,
                    attribs: Vec::new(),
                    cols: 1,
                    rows: 1,
                    col_spacing: 0.0,
                    row_spacing: 0.0,
                    clip: Some(clip),
                }),
            )
            .unwrap();
        (d, h)
    }

    #[test]
    fn xclip_boundary_selects_when_block_parts_are_hidden() {
        // Block base == insert point, so block coordinates equal world coordinates.
        let clip = ClipBoundary::new(vec![Vec2::new(-2.0, 27.0), Vec2::new(12.0, 33.0)]);
        for (frozen, on) in [(true, true), (false, false)] {
            for frame in [2, 0] {
                let (mut d, h) = insert_with_line("BC", (0.0, 30.0), (10.0, 30.0), "Hidden", clip.clone());
                d.header.set_i64("XCLIPFRAME", frame);
                let l = d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap();
                l.frozen = frozen;
                l.on = on;
                let cross = Bounds2::new(Vec2::new(-3.0, 29.0), Vec2::new(-1.0, 31.0));
                let win = Bounds2::new(Vec2::new(-4.0, 25.0), Vec2::new(14.0, 35.0));
                assert_eq!(select_window(&d, &Space::Model, cross, true), vec![h], "crossing frozen={frozen} on={on} frame={frame}");
                assert_eq!(
                    select_fence(&d, &Space::Model, &[Vec2::new(-3.0, 30.0), Vec2::new(-1.0, 30.0)]),
                    vec![h],
                    "fence frozen={frozen} on={on} frame={frame}"
                );
                assert_eq!(select_window(&d, &Space::Model, win, false), vec![h], "window frozen={frozen} on={on} frame={frame}");
            }
        }
    }

    #[test]
    fn hidden_xclip_frame_stays_out_of_drawing_extents() {
        // Far from the visible line, a reference whose parts are all frozen draws nothing at
        // XCLIPFRAME 0: its boundary stays selectable but must not stretch ZOOM Extents.
        let clip = ClipBoundary::new(vec![Vec2::new(98.0, 97.0), Vec2::new(112.0, 103.0)]);
        for inverted in [false, true] {
            let mut clip = clip.clone();
            clip.inverted = inverted;
            let (mut d, h) = insert_with_line("BC", (100.0, 100.0), (110.0, 100.0), "Hidden", clip);
            let line = DocLine { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) };
            d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            let win = Bounds2::new(Vec2::new(96.0, 95.0), Vec2::new(114.0, 105.0));
            for frame in [0, 2] {
                d.header.set_i64("XCLIPFRAME", frame);
                assert_eq!(select_window(&d, &Space::Model, win, false), vec![h], "window inverted={inverted} frame={frame}");
                let ext = d.extents(&Space::Model);
                assert_eq!(ext.max.x > 50.0, frame != 0, "extents {ext:?} inverted={inverted} frame={frame}");
            }
        }
    }

    #[test]
    fn inverted_xclip_boundary_counts_in_selection() {
        // Block base == insert point, so block coordinates equal world coordinates.
        let mut clip = ClipBoundary::new(vec![Vec2::new(33.0, 28.0), Vec2::new(37.0, 32.0)]);
        clip.inverted = true;
        let (d, h) = insert_with_line("BC", (30.0, 30.0), (40.0, 30.0), "0", clip);
        let cross_top = Bounds2::new(Vec2::new(34.0, 31.5), Vec2::new(36.0, 32.5));
        let win_line_only = Bounds2::new(Vec2::new(29.0, 29.0), Vec2::new(41.0, 31.0));
        let win_all = Bounds2::new(Vec2::new(29.0, 27.0), Vec2::new(41.0, 33.0));
        assert_eq!(select_window(&d, &Space::Model, cross_top, true), vec![h]);
        assert!(select_window(&d, &Space::Model, win_line_only, false).is_empty());
        assert_eq!(select_window(&d, &Space::Model, win_all, false), vec![h]);
    }

    #[test]
    fn hidden_frame_polygon_clip_outline_is_selectable() {
        // A triangular clip. The fence and the crossing polygon meet only the hypotenuse, which
        // the box around the boundary does not cover: the boundary's own outline is the only
        // geometry that can hit, and it is not drawn when XCLIPFRAME is 0.
        let clip = ClipBoundary::new(vec![Vec2::new(0.0, 30.0), Vec2::new(10.0, 30.0), Vec2::new(0.0, 40.0)]);
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BC", (0.0, 30.0), (10.0, 30.0), "Hidden", clip.clone());
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            let fence = [Vec2::new(4.0, 34.0), Vec2::new(6.0, 36.0)];
            assert_eq!(select_fence(&d, &Space::Model, &fence), vec![h], "fence frame={frame}");
            let poly = [Vec2::new(4.0, 34.0), Vec2::new(6.0, 36.0), Vec2::new(6.0, 34.0)];
            assert_eq!(select_polygon(&d, &Space::Model, &poly, true), vec![h], "crossing polygon frame={frame}");
        }
    }

    #[test]
    fn a_hidden_frame_is_not_geometry_to_trace_or_cut_along() {
        // HATCH, TRIM, EXTEND, EXTRIM and OFFSET read `hit_polylines`: the frame of the boundary
        // is in it where XCLIPFRAME shows it, and not where it hides it, though selection still
        // picks the reference by that boundary.
        let clip = ClipBoundary::new(vec![Vec2::new(0.0, 30.0), Vec2::new(10.0, 30.0), Vec2::new(0.0, 40.0)]);
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BC", (0.0, 30.0), (10.0, 30.0), "Hidden", clip.clone());
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            let e = d.entity(h).unwrap();
            assert_eq!(hit_polylines(&d, e, 0.01).is_empty(), frame == 0, "drawn polylines frame={frame}");
            let fence = [Vec2::new(4.0, 34.0), Vec2::new(6.0, 36.0)];
            assert_eq!(select_fence(&d, &Space::Model, &fence), vec![h], "fence frame={frame}");
        }
    }

    #[test]
    fn with_frames_hidden_only_a_reference_that_can_draw_one_is_drawn_again() {
        let clip = ClipBoundary::new(vec![Vec2::new(0.0, 30.0), Vec2::new(10.0, 30.0), Vec2::new(0.0, 40.0)]);
        let (mut d, h) = insert_with_line("BC", (0.0, 30.0), (10.0, 30.0), "Hidden", clip.clone());
        d.header.set_i64("XCLIPFRAME", 0);
        d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
        // A reference to a block that holds the clipped reference draws the frame as well, so it
        // is drawn again without it too.
        let mut outer = Block::new("OUT");
        let inner = Insert { block: "BC".into(), clip: Some(clip), ..Default::default() };
        outer.entities.push(Entity::new(Handle(20), EntityKind::Insert(inner)));
        d.blocks.insert("OUT".into(), std::sync::Arc::new(outer));
        let o = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "OUT".into(), ..Default::default() })).unwrap();
        assert!(hit_polylines(&d, d.entity(o).unwrap(), 0.01).is_empty(), "the nested boundary's frame is hidden");
        // One with no clip anywhere in it keeps its cached geometry, drawn once.
        d.model.modify(h, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                ins.clip = None;
            }
        });
        d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = false;
        let e = d.entity(h).unwrap();
        let before = WHOLE_BUILDS.get();
        let first = hit_polylines(&d, e, 0.01);
        assert_eq!(hit_polylines(&d, e, 0.01), first);
        assert!(!first.is_empty());
        assert_eq!(WHOLE_BUILDS.get() - before, 1, "built once, then kept");
    }

    #[test]
    fn hidden_frame_arrayed_clip_copies_are_selectable() {
        let clip = ClipBoundary::new(vec![Vec2::new(0.0, 30.0), Vec2::new(10.0, 30.0), Vec2::new(0.0, 40.0)]);
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BC", (0.0, 30.0), (10.0, 30.0), "Hidden", clip.clone());
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            d.model.modify(h, |e| {
                if let EntityKind::Insert(ins) = &mut e.kind {
                    ins.cols = 2;
                    ins.rows = 2;
                    ins.col_spacing = 20.0;
                    ins.row_spacing = 20.0;
                }
            });
            // The fences cross non-base copies' hypotenuses away from the array's bounding box,
            // whose edges only the hypotenuses' end points touch.
            assert_eq!(select_fence(&d, &Space::Model, &[Vec2::new(24.0, 34.0), Vec2::new(26.0, 36.0)]), vec![h], "col 1 fence frame={frame}");
            assert_eq!(
                select_polygon(&d, &Space::Model, &[Vec2::new(24.0, 34.0), Vec2::new(26.0, 36.0), Vec2::new(26.0, 34.0)], true),
                vec![h],
                "col 1 crossing polygon frame={frame}"
            );
            assert_eq!(select_fence(&d, &Space::Model, &[Vec2::new(4.0, 54.0), Vec2::new(6.0, 56.0)]), vec![h], "row 1 fence frame={frame}");
            assert_eq!(select_fence(&d, &Space::Model, &[Vec2::new(24.0, 54.0), Vec2::new(26.0, 56.0)]), vec![h], "corner copy fence frame={frame}");
            // Empty gap between copies does not select.
            assert!(select_fence(&d, &Space::Model, &[Vec2::new(14.0, 34.0), Vec2::new(16.0, 36.0)]).is_empty(), "gap frame={frame}");
        }

        // Rotated array: copy offset rotates with the reference, matching the renderer.
        let rot_clip = ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]);
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BCR", (0.0, 0.0), (10.0, 0.0), "Hidden", rot_clip.clone());
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            d.model.modify(h, |e| {
                if let EntityKind::Insert(ins) = &mut e.kind {
                    ins.cols = 2;
                    ins.col_spacing = 20.0;
                    ins.rotation = std::f64::consts::FRAC_PI_2;
                }
            });
            assert_eq!(
                select_fence(&d, &Space::Model, &[Vec2::new(-6.0, 26.0), Vec2::new(-4.0, 24.0)]),
                vec![h],
                "rotated col 1 fence frame={frame}"
            );
            assert!(
                select_fence(&d, &Space::Model, &[Vec2::new(14.0, 4.0), Vec2::new(16.0, 6.0)]).is_empty(),
                "unrotated position misses frame={frame}"
            );
        }
    }

    #[test]
    fn hidden_frame_outline_of_a_far_copy_of_a_many_vertex_clip_is_selectable() {
        // A clip with the most vertices allowed on an arrayed reference: every copy the renderer
        // draws keeps its boundary, the far ones too, whether the frame is shown or not.
        let n = cadcraft_doc::MAX_CLIP_VERTICES;
        let ring: Vec<Vec2> = (0..n).map(|i| Vec2::from_angle(std::f64::consts::TAU * i as f64 / n as f64) * 5.0).collect();
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BCM", (0.0, 0.0), (1.0, 0.0), "Hidden", ClipBoundary::new(ring.clone()));
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            d.model.modify(h, |e| {
                if let EntityKind::Insert(ins) = &mut e.kind {
                    ins.cols = 40;
                    ins.rows = 40;
                    ins.col_spacing = 20.0;
                    ins.row_spacing = 20.0;
                }
            });
            // Copy row 12, column 8 is centred on (160, 240); the fence crosses its boundary.
            assert_eq!(select_fence(&d, &Space::Model, &[Vec2::new(164.0, 240.0), Vec2::new(166.0, 240.0)]), vec![h], "frame={frame}");
            // Inside the copy, short of its boundary, nothing is hit.
            assert!(select_fence(&d, &Space::Model, &[Vec2::new(159.0, 240.0), Vec2::new(161.0, 240.0)]).is_empty(), "frame={frame}");
        }
    }

    #[test]
    fn hidden_frame_outline_follows_the_annotation_scale() {
        // An annotative reference shown at 1:2 draws twice its stored size: its boundary's
        // hypotenuse runs along x + y = 20, not x + y = 10.
        let clip = ClipBoundary::new(vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]);
        for frame in [0, 2] {
            let (mut d, h) = insert_with_line("BCA", (0.0, 0.0), (1.0, 0.0), "Hidden", clip.clone());
            d.header.set_i64("XCLIPFRAME", frame);
            d.layers.iter_mut().find(|l| l.name == "Hidden").unwrap().frozen = true;
            d.header.set_str("CANNOSCALE", "1:2");
            let sc = d.anno_scale("1:2").cloned().unwrap();
            d.model.modify(h, |e| e.common.anno_scales = vec![sc]);
            assert_eq!(select_fence(&d, &Space::Model, &[Vec2::new(9.0, 9.0), Vec2::new(11.0, 11.0)]), vec![h], "drawn boundary frame={frame}");
            assert!(select_fence(&d, &Space::Model, &[Vec2::new(4.0, 4.0), Vec2::new(6.0, 6.0)]).is_empty(), "stored boundary frame={frame}");
        }
    }

    #[test]
    fn a_heavy_clipped_reference_is_picked_on_its_hidden_boundary() {
        // A polyline of 300,000 vertices makes the reference too heavy to keep whole: a pick
        // builds only what is near the cursor, and that must include the boundary.
        let ring: Vec<cadcraft_geom::PolyVertex> = (0..300_000)
            .map(|i| cadcraft_geom::PolyVertex { p: Vec2::new(5.0, 5.0) + Vec2::from_angle(i as f64 * 1e-3) * 3.0, ..Default::default() })
            .collect();
        let poly = cadcraft_doc::LwPolyline { vertices: ring, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
        let clip = ClipBoundary::new(vec![Vec2::new(-20.0, -20.0), Vec2::new(30.0, 30.0)]);
        let (mut d, h) = insert_with_line("BCH", (0.0, 0.0), (1.0, 0.0), "0", clip);
        let mut blk = (**d.block("BCH").unwrap()).clone();
        blk.entities.push(Entity::new(Handle(11), EntityKind::LwPolyline(poly)));
        d.blocks.insert("BCH".into(), std::sync::Arc::new(blk));
        assert!(matches!(&d.entity(h).unwrap().kind, EntityKind::Insert(ins) if heavy(&d, ins)), "the reference is heavy");
        for frame in [0, 2] {
            d.header.set_i64("XCLIPFRAME", frame);
            assert_eq!(pick(&d, &Space::Model, Vec2::new(30.0, 5.0), 0.5), Some(h), "on the boundary frame={frame}");
            assert_eq!(pick(&d, &Space::Model, Vec2::new(20.0, 5.0), 0.5), None, "inside, away from all of it frame={frame}");
        }
    }

    #[test]
    fn an_undrawn_nested_boundary_does_not_widen_its_outer_reference() {
        // The nested reference is on a layer that is off: it still draws its line (on a layer of
        // its own), but not the frame of its inverted clip, which takes the reference's layer.
        // A window around the line selects the outer reference.
        let mut d = Drawing::new_metric();
        let mut off = Layer::new("Off");
        off.on = false;
        d.layers.push(off);
        d.layers.push(Layer::new("Vis"));
        let mut bc = Block::new("BC");
        let line = DocLine { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) };
        bc.entities.push(Entity { handle: Handle(10), common: Common { layer: "Vis".into(), ..Default::default() }, kind: EntityKind::Line(line) });
        d.blocks.insert("BC".into(), std::sync::Arc::new(bc));
        let mut clip = ClipBoundary::new(vec![Vec2::new(3.0, -20.0), Vec2::new(7.0, 20.0)]);
        clip.inverted = true;
        let mut out = Block::new("OUT");
        out.entities.push(Entity {
            handle: Handle(11),
            common: Common { layer: "Off".into(), ..Default::default() },
            kind: EntityKind::Insert(Insert { block: "BC".into(), clip: Some(clip), ..Default::default() }),
        });
        d.blocks.insert("OUT".into(), std::sync::Arc::new(out));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "OUT".into(), ..Default::default() })).unwrap();
        let win = Bounds2::new(Vec2::new(-1.0, -2.0), Vec2::new(11.0, 2.0));
        assert_eq!(select_window(&d, &Space::Model, win, false), vec![h]);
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

    /// Picks at every zoom level within a factor of two share the kept geometry, and it is never
    /// coarser than a quarter of the aperture.
    #[test]
    fn a_small_zoom_keeps_the_hit_geometry() {
        for step in 0..200 {
            let aperture = 1e-3 * 1.14f64.powi(step);
            let tol = pick_tolerance(aperture);
            assert!(tol <= aperture / 4.0 && tol > aperture / 8.0 * (1.0 - 1e-12), "{tol} for {aperture}");
        }
        // Just under a power of two, where a rounded logarithm lands on it.
        let under = 4096.0_f64.next_down();
        assert!(pick_tolerance(under) <= under / 4.0);
        assert_eq!(pick_tolerance(4.0), pick_tolerance(7.9));
        assert_ne!(pick_tolerance(4.0), pick_tolerance(8.0));
        for odd in [0.0, f64::MIN_POSITIVE / 2.0, f64::INFINITY] {
            assert_eq!(pick_tolerance(odd), odd / 4.0);
        }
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
                text: Default::default(),
                part: Part::Whole,
            }
        };
        let _ = hit_geom_cache::get_with(&d, &e, 0.1, &[], Part::Whole, build);
        cadcraft_fonts::ttf::register("hit-geom-cache-test.ttf", Vec::new());
        let _ = hit_geom_cache::get_with(&d, &e, 0.1, &[], Part::Whole, build);
        assert_eq!(builds.get(), 2, "drawn again after the fonts changed");
    }

    /// An ordinary block isn't heavy; a block of a polyline of 300,000 vertices is, and so is a
    /// small block placed 900 times by a MINSERT.
    #[test]
    fn heavy_blocks_are_told_from_their_contents() {
        use cadcraft_geom::PolyVertex;
        let mut d = Drawing::new_metric();
        let square =
            |s: f64| [Vec2::ZERO, Vec2::new(s, 0.0), Vec2::new(s, s), Vec2::new(0.0, s)].map(|p| PolyVertex { p, ..Default::default() }).to_vec();
        let polyline = |vertices: Vec<PolyVertex>| {
            EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false })
        };
        let mut ordinary = Block::new("ORDINARY");
        ordinary.entities.push(Entity::new(Handle(1), polyline(square(420.0))));
        let mut long = Block::new("LONG");
        long.entities.push(Entity::new(
            Handle(2),
            polyline((0..300_000).map(|i| PolyVertex { p: Vec2::new(i as f64, (i % 7) as f64), ..Default::default() }).collect()),
        ));
        let mut cell = Block::new("CELL");
        for k in 0..100 {
            cell.entities.push(Entity::new(Handle(10 + k), polyline(square(1.0))));
        }
        d.blocks.insert("ORDINARY".into(), Arc::new(ordinary));
        d.blocks.insert("LONG".into(), Arc::new(long));
        d.blocks.insert("CELL".into(), Arc::new(cell));
        let placed = |name: &str, rows: u32, cols: u32| Insert { block: name.into(), rows, cols, ..Default::default() };
        assert!(!heavy(&d, &placed("ORDINARY", 1, 1)), "an ordinary block");
        assert!(heavy(&d, &placed("LONG", 1, 1)), "300,000 vertices");
        assert!(!heavy(&d, &placed("CELL", 1, 1)), "one cell of 400 vertices");
        assert!(heavy(&d, &placed("CELL", 30, 30)), "the cell 900 times (MINSERT)");
        // An object that draws nothing still counts: a huge array of them is told at once.
        let mut empty = Block::new("EMPTY");
        empty.entities.push(Entity::new(Handle(3), polyline(Vec::new())));
        d.blocks.insert("EMPTY".into(), Arc::new(empty));
        assert!(heavy(&d, &placed("EMPTY", 60_000, 60_000)));
        // Every copy of an array draws the attributes: the reference's label counts in each, also
        // where the block is light, empty or missing.
        d.blocks.insert("NONE".into(), Arc::new(Block::new("NONE")));
        let text = serde_json::json!({"insert": Vec3::ZERO, "height": 1.0, "value": "0123456789"});
        let attrib: cadcraft_doc::Attrib = serde_json::from_value(serde_json::json!({"tag": "T", "text": text})).unwrap();
        let labelled = |name: &str, rows: u32, cols: u32| Insert { attribs: vec![attrib.clone()], ..placed(name, rows, cols) };
        assert!(!heavy(&d, &placed("ORDINARY", 100, 300)), "30,000 copies of a light block weigh 120,000");
        assert!(!heavy(&d, &labelled("ORDINARY", 1, 1)), "one label");
        assert!(!heavy(&d, &labelled("ORDINARY", 10, 10)), "a small array of labels");
        assert!(heavy(&d, &labelled("ORDINARY", 100, 300)), "a label at each of 30,000 copies");
        assert!(heavy(&d, &labelled("NONE", 100, 300)), "an empty block");
        assert!(heavy(&d, &labelled("MISSING", 100, 300)), "a missing block");
        assert!(!heavy(&d, &labelled("MISSING", 1, 1)), "one label of a missing block");
        // A label that ATTMODE or a visibility state hides is drawn at no copy, so it weighs nothing.
        let hidden = |name: &str, rows: u32, cols: u32, invisible: bool, modes_hidden: bool| {
            let mut a = attrib.clone();
            a.invisible = invisible;
            a.modes.hidden = modes_hidden;
            Insert { attribs: vec![a], ..placed(name, rows, cols) }
        };
        assert!(!heavy(&d, &hidden("ORDINARY", 100, 300, true, false)), "an invisible label");
        assert!(!heavy(&d, &hidden("ORDINARY", 100, 300, false, true)), "a label a visibility state hides");
        assert!(heavy(&d, &hidden("ORDINARY", 100, 300, false, false)), "a visible label");
        d.header.set_i64("ATTMODE", 2);
        assert!(heavy(&d, &hidden("ORDINARY", 100, 300, true, false)), "an invisible label at ATTMODE 2");
        assert!(!heavy(&d, &hidden("ORDINARY", 100, 300, false, true)), "hidden whatever ATTMODE says");
        d.header.set_i64("ATTMODE", 0);
        assert!(!heavy(&d, &hidden("ORDINARY", 100, 300, false, false)), "ATTMODE 0 shows no label");
    }

    /// A reference to a block too large to keep whole (2,500 rings of 300 points, a wide
    /// polyline, a SOLID, text and a nested block, turned and scaled) is picked from what
    /// is built near the cursor, after the first pick keeps only its text boxes: at every point of
    /// a grid over it the pick is what the distance to all of it says.
    #[test]
    fn a_huge_block_is_picked_near_the_cursor_as_from_all_of_it() {
        use cadcraft_geom::PolyVertex;
        let mut d = Drawing::new_metric();
        let mut inner = Block::new("INNER");
        for k in 0..50 {
            let y = 2.0 * k as f64;
            inner
                .entities
                .push(Entity::new(Handle(2_000_000 + k), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(30.0, y + 5.0, 0.0) })));
        }
        d.blocks.insert("INNER".into(), Arc::new(inner));
        let mut big = Block::new("BIG");
        let mut push = |kind| {
            let h = Handle(1_000_000 + big.entities.len() as u64);
            big.entities.push(Entity::new(h, kind));
        };
        // 2,500 fine rings, too large to keep together: 750,000 points.
        for k in 0..2_500 {
            let c = Vec2::new(40.0 + (k % 50) as f64 * 4.0, 40.0 + (k / 50) as f64 * 4.0);
            let ring = (0..300)
                .map(|i| PolyVertex { p: c + Vec2::new(1.5, 0.0).rotate(i as f64 * std::f64::consts::TAU / 300.0), ..Default::default() })
                .collect();
            push(EntityKind::LwPolyline(cadcraft_doc::LwPolyline {
                vertices: ring,
                closed: true,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: false,
            }));
        }
        // A zigzag with width and sharp mitred corners.
        let zigzag =
            (0..200).map(|i| PolyVertex { p: Vec2::new(i as f64 * 1.5, 160.0 + if i % 2 == 0 { 0.0 } else { 4.0 }), ..Default::default() }).collect();
        push(EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices: zigzag, closed: false, const_width: 0.8, elevation: 0.0, plinegen: false }));
        // A SOLID, hit on its edges and inside.
        push(EntityKind::Solid(cadcraft_doc::Solid {
            corners: [Vec3::new(200.0, 20.0, 0.0), Vec3::new(260.0, 20.0, 0.0), Vec3::new(200.0, 70.0, 0.0), Vec3::new(260.0, 70.0, 0.0)],
        }));
        push(EntityKind::Text(cadcraft_doc::Text {
            insert: Vec3::new(20.0, 20.0, 0.0),
            align_pt: None,
            height: 6.0,
            value: "HUGE BLOCK".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_doc::HAlign::Left,
            valign: cadcraft_doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }));
        push(EntityKind::Insert(Insert { block: "INNER".into(), insert: Vec3::new(180.0, 100.0, 0.0), ..Default::default() }));
        d.blocks.insert("BIG".into(), Arc::new(big));
        let reference =
            Insert { block: "BIG".into(), insert: Vec3::new(7.0, -3.0, 0.0), scale: Vec3::new(1.5, 1.5, 1.0), rotation: 0.3, ..Default::default() };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(reference)).unwrap();
        // Lines far away, enough for the space to have a spatial index, which keeps the
        // reference's box (without one each pick measures it again, all 750,000 points).
        for k in 0..300 {
            let x = -10_000.0 - k as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })).unwrap();
        }
        let e = d.entity(h).unwrap().clone();
        let b = cadcraft_doc::entity_bounds(&d, &e, 0);
        let ap = 0.6;
        // Heavy by its weight: its first pick builds only what is near the cursor, not all of it.
        assert!(matches!(&e.kind, EntityKind::Insert(ins) if heavy(&d, ins)), "750,000 points weigh enough");
        WHOLE_BUILDS.set(0);
        let _ = pick(&d, &Space::Model, b.min + (b.max - b.min) * 0.5, ap);
        assert_eq!(WHOLE_BUILDS.get(), 0, "the first pick doesn't build all of it");
        // All of it, built once: a pick is within the aperture of its polylines or inside the box
        // of its text.
        let whole = whole_insert_geometry(&d, &e, ap / 4.0, &[]);
        let boxed: Vec<(Bounds2, &[Vec2])> = whole.polys.iter().map(|pl| (Bounds2::from_points(pl.iter().copied()).expand(ap), pl)).collect();
        let mut picked = 0;
        for i in 0..70 {
            for j in 0..50 {
                let p = Vec2::new(b.min.x + (b.max.x - b.min.x) * i as f64 / 69.0, b.min.y + (b.max.y - b.min.y) * j as f64 / 49.0);
                let expected = boxed.iter().any(|(b, pl)| b.contains(p) && dist_to_polyline(pl, p) <= ap)
                    || whole.text.near(None).any(|o| point_in_polygon(&o, p));
                assert_eq!(pick(&d, &Space::Model, p, ap).is_some(), expected, "at {p:?}");
                picked += usize::from(expected);
            }
        }
        assert!(picked > 200, "the grid picks the block in many places ({picked})");
        assert_eq!(insert_hit_for_pick(&d, &e, ap / 4.0, &[]).part, Part::Text, "only the text boxes are kept");
    }

    /// A block too large to keep (a polyline of 600,000 vertices) with a pattern hatch away from it,
    /// and a reference to it.
    fn huge_block_with_a_hatch() -> (Drawing, Entity) {
        use cadcraft_geom::PolyVertex;
        let mut d = Drawing::new_metric();
        let mut big = Block::new("BIG");
        let vertices = (0..600_000).map(|i| PolyVertex { p: Vec2::new(i as f64 * 0.01, (i % 7) as f64), ..Default::default() }).collect();
        big.entities.push(Entity::new(
            Handle(1_000_000),
            EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false }),
        ));
        let square = [(0.0, 100.0), (60.0, 100.0), (60.0, 160.0), (0.0, 160.0)].map(|(x, y)| PolyVertex { p: Vec2::new(x, y), ..Default::default() });
        big.entities.push(Entity::new(
            Handle(1_000_001),
            EntityKind::Hatch(cadcraft_doc::Hatch {
                pattern: "ANSI31".into(),
                solid: false,
                scale: 4.0,
                loops: vec![cadcraft_doc::HatchLoop { vertices: square.to_vec(), outer: true, boundary_flags: None, sources: Vec::new() }],
                angle: 0.0,
                associative: false,
                style: 0,
                elevation: 0.0,
                gradient: None,
                origin: Vec2::ZERO,
                background: None,
                pattern_lines: Vec::new(),
                pixel_size: None,
            }),
        ));
        d.blocks.insert("BIG".into(), Arc::new(big));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "BIG".into(), ..Default::default() })).unwrap();
        let e = d.entity(h).unwrap().as_ref().clone();
        (d, e)
    }

    /// The distance itself, with no reach, to a huge block is to all it draws, its pattern lines
    /// included, before and after a pick has kept it in part.
    #[test]
    fn the_distance_to_a_huge_block_counts_its_pattern_lines() {
        let (d, e) = huge_block_with_a_hatch();
        let tol = 0.1;
        let whole = whole_insert_geometry(&d, &e, tol, &[]);
        let to_all = |p: Vec2| whole.polys.iter().map(|pl| dist_to_polyline(pl, p)).fold(f64::INFINITY, f64::min);
        let inside = [Vec2::new(23.0, 131.0), Vec2::new(30.0, 128.0), Vec2::new(41.0, 137.0)];
        assert!(inside.iter().all(|p| to_all(*p) < 15.0), "pattern lines are nearer than the hatch's sides");
        for _ in 0..2 {
            for p in inside {
                assert!((entity_distance(&d, &e, p, tol) - to_all(p)).abs() < 1e-9, "at {p:?}");
            }
            assert!(entity_distance(&d, &e, Vec2::new(30.0, 500.0), tol) > 300.0, "far from it all");
            let _ = insert_distance(&d, &e, tol, &[], inside[0], 0.5);
            assert_eq!(insert_hit_for_pick(&d, &e, tol, &[]).part, Part::Text, "kept in part");
        }
    }

    /// The boxes a pick measures of a huge block's objects serve picks at every zoom level and on
    /// every reference to it.
    #[test]
    fn the_boxes_of_a_huge_block_are_kept_once() {
        let (mut d, e) = huge_block_with_a_hatch();
        let EntityKind::Insert(mut ins) = e.kind.clone() else { panic!("a reference") };
        ins.insert = Vec3::new(0.0, 5_000.0, 0.0);
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let other = d.entity(h).unwrap().as_ref().clone();
        let boxes = hit_geom_cache::block_boxes(&d, &[]);
        let size = || boxes.lock().unwrap().bytes();
        assert_eq!(size(), 0);
        let _ = insert_distance(&d, &e, 0.1, &[], Vec2::new(5.0, 3.0), 0.5);
        let measured = size();
        assert!(measured > 0, "the first pick measures the block");
        let _ = insert_distance(&d, &e, 0.2, &[], Vec2::new(5.0, 3.0), 1.0);
        let _ = insert_distance(&d, &other, 0.1, &[], Vec2::new(5.0, 5_003.0), 0.5);
        assert_eq!(size(), measured, "another zoom level or reference measures nothing more");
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
                text: Default::default(),
                part: Part::Whole,
            }
        };
        let frozen: Vec<String> = Vec::new();
        let _ = hit_geom_cache::get_with(&d, &large, 0.1, &frozen, Part::Whole, build);
        let _ = hit_geom_cache::get_with(&d, &large, 0.1, &frozen, Part::Whole, build);
        assert_eq!(builds.get(), 2, "a 10 MB object is drawn each time");

        // In one pick or selection (a scope) it is drawn once, however often it is tested (its
        // polylines, then its text boxes or fills), and not kept after.
        builds.set(0);
        {
            let _scope = hit_geom_cache::scope(&d, &frozen);
            for _ in 0..3 {
                let _ = hit_geom_cache::get_with(&d, &large, 0.1, &frozen, Part::Whole, build);
            }
        }
        assert_eq!(builds.get(), 1, "drawn once in a scope");
        let _ = hit_geom_cache::get_with(&d, &large, 0.1, &frozen, Part::Whole, build);
        assert_eq!(builds.get(), 2, "dropped with the scope");
    }

    /// An object too large only for the triangles of its fills is kept without them: for a caller
    /// that reads its lines, never for one that reads what it fills.
    #[test]
    fn an_object_with_a_very_large_fill_is_kept_without_it() {
        hit_geom_cache::pin_fonts();
        let d = Drawing::new_metric();
        let e = Entity::new(Handle(1_000_006), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) }));
        let builds = std::cell::Cell::new(0);
        let get = |need: Part| {
            hit_geom_cache::get_with(&d, &e, 0.1, &[], need, || {
                builds.set(builds.get() + 1);
                hit_geom_cache::Hit {
                    list: Default::default(),
                    image_tris: vec![Vec2::ZERO; 600_000],
                    polys: std::iter::once(vec![Vec2::ZERO, Vec2::new(1.0, 0.0)]).collect(),
                    bounds: Bounds2::EMPTY,
                    text: Default::default(),
                    part: Part::Whole,
                }
            })
        };
        for _ in 0..3 {
            assert_eq!(get(Part::Lines).polys.iter().count(), 1);
        }
        assert_eq!(builds.get(), 1, "its lines are kept");
        assert_eq!(get(Part::Whole).image_tris.len(), 600_000, "what it fills is not missing");
        assert_eq!(builds.get(), 2);
    }

    /// An object moved from model space into a layout unchanged (its handle kept) is drawn again
    /// there: a dimension's text scales by a negative DIMLFAC only in a layout.
    #[test]
    fn cached_geometry_follows_a_move_to_a_layout() {
        hit_geom_cache::pin_fonts();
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
                text: Default::default(),
                part: Part::Whole,
            }
        };
        let e = d.entity(h).unwrap().clone();
        let _ = hit_geom_cache::get_with(&d, &e, 0.1, &[], Part::Whole, build);
        let _ = hit_geom_cache::get_with(&d, &e, 0.1, &[], Part::Whole, build);
        assert_eq!(builds.get(), 1, "kept");
        let moved = d.model.remove(h).unwrap();
        d.layouts.first_mut().expect("a layout").entities.push((*moved).clone());
        let _ = hit_geom_cache::get_with(&d, &e, 0.1, &[], Part::Whole, build);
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
                    let b = Bounds2::from_points(hit.text.near(None).flatten());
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

    /// A block with a rectangle, a filled square and two texts, and a turned array of 30 x 30 copies of it:
    /// too heavy to keep.
    fn array_with_texts() -> (Drawing, Entity) {
        let mut s = crate::Session::new();
        for (cmd, params) in [
            ("rectang", serde_json::json!({"p1": [0, 0], "p2": [30, 20]})),
            ("text", serde_json::json!({"at": [2, 2], "height": 2.5, "text": "I      I"})),
            ("text", serde_json::json!({"at": [2, 12], "height": 2.5, "text": "ROOM"})),
            ("solid", serde_json::json!({"points": [[22, 12], [28, 12], [22, 18], [28, 18]]})),
        ] {
            s.execute(cmd, &params).unwrap();
        }
        let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        assert_eq!(handles.len(), 4);
        s.execute("block", &serde_json::json!({"name": "Cell", "base": [0, 0], "handles": handles})).unwrap();
        let mut d = s.doc().unwrap().clone();
        d.model = Default::default();
        let array = Insert {
            block: "Cell".into(),
            insert: Vec3::new(7.0, -3.0, 0.0),
            rotation: 0.3,
            rows: 30,
            cols: 30,
            row_spacing: 30.0,
            col_spacing: -40.0,
            ..Default::default()
        };
        assert!(heavy(&d, &array));
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(array)).unwrap();
        let e = d.entity(h).unwrap().as_ref().clone();
        (d, e)
    }

    /// A crossing window, a crossing polygon and a fence over a few copies of a large array find
    /// what a test of all of it finds, without drawing all of it.
    #[test]
    fn a_small_window_on_a_large_array_reads_only_what_is_near() {
        let (d, e) = array_with_texts();
        let EntityKind::Insert(ins) = &e.kind else { panic!("a reference") };
        let whole = whole_insert_geometry(&d, &e, 0.001, &[]);
        // The copies tried, and what the whole array draws around them.
        let copies = [(0, 0), (29, 29), (14, 7)].map(|(col, row)| ins.insert.xy() + ins.copy_offset(row, col));
        let around = |pl: &Vec<Vec2>| copies.iter().any(|c| Bounds2::from_points(pl.iter().copied()).intersects(&Bounds2::new(*c, *c).expand(50.0)));
        let text: Vec<_> = whole.text.near(None).filter(around).collect();
        let mut lines: Vec<_> = whole.polys.to_vecs().into_iter().filter(around).collect();
        lines.extend(text.iter().cloned());
        let sides = |c: &[Vec2]| -> Vec<cadcraft_geom::Line> {
            c.iter().zip(c.iter().cycle().skip(1)).map(|(a, b)| cadcraft_geom::Line::new(*a, *b)).collect()
        };
        let crossed = |edges: &[cadcraft_geom::Line]| {
            lines
                .iter()
                .any(|pl| pl.windows(2).any(|w| edges.iter().any(|f| cadcraft_geom::line_line(f, &cadcraft_geom::Line::new(w[0], w[1])).is_some())))
        };
        let inside = |c: &[Vec2; 4]| {
            let holds = lines.iter().flatten().any(|p| point_in_polygon(c, *p));
            let within = text.iter().any(|o| c.iter().all(|p| point_in_polygon(o, *p)));
            let tris = whole.list.prims.iter().flat_map(|p| whole.list.points(p).as_chunks::<3>().0.iter());
            holds || within || c.iter().all(|p| tris.clone().any(|t| point_in_polygon(t, *p)))
        };
        WHOLE_BUILDS.set(0);
        let (mut found, mut missed) = (0, 0);
        for base in copies {
            for i in 0..12 {
                for j in 0..8 {
                    let at = base + Vec2::new(f64::from(i) * 3.1 - 3.0, f64::from(j) * 3.7 - 4.0);
                    let c = Bounds2::new(at, at + Vec2::new(1.2, 0.9)).corners();
                    let expected = crossed(&sides(&c)) || inside(&c);
                    let bx = Bounds2::from_points(c);
                    assert_eq!(!select_window(&d, &Space::Model, bx, true).is_empty(), expected, "crossing window at {at:?}");
                    assert_eq!(!select_turned_window_in(&d, &Space::Model, &[], &c, true).is_empty(), expected, "crossing polygon at {at:?}");
                    let fence = [c[0], c[2]];
                    assert_eq!(
                        !select_fence(&d, &Space::Model, &fence).is_empty(),
                        crossed(&[cadcraft_geom::Line::new(c[0], c[2])]),
                        "fence at {at:?}"
                    );
                    if expected { found += 1 } else { missed += 1 }
                }
            }
        }
        assert!(found > 50 && missed > 50, "both kinds are tried ({found}, {missed})");
        assert_eq!(WHOLE_BUILDS.get(), 0, "nothing drew the whole array");
    }

    /// The copies of an array read near a box hold every one whose text reaches it, however the
    /// copies are spaced.
    #[test]
    fn text_boxes_near_a_point_are_found_in_every_kind_of_array() {
        let square = closed(Bounds2::new(Vec2::new(5.0, 3.0), Vec2::new(9.0, 4.0)).corners());
        let v = Vec2::new;
        for (col, row, cols, rows) in [
            (v(10.0, 0.0), v(0.0, 5.0), 7, 9),
            (v(-10.0, 3.0), v(-2.0, -5.0), 7, 9),
            (v(3.0, 0.0), v(0.0, 0.5), 7, 9),
            (v(10.0, 2.0), v(0.0, 0.0), 30, 1),
            (v(0.0, 0.0), v(1.0, -8.0), 1, 30),
            (v(10.0, 0.0), v(20.0, 0.0), 5, 5),
            (v(10.0, 0.0), v(0.0, 0.0), 5, 5),
            (v(0.0, 0.0), v(0.0, 0.0), 4, 4),
            // Only the first column is anywhere.
            (v(f64::INFINITY, 0.0), v(0.0, 5.0), 5, 9),
        ] {
            let boxes = vec![square.clone()];
            let array = TextArray { bounds: Bounds2::from_points(square.iter().copied()), boxes, step: (col, row), size: (cols, rows) };
            let text = TextBoxes { single: Vec::new(), arrays: vec![array] };
            let all: Vec<_> = text.near(None).collect();
            let mut found = 0;
            assert_eq!(all.len(), (cols * rows) as usize);
            for i in 0..60 {
                for j in 0..60 {
                    let p = v(f64::from(i) * 3.7 - 100.0, f64::from(j) * 3.3 - 95.7);
                    let win = Bounds2::new(p, p + v(0.5, 0.5));
                    let expected = all.iter().filter(|o| Bounds2::from_points(o.iter().copied()).intersects(&win)).count();
                    assert_eq!(text.near(Some(win)).count(), expected, "steps {col:?} {row:?} at {p:?}");
                    found += expected;
                }
            }
            assert!(found > 0, "steps {col:?} {row:?}");
        }
    }

    /// The texts of a copy beside the one looked at do not use up the boxes given.
    #[test]
    fn many_texts_in_a_copy_leave_room_for_those_of_the_next() {
        let square = closed(Bounds2::new(Vec2::ZERO, Vec2::new(1.0, 1.0)).corners());
        let boxes = vec![square.clone(); MAX_BLOCK_TEXT_WORK / 2 + 1];
        let array = TextArray {
            bounds: Bounds2::from_points(square.iter().copied()),
            boxes,
            step: (Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)),
            size: (2, 1),
        };
        let text = TextBoxes { single: Vec::new(), arrays: vec![array] };
        let p = Vec2::new(10.5, 0.5);
        assert!(text.near(Some(Bounds2::new(p, p))).next().is_some());
    }

    /// A block array whose texts the work left does not reach is not kept as an array of nothing,
    /// whose 100 million copies each test would go through.
    #[test]
    fn an_array_with_no_work_left_for_its_texts_is_not_kept() {
        let mut d = Drawing::new_metric();
        let mut handle = 1_000_000;
        let mut block = |name: &str, kind: EntityKind| {
            let mut b = cadcraft_doc::Block::new(name);
            handle += 1;
            b.entities.push(Entity::new(cadcraft_doc::Handle(handle), kind));
            d.blocks.insert(name.into(), std::sync::Arc::new(b));
        };
        let array = |block: &str, n: u32| Insert { block: block.into(), rows: n, cols: n, row_spacing: 9.0, col_spacing: 9.0, ..Default::default() };
        let text = serde_json::json!({"insert": Vec3::ZERO, "height": 1.0, "value": "A"});
        let attrib: cadcraft_doc::Attrib = serde_json::from_value(serde_json::json!({"tag": "T", "text": text})).unwrap();
        block("TEXT", EntityKind::Text(attrib.text.clone()));
        block("MANY", EntityKind::Insert(array("TEXT", 10_000)));
        // Each copy of MANY takes three units of work: entering it, its text, the box. With one or
        // two attributes the work ends at a different one of the three.
        for attribs in 0..3 {
            let mut ins = array("MANY", 200);
            ins.attribs = vec![attrib.clone(); attribs];
            let e = Entity::new(cadcraft_doc::Handle(2_000_000), EntityKind::Insert(ins));
            let text = text_outlines_of(&d, &e, &ViewportBounds::new(&[]));
            assert!(text.arrays.len() > 1000 && text.arrays.iter().all(|a| !a.boxes.is_empty()), "{attribs} attributes");
        }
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

#[cfg(test)]
mod wide_polyline_pick_tests {
    use super::*;
    use cadcraft_doc::{Common, LwPolyline};
    use cadcraft_geom::PolyVertex;

    fn pline(verts: &[(f64, f64, f64, f64)], const_width: f64) -> Drawing {
        let vertices =
            verts.iter().map(|&(x, y, start_width, end_width)| PolyVertex { start_width, end_width, ..PolyVertex::new(Vec2::new(x, y)) }).collect();
        let mut d = Drawing::new_metric();
        let p = LwPolyline { vertices, closed: false, const_width, elevation: 0.0, plinegen: false };
        d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
        d
    }

    #[test]
    fn wide_polyline_is_picked_on_the_edges_of_its_band() {
        // #1176: PLINE 0,0 W 10 10 50,0 50,50.
        let d = pline(&[(0.0, 0.0, 0.0, 0.0), (50.0, 0.0, 0.0, 0.0), (50.0, 50.0, 0.0, 0.0)], 10.0);
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.25);
        for (x, y) in [(25.0, 5.0), (25.0, -5.0), (45.0, 25.0), (55.0, 25.0), (0.0, 3.0), (52.0, 50.0)] {
            assert!(at(x, y).is_some(), "edge of the band at {x},{y}");
        }
        // Just outside the band, farther than the aperture from its edge.
        for (x, y) in [(25.0, 5.5), (25.0, -5.5), (44.5, 25.0), (55.5, 25.0)] {
            assert!(at(x, y).is_none(), "outside the band at {x},{y}");
        }
        // A crossing box touching only the edge of the band selects it; one just above does not.
        let touch = Bounds2::new(Vec2::new(20.0, 4.9), Vec2::new(30.0, 6.0));
        assert_eq!(select_window(&d, &Space::Model, touch, true).len(), 1);
        let above = Bounds2::new(Vec2::new(20.0, 5.5), Vec2::new(30.0, 6.0));
        assert!(select_window(&d, &Space::Model, above, true).is_empty());
    }

    #[test]
    fn wide_polyline_is_picked_on_the_outline_of_its_band_with_fill_off() {
        // FILLMODE 0 draws the band as its outline.
        let mut d = pline(&[(0.0, 0.0, 0.0, 0.0), (50.0, 0.0, 0.0, 0.0), (50.0, 50.0, 0.0, 0.0)], 10.0);
        d.header.set_i64("FILLMODE", 0);
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.25);
        for (x, y) in [(25.0, 5.0), (25.0, -5.0), (45.0, 25.0), (55.0, 25.0)] {
            assert!(at(x, y).is_some(), "outline of the band at {x},{y}");
        }
        for (x, y) in [(25.0, 5.5), (25.0, -5.5), (44.5, 25.0), (55.5, 25.0)] {
            assert!(at(x, y).is_none(), "outside the band at {x},{y}");
        }
        let touch = Bounds2::new(Vec2::new(20.0, 4.9), Vec2::new(30.0, 6.0));
        assert_eq!(select_window(&d, &Space::Model, touch, true).len(), 1);
        let above = Bounds2::new(Vec2::new(20.0, 5.5), Vec2::new(30.0, 6.0));
        assert!(select_window(&d, &Space::Model, above, true).is_empty());
    }

    #[test]
    fn fence_along_a_straight_edge_of_the_band_selects_the_polyline() {
        for fill in [1, 0] {
            let mut d = pline(&[(0.0, 0.0, 0.0, 0.0), (50.0, 0.0, 0.0, 0.0)], 10.0);
            d.header.set_i64("FILLMODE", fill);
            let fence = |pts: [(f64, f64); 2]| select_fence(&d, &Space::Model, &pts.map(|(x, y)| Vec2::new(x, y)));
            // Along the upper and lower side, and along the end of the band.
            assert_eq!(fence([(20.0, 5.0), (30.0, 5.0)]).len(), 1, "FILLMODE {fill}: side");
            assert_eq!(fence([(20.0, -5.0), (30.0, -5.0)]).len(), 1, "FILLMODE {fill}: other side");
            assert_eq!(fence([(0.0, 1.0), (0.0, 3.0)]).len(), 1, "FILLMODE {fill}: end");
            // Beside the edge, and past its end, there is no shared length.
            assert!(fence([(20.0, 5.5), (30.0, 5.5)]).is_empty(), "FILLMODE {fill}: beside the side");
            assert!(fence([(51.0, 5.0), (60.0, 5.0)]).is_empty(), "FILLMODE {fill}: past the side");
            // The fence that TRIM and EXTRIM make takes crossings only.
            let along = [Vec2::new(20.0, 5.0), Vec2::new(30.0, 5.0)];
            assert!(select_fence_crossings_in(&d, &Space::Model, &[], &along).is_empty(), "FILLMODE {fill}: crossings only");
        }
    }

    #[test]
    fn fence_along_a_diagonal_inside_the_band_selects_nothing() {
        // The band is drawn as triangles, (0,5) to (50,-5) being the diagonal of the two: not an edge.
        let d = pline(&[(0.0, 0.0, 0.0, 0.0), (50.0, 0.0, 0.0, 0.0)], 10.0);
        let diagonal = [Vec2::new(5.0, 4.0), Vec2::new(20.0, 1.0)];
        assert!(select_fence(&d, &Space::Model, &diagonal).is_empty());
    }

    #[test]
    fn a_curved_segment_has_no_straight_band_edge() {
        let vertex = |x: f64, bulge: f64| PolyVertex { bulge, ..PolyVertex::new(Vec2::new(x, 0.0)) };
        let curved =
            LwPolyline { vertices: vec![vertex(0.0, 1.0), vertex(20.0, 0.0)], closed: false, const_width: 2.0, elevation: 0.0, plinegen: false };
        assert!(straight_band_lines(&curved).is_empty());
        // A straight segment after it has its two sides and its end, not the end at the curve.
        let mixed = LwPolyline { vertices: vec![vertex(0.0, 1.0), vertex(20.0, 0.0), vertex(40.0, 0.0)], ..curved };
        assert_eq!(straight_band_lines(&mixed).len(), 3);
    }

    #[test]
    fn tapered_polyline_is_picked_on_the_edges_of_its_band() {
        // 0 wide at 0,0 to 10 wide at 50,0: 5 wide (2.5 each side) halfway.
        let d = pline(&[(0.0, 0.0, 0.0, 10.0), (50.0, 0.0, 0.0, 0.0)], 0.0);
        let at = |x: f64, y: f64| pick(&d, &Space::Model, Vec2::new(x, y), 0.25);
        assert!(at(25.0, 2.5).is_some());
        assert!(at(25.0, -2.5).is_some());
        assert!(at(25.0, 3.0).is_none());
    }
}
