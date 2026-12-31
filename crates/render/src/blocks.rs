use std::collections::BTreeMap;

use cadcraft_doc::TagKey;

use super::draw::{claim_layer, common_layer, entity, named_layer};
use super::props::{resolve, resolve_common, transparency};
use super::text_entity::{mtext, place_text_entity};
use super::{Bounds2, Builder, Clip, Color, Ctx, Entity, EntityKind, Ink, Lineweight, Mat3, Vec2, append_clipped_keep, clip, pen};

pub(crate) fn sub_ctx<'a>(ctx: &Ctx<'a>, e: &Entity, m: Mat3) -> Ctx<'a> {
    let layer = if e.common.layer == "0" { ctx.block_layer.clone() } else { Some(e.common.layer.clone()) };
    let color = match e.common.color {
        Color::ByBlock => ctx.block_color,
        Color::ByLayer => ctx.layer_color(layer.as_deref().unwrap_or("0")).unwrap_or(Color::Index(7)),
        c => c,
    };
    let lw = match e.common.lineweight {
        Lineweight::ByBlock => ctx.block_lw,
        Lineweight::ByLayer => ctx.d.layer(layer.as_deref().unwrap_or("0")).map(|l| l.lineweight).unwrap_or(Lineweight::Default),
        x => x,
    };
    let lt = match e.common.linetype.to_ascii_lowercase().as_str() {
        "byblock" => ctx.block_ltype.clone(),
        "bylayer" => ctx.d.layer(layer.as_deref().unwrap_or("0")).map(|l| l.linetype.clone()).unwrap_or_else(|| "Continuous".into()),
        _ => e.common.linetype.clone(),
    };
    Ctx {
        d: ctx.d,
        xf: ctx.xf.then_before(m),
        block_color: color,
        block_layer: layer,
        block_lw: lw,
        block_ltype: lt,
        depth: ctx.depth + 1,
        top: ctx.top,
        frozen: ctx.frozen,
        selecting: ctx.selecting,
        vp_colors: ctx.vp_colors,
        // The reference's own linetype scale (group 48) multiplies that of the objects inside,
        // as LTSCALE does for the drawing (tests/block_ltscale.rs).
        lt_factor: ctx.lt_factor * if e.common.ltscale.is_finite() && e.common.ltscale > 0.0 { e.common.ltscale } else { 1.0 },
        // The window carries into the block: its contents are culled through their own transform.
        cull: ctx.cull,
        block_pstyle: ctx.block_pstyle,
        // The reference's own, set by the caller (`Builder::transparency` while it draws).
        block_transparency: ctx.block_transparency,
        // Proxy graphics are drawn as part of the block they are in; a block reference or a
        // dimension sets its own block instead.
        block: ctx.block,
        // A block inside a dimension's block (an arrowhead) is an ordinary block.
        dim_block: false,
    }
}

/// Blocks with fewer entities than this are drawn whole (measuring is not worth it).
const CULL_MIN_ENTITIES: usize = 64;

/// The bounds of a large block's entities (block coordinates, entity order) and a grid
/// over them, so the entities near an area are found without visiting every one: hovering over
/// a site plan held in one block searched its millions of entities at every mouse move.
pub struct BlockGrid {
    /// Each entity's bounds, widened by a tenth of its size (approximate text boxes).
    pub bounds: Vec<super::Bounds2>,
    /// Entities whose bounds can fall far short of what is drawn ([`estimated`]): never left out.
    kept: Vec<u32>,
    grid: Grid,
}

/// Whether `e`'s measured bounds can fall far short of what is drawn, so a screen build must not
/// leave it out by them: MTEXT (its box counts `\P` paragraphs, not the lines wrapped at the
/// column width or `\H` height changes), a multileader's text (measured the same way, drawn
/// wrapped), XLINE and RAY (infinite), points drawn as a sized figure (`PDMODE`), references
/// with a multiline attribute (measured by its box, drawn wrapped), a missing external reference
/// (its stored path is drawn, its bounds are empty), a constant attribute definition with a
/// multiline value (as MTEXT), an OLE object with proxy graphics (measured as them until its
/// picture is loaded, then drawn in its frame), and proxy graphics and references to blocks
/// holding any of these. `blocks` remembers the answer per block name; recursion is bounded by
/// `MAX_BLOCK_DEPTH`, past which a reference counts as estimated.
pub(crate) fn estimated(d: &cadcraft_doc::Drawing, e: &Entity, blocks: &mut std::collections::HashMap<String, bool>, depth: usize) -> bool {
    match &e.kind {
        EntityKind::MText(_) | EntityKind::XLine(_) | EntityKind::Ray(_) => true,
        // A point measures as its position, but a sized figure (PDMODE) reaches around it.
        EntityKind::Point(_) => super::point::sized(d.header.i64("PDMODE", 0)),
        EntityKind::MLeader(m) => m.text.is_some() || m.block.as_ref().is_some_and(|ins| block_estimated(d, &ins.block, blocks, depth)),
        EntityKind::Insert(ins) => {
            ins.attribs.iter().any(|a| a.multiline.is_some())
                || d.block(&ins.block).is_some_and(|blk| missing_xref_path(blk).is_some())
                || block_estimated(d, &ins.block, blocks, depth)
        }
        EntityKind::AttDef(a) => a.constant && a.multiline.is_some(),
        EntityKind::Unknown(u) => (u.is_ole_frame() && !u.graphics.is_empty()) || u.graphics.iter().any(|g| estimated(d, g, blocks, depth)),
        _ => false,
    }
}

fn block_estimated(d: &cadcraft_doc::Drawing, name: &str, blocks: &mut std::collections::HashMap<String, bool>, depth: usize) -> bool {
    if depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return true;
    }
    if let Some(v) = blocks.get(name) {
        return *v;
    }
    // A cyclic reference meets this entry while it is being worked out.
    blocks.insert(name.to_string(), false);
    let v = d.block(name).is_some_and(|b| b.entities.iter().any(|be| estimated(d, be, blocks, depth + 1)));
    blocks.insert(name.to_string(), v);
    v
}

struct Grid {
    area: super::Bounds2,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
    /// Entities with no usable bounds, or spanning many cells: always candidates.
    always: Vec<u32>,
}

/// Cells per grid side at most, and the most cells one entity is listed in.
const GRID_MAX_SIDE: usize = 1024;
const GRID_MAX_SPAN: usize = 256;

impl Grid {
    fn build(bounds: &[super::Bounds2]) -> Grid {
        let mut area = super::Bounds2::EMPTY;
        for b in bounds.iter().filter(|b| usable(b)) {
            area = area.union(b);
        }
        // About four entities per cell, the cells as square as the area allows.
        let target = (bounds.len() as f64 / 4.0).clamp(1.0, (GRID_MAX_SIDE * GRID_MAX_SIDE) as f64);
        let (w, h) = (area.width(), area.height());
        let (cols, rows) = if area.is_empty() || !(w > 0.0 || h > 0.0) || !w.is_finite() || !h.is_finite() {
            (1, 1)
        } else if h <= 0.0 {
            (target.min(GRID_MAX_SIDE as f64).max(1.0) as usize, 1)
        } else if w <= 0.0 {
            (1, target.min(GRID_MAX_SIDE as f64).max(1.0) as usize)
        } else {
            let cols = (target * w / h).sqrt().round().clamp(1.0, GRID_MAX_SIDE as f64);
            let rows = (target / cols).round().clamp(1.0, GRID_MAX_SIDE as f64);
            (cols as usize, rows as usize)
        };
        let mut g = Grid { area, cols, rows, cells: vec![Vec::new(); cols * rows], always: Vec::new() };
        for (i, b) in bounds.iter().enumerate() {
            let i = u32::try_from(i).unwrap_or(u32::MAX);
            match g.span(b).filter(|(c0, r0, c1, r1)| (c1 - c0 + 1).saturating_mul(r1 - r0 + 1) <= GRID_MAX_SPAN) {
                Some((c0, r0, c1, r1)) => {
                    for r in r0..=r1 {
                        for c in c0..=c1 {
                            if let Some(cell) = g.cells.get_mut(r * cols + c) {
                                cell.push(i);
                            }
                        }
                    }
                }
                None => g.always.push(i),
            }
        }
        g
    }

    /// The cell range (col0, row0, col1, row1) an area covers, clamped to the grid; `None` for an
    /// unusable area.
    fn span(&self, b: &super::Bounds2) -> Option<(usize, usize, usize, usize)> {
        if !usable(b) || self.area.is_empty() {
            return None;
        }
        let w = self.area.width().max(1e-300);
        let h = self.area.height().max(1e-300);
        let cell = |v: f64, lo: f64, size: f64, n: usize| -> usize {
            let f = ((v - lo) / size * n as f64).floor();
            if f.is_finite() { f.clamp(0.0, (n - 1) as f64) as usize } else { 0 }
        };
        Some((
            cell(b.min.x, self.area.min.x, w, self.cols),
            cell(b.min.y, self.area.min.y, h, self.rows),
            cell(b.max.x, self.area.min.x, w, self.cols),
            cell(b.max.y, self.area.min.y, h, self.rows),
        ))
    }
}

fn usable(b: &super::Bounds2) -> bool {
    !b.is_empty() && b.min.x.is_finite() && b.min.y.is_finite() && b.max.x.is_finite() && b.max.y.is_finite()
}

impl BlockGrid {
    /// Indices of the entities whose bounds meet `local` (block coordinates), in block order;
    /// entities without usable bounds, or with estimated ones ([`estimated`]), are always included.
    pub fn near(&self, local: &super::Bounds2) -> Vec<usize> {
        // Entities listed apart (long or without bounds): those whose bounds meet the area.
        let mut out: Vec<u32> =
            self.grid.always.iter().copied().filter(|&i| self.bounds.get(i as usize).is_none_or(|b| !usable(b) || b.intersects(local))).collect();
        out.extend(self.kept.iter().copied());
        if usable(local)
            && local.intersects(&self.grid.area.expand(self.grid.area.width().max(self.grid.area.height()) * 0.01))
            && let Some((c0, r0, c1, r1)) = self.grid.span(local)
        {
            for r in r0..=r1 {
                for c in c0..=c1 {
                    if let Some(cell) = self.grid.cells.get(r * self.grid.cols + c) {
                        out.extend(cell.iter().copied().filter(|&i| self.bounds.get(i as usize).is_some_and(|b| b.intersects(local))));
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out.into_iter().map(|i| i as usize).collect()
    }
}

/// Block grids kept between builds for the drawing state they were made in (see
/// `pipeline::bounds_context`, which covers the block definitions by address). The memo refers to
/// every block definition of that state and each block with a grid, so a changed block's new
/// allocation never takes an old address, but keeps none of them: a closed drawing is freed. Each
/// block has one slot: threads that meet the same block together wait for one build instead of
/// each building its index.
struct BlockMemo {
    context: u64,
    _blocks: Vec<std::sync::Weak<cadcraft_doc::Block>>,
    by_block: std::collections::HashMap<usize, (std::sync::Weak<cadcraft_doc::Block>, IndexSlot)>,
}

type IndexSlot = std::sync::Arc<std::sync::OnceLock<std::sync::Arc<BlockGrid>>>;

static BLOCK_BOUNDS: std::sync::Mutex<Option<BlockMemo>> = std::sync::Mutex::new(None);

/// The [`BlockGrid`] of `blk`, made once per drawing state and kept: the renderer, picking and
/// object snaps cull a large block with it.
pub fn block_grid(d: &cadcraft_doc::Drawing, blk: &std::sync::Arc<cadcraft_doc::Block>) -> std::sync::Arc<BlockGrid> {
    block_grid_in(d, blk, super::pipeline::bounds_context(d))
}

/// [`block_grid`] with the drawing state's `pipeline::bounds_context` already worked out (once
/// per build rather than once per reference).
pub(crate) fn block_grid_in(d: &cadcraft_doc::Drawing, blk: &std::sync::Arc<cadcraft_doc::Block>, context: u64) -> std::sync::Arc<BlockGrid> {
    let key = std::sync::Arc::as_ptr(blk) as usize;
    let slot = BLOCK_BOUNDS.lock().ok().and_then(|mut m| {
        if m.as_ref().is_none_or(|m| m.context != context) {
            *m = Some(BlockMemo {
                context,
                _blocks: d.blocks.values().map(std::sync::Arc::downgrade).collect(),
                by_block: std::collections::HashMap::new(),
            });
        }
        m.as_mut().map(|m| std::sync::Arc::clone(&m.by_block.entry(key).or_insert_with(|| (std::sync::Arc::downgrade(blk), IndexSlot::default())).1))
    });
    match slot {
        Some(slot) => std::sync::Arc::clone(slot.get_or_init(|| build_block_grid(d, blk))),
        None => build_block_grid(d, blk),
    }
}

fn build_block_grid(d: &cadcraft_doc::Drawing, blk: &cadcraft_doc::Block) -> std::sync::Arc<BlockGrid> {
    let mut cache = cadcraft_doc::BlockBoundsCache::default();
    let mut room = super::DimensionRoom::default();
    let bounds: Vec<super::Bounds2> = blk
        .entities
        .iter()
        .map(|be| {
            // Depth 1, as the renderer draws them: entities inside a block are not scaled for
            // the current annotation scale the way top-level annotative ones are.
            let mut b = cadcraft_doc::entity_bounds_cached(d, be, 1, &mut cache);
            if !b.is_empty() {
                // The grid serves model and paper space alike.
                for paper in [false, true] {
                    b = b.union(&super::dim_draw::dimensions_past_the_box(d, be, paper, &mut room));
                }
            }
            let size = b.width().max(b.height());
            if usable(&b) && size.is_finite() { b.expand(size * 0.1) } else { b }
        })
        .collect();
    let mut est = std::collections::HashMap::new();
    // A constant attribute definition is measured by its tag, as when it is edited, but a
    // reference draws its value.
    let constant = |be: &Entity| matches!(&be.kind, EntityKind::AttDef(a) if a.constant);
    let kept = (0u32..).zip(blk.entities.iter()).filter(|(_, be)| constant(be) || estimated(d, be, &mut est, 1)).map(|(i, _)| i).collect();
    let grid = Grid::build(&bounds);
    std::sync::Arc::new(BlockGrid { bounds, kept, grid })
}

/// A proxy entity draws its proxy graphics as AutoCAD does with PROXYSHOW 1, like block contents:
/// layer 0 and ByBlock in the picture stand for the proxy's own layer and properties. Other
/// unknown records draw nothing. `own` is the proxy's transparency without its locked-layer fade,
/// as for a block reference.
pub(crate) fn proxy(b: &mut Builder, ctx: &Ctx, e: &Entity, u: &cadcraft_doc::Unknown, own: u8) {
    if u.graphics.is_empty() || ctx.depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return;
    }
    let sub = Ctx { block_pstyle: b.named, block_transparency: own, ..sub_ctx(ctx, e, Mat3::IDENTITY) };
    for g in &u.graphics {
        if !b.expand() {
            break;
        }
        entity(b, &sub, g);
    }
}

/// Use the exact axes of a quarter turn for the straight-edge selection pass.
fn exact_quarter_turn(angle: f64) -> Option<Mat3> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    match angle.rem_euclid(TAU) {
        0.0 => Some(Mat3::IDENTITY),
        FRAC_PI_2 => Some(Mat3 { a: 0.0, b: 1.0, c: -1.0, d: 0.0, ..Mat3::IDENTITY }),
        PI => Some(Mat3::scale(-1.0, -1.0)),
        a if a == PI + FRAC_PI_2 => Some(Mat3 { a: 0.0, b: -1.0, c: 1.0, d: 0.0, ..Mat3::IDENTITY }),
        _ => None,
    }
}

/// Whether any object of the drawing may draw past its box ([`draws_past_box`]). Not (the common
/// case, and the one the cull is for) when no linetype of the drawing is decorated, or none is laid
/// out (a pick), and no plot style can widen a line or bring its own decorated linetype.
fn may_draw_past_box(b: &Builder, ctx: &Ctx) -> bool {
    (ctx.cull.is_some_and(|c| c.decorated_linetypes) && b.opts.linetypes && b.opts.text) || b.styles.is_some_and(|s| s.may_draw_past_box())
}

/// Whether `e`, drawn in `ctx`, can draw past its box before the viewport clips it, so culling it
/// by its box would lose what shows: text or shapes of its effective linetype (its own, its
/// layer's, the block reference's, or a plot style's in its place), or a plot style's line ends
/// and joins on a line wider than [`pen::WIDE_MM`] (#3898).
fn draws_past_box(b: &Builder, ctx: &Ctx, e: &Entity) -> bool {
    if !may_draw_past_box(b, ctx) {
        return false;
    }
    let (rgb, lw, lt, ..) = resolve(ctx, e, b.plotting);
    let named = b.styles.and_then(|s| s.named_index(ctx, &e.common));
    let lt = match b.styles.and_then(|s| s.linetype(rgb, named)) {
        Some(over) => over,
        None => lt,
    };
    // The draw lays out linetypes and builds their texts and shapes only when the options ask.
    if lt.as_ref().is_some_and(crate::decorated) && b.opts.linetypes && b.opts.text {
        return true;
    }
    b.styles.is_some_and(|s| {
        let lw = if b.opts.lineweights { lw } else { 0.0 };
        s.pen(rgb, named).shapes_lines() && s.apply(rgb, named, lw, b.opts.lineweights).1 > pen::WIDE_MM
    })
}

/// Draw block reference `e`. `own` is the reference's resolved transparency without its
/// locked-layer fade: what ByBlock children inherit (a child fades only for its own layer).
/// `shown`: the reference itself is visible; when not (its layer is off), only the block's objects
/// and attributes on layers of their own are drawn, and no clip frame.
pub(crate) fn insert(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, rgb: Ink, own: u8, shown: bool) {
    if ctx.depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return;
    }
    // A cancelled build draws nothing more, not even the reference's attributes (its list is
    // discarded).
    if b.opts.cancelled() {
        return;
    }
    if let Some(blk) = ctx.d.block(&ins.block) {
        // An external reference whose file was not found or could not be loaded, and so has no
        // contents, draws its stored path at the insertion point instead of nothing (its
        // attributes, if it has any, follow as for any reference).
        if let Some(path) = missing_xref_path(blk) {
            missing_xref(b, ctx, e, ins, path);
        }
        // On screen, a large block's entities away from the build window are left
        // out, so a site plan held in one block draws only the part in view, and they no longer
        // spend the block-expansion budget that would cut the visible part short. Not where an
        // object may draw past its box: a viewport's contents are then checked one by one below.
        let window = b.opts.view.filter(|w| !b.plotting && blk.entities.len() >= CULL_MIN_ENTITIES && !w.is_empty() && !may_draw_past_box(b, ctx));
        let grid = window.map(|_| block_grid_in(ctx.d, blk, b.bounds_context.unwrap_or_else(|| super::pipeline::bounds_context(ctx.d))));
        // ATTMODE (ATTDISP) for the block's constant attributes, as for its other attributes.
        let attmode = ctx.d.header.i64("ATTMODE", 1);
        // The reference's attributes by tag, gathered at the first constant definition that asks
        // and kept for the others and every copy.
        let mut carried = None;
        // Picking straight edges places the copies along a quarter turn's exact axes.
        let rotation = if b.straight { exact_quarter_turn(ins.rotation) } else { None };
        'copies: for m in ins.copy_transforms_turned(blk.base.xy(), rotation) {
            // Before the copy is set up (its transform, XCLIP region and part): a block with
            // no objects never reaches the check on its objects below.
            if b.opts.cancelled() {
                return;
            }
            if !b.expand() {
                break 'copies;
            }
            let mut sub = Ctx { block: Some(blk), block_pstyle: b.named, block_transparency: own, ..sub_ctx(ctx, e, m) };
            if b.straight {
                sub.xf = ctx.xf.then_before_stable(m);
            }
            // XCLIP: the copy is drawn on its own, then cut to the boundary.
            let clip = xclip_region(ins, &sub.xf);
            let mut part = clip.as_ref().map(|_| b.part());
            let target = part.as_mut().unwrap_or(&mut *b);
            let mut stop = false;
            // Near a point ([`crate::build_entities_near`]) only the objects whose box may reach
            // it are visited, from the kept R-tree of the block, not all of a huge block's: unless
            // one may draw past its box, when each is asked below.
            let near = match sub.cull {
                Some(c) if !may_draw_past_box(target, &sub) => c.near_objects(blk, &sub.xf, sub.depth, || target.opts.cancelled()),
                _ => None,
            };
            // On the screen, only those near the build window, from the block's grid, in block
            // order, with the window in this copy's coordinates; otherwise all.
            let near = near.or_else(|| {
                let (grid, w) = grid.as_ref().zip(window)?;
                let inv = sub.xf.inverse()?;
                crate::objects_at(&blk.entities, grid.near(&super::Bounds2::from_points(w.corners().iter().map(|p| inv.apply(*p)))))
            });
            let objects: Box<dyn Iterator<Item = (usize, &std::sync::Arc<Entity>)>> = match near {
                Some(near) => Box::new(near.into_iter()),
                None => Box::new(blk.entities.iter().enumerate()),
            };
            for (at, be) in objects {
                // A cancelled build ends the reference here, before the cull reads geometry
                // (a spline's control points) and without the clip, the frame and the
                // attributes below, unlike an expansion-budget stop, which finishes them.
                if target.opts.cancelled() {
                    return;
                }
                // Every visit is charged, drawn or not, so a block of definitions can't make
                // the copies loop free.
                if !target.expand() {
                    stop = true;
                    break;
                }
                // Attribute definitions inside blocks are not drawn (the reference's attributes
                // are), except a constant one: its value draws with the block's geometry.
                if let EntityKind::AttDef(a) = &be.kind {
                    if let Some(text) = constant_attribute(be, a, ins, attmode, &mut carried) {
                        entity(target, &sub, &text);
                    }
                    continue;
                }
                // Model space seen through a viewport builds only what can reach its window,
                // not the whole block to clip it away afterwards (#1719). An object that draws
                // past its box before the clip (a decorated linetype, a plot style's wide ends)
                // is built and clipped as before.
                // For a spline the cull may scan its controls and knots on every copy.
                // An invisible one pays no geometry cost, as in the normal draw path.
                if sub.cull.is_some() && matches!(be.kind, EntityKind::Spline(_)) {
                    let (_, _, _, _, visible, _, _) = resolve(&sub, be, target.plotting);
                    if !visible {
                        continue;
                    }
                }
                if sub.cull.is_some_and(|c| !c.reaches_in(blk, at, be, &sub.xf, sub.depth)) && !draws_past_box(target, &sub, be) {
                    continue;
                }
                entity(target, &sub, be);
            }
            // A cancel that came during the last object (a nested reference ends at its own
            // check and returns here) finishes no copy either: no clip, frame or attributes.
            if target.opts.cancelled() {
                return;
            }
            if let (Some(part), Some((region, inverted))) = (part, &clip) {
                b.list.expanded = part.list.expanded;
                b.list.truncated |= part.list.truncated;
                b.list.undashed = b.list.undashed.saturating_add(part.list.undashed);
                let limits = b.limits();
                if !append_clipped_keep(&mut b.list, &part.list, &if *inverted { Clip::Outside(region) } else { Clip::Poly(region) }, limits) {
                    b.spend();
                }
                if shown {
                    xclip_frame(b, ctx, region, rgb);
                }
            }
            if stop {
                break 'copies;
            }
        }
    }
    // What the reference drew so far (its clip frame) is on its layer, before clipped attributes
    // are appended after it with layers of their own.
    claim_layer(b, ctx, || common_layer(ctx, &e.common));
    attribute_copies(b, ctx, e, ins, rgb, own);
}

/// The attributes of reference `e`, on every copy of an array, each copy cut by the reference's clip.
fn attribute_copies(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, rgb: Ink, own: u8) {
    if ins.attribs.is_empty() || !b.opts.text {
        return;
    }
    // The block's first definition per tag (without case), built once for all the attributes of
    // all the copies.
    let mut defs: AttribDefs = AttribDefs::new();
    if let Some(blk) = ctx.d.block(&ins.block) {
        for be in blk.entities.iter() {
            if let EntityKind::AttDef(d) = &be.kind {
                defs.entry(d.tag.to_ascii_lowercase()).or_insert(be.as_ref());
            }
        }
    }
    // Every copy of an array shows the attributes, as it shows the block. In a window only those
    // that reach it are drawn.
    let (rows, cols) = ins.array_size();
    let near = ctx.cull.and_then(|c| c.win).filter(|_| rows > 1 || cols > 1).map(|win| (win, attributes_box(b, ctx, e, ins, &defs, (rgb, own))));
    for (row, col) in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
        if (row, col) != (0, 0) && (b.opts.cancelled() || !ins.attribs.iter().all(|_| b.expand())) {
            return;
        }
        let off = ins.copy_offset(row, col);
        if let Some((win, first)) = near {
            let by = ctx.xf.apply_vec(off);
            if !win.intersects(&Bounds2 { min: first.min + by, max: first.max + by }) {
                continue;
            }
        }
        let ctx = &Ctx { xf: ctx.xf.then_before(Mat3::translate(off)), ..ctx.clone() };
        // Attributes are cut by the reference's clip too.
        let attr_clip = ctx.d.block(&ins.block).and_then(|blk| xclip_region(ins, &ctx.xf.then_before(ins.transform(blk.base.xy()))));
        let mut part = attr_clip.as_ref().map(|_| b.part());
        let target = part.as_mut().unwrap_or(&mut *b);
        attributes(target, ctx, e, ins, &defs, (rgb, own));
        if let (Some(part), Some((region, inverted))) = (part, &attr_clip) {
            b.list.truncated |= part.list.truncated;
            let limits = b.limits();
            if !append_clipped_keep(&mut b.list, &part.list, &if *inverted { Clip::Outside(region) } else { Clip::Poly(region) }, limits) {
                b.spend();
            }
        }
    }
}

/// The box of all that the attributes of reference `e` draw at its first copy, wherever the area
/// being looked at is: a build leaves out the filled glyphs outside that area ([`Builder::shaped`]),
/// and what is left of the first copy does not tell where the labels of the others lie.
fn attributes_box(b: &Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, defs: &AttribDefs, inks: (Ink, u8)) -> Bounds2 {
    let opts = crate::Options { view: None, ..b.opts.clone() };
    let mut whole = Builder { opts: &opts, ..b.part() };
    attributes(&mut whole, ctx, e, ins, defs, inks);
    Bounds2::from_points(whole.list.verts.iter().chain(&whole.list.tris).copied())
}

/// The stored path of external reference `blk` when it is missing (its file not found or not
/// loaded) and so has no contents: what a reference to it draws ([`missing_xref`]).
fn missing_xref_path(blk: &cadcraft_doc::Block) -> Option<&str> {
    let missing = matches!(blk.xref_status, cadcraft_doc::XrefStatus::NotFound | cadcraft_doc::XrefStatus::Unresolved);
    blk.xref_path.as_deref().filter(|_| missing && blk.entities.is_empty())
}

/// The stand-in for a missing external reference: its stored path as a line of text at the
/// insertion point, along the reference's rotation, TEXTSIZE high at the reference's scale. The
/// path is shown as stored: `%` and `\` are written as text codes, so a `%%d` or `\U+` in it is
/// not read as one. Control characters (a line break, a tab, an escape) are left out. A path
/// longer than 260 characters shows its last 257 after `...`, so the file name stays.
fn missing_xref(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, path: &str) {
    const MAX: usize = 260;
    let shown: Vec<char> = path.chars().filter(|c| !c.is_control()).collect();
    let (dots, tail) = match shown.len().checked_sub(MAX) {
        Some(over) if over > 0 => ("...", shown.get(over + 3..).unwrap_or_default()),
        _ => ("", shown.as_slice()),
    };
    let size = ctx.d.header.f64("TEXTSIZE", 2.5);
    let size = if size.is_finite() && size > 0.0 { size } else { 2.5 };
    let scale = ins.scale.x.abs().max(ins.scale.y.abs());
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let text = cadcraft_doc::Text {
        insert: ins.insert,
        align_pt: None,
        height: size * scale,
        value: std::iter::once(dots.to_string())
            .chain(tail.iter().map(|&c| match c {
                '%' => "%%%".to_string(),
                '\\' => "%%092".to_string(),
                c => c.to_string(),
            }))
            .collect(),
        rotation: ins.rotation,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: cadcraft_doc::HAlign::Left,
        valign: cadcraft_doc::VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    entity(b, ctx, &Entity { handle: e.handle, common: e.common.clone(), kind: EntityKind::Text(text) });
}

/// A constant attribute definition `a` (`be`) of reference `ins`'s block as the text it draws:
/// its value, with the definition's properties. A constant value isn't copied into the reference's
/// attributes, so it is drawn from the definition. `None` for a variable definition (its attribute
/// is drawn instead), one ATTMODE hides (0 hides all, 1 the invisible ones), and one the reference
/// carries an attribute for (that attribute is drawn, not both). `carried`: the reference's
/// attributes by tag, gathered here on first use so that each definition costs one lookup (#1923).
fn constant_attribute<'i>(
    be: &Entity,
    a: &cadcraft_doc::Attrib,
    ins: &'i cadcraft_doc::Insert,
    attmode: i64,
    carried: &mut Option<BTreeMap<TagKey<'i>, &'i cadcraft_doc::Attrib>>,
) -> Option<Entity> {
    if !a.constant || !attribute_shown(a.invisible, attmode) || carried.get_or_insert_with(|| ins.attribs_by_tag()).contains_key(&TagKey(&a.tag)) {
        return None;
    }
    let kind = match a.multiline_text() {
        Some(m) => EntityKind::MText(m),
        None => EntityKind::Text(a.text.clone()),
    };
    Some(Entity { handle: be.handle, common: be.common.clone(), kind })
}

/// The XCLIP region of reference `ins` drawn through `xf` (block to drawing coordinates), and
/// whether it is inverted. `None` when the reference isn't clipped (no boundary, clipping off, a
/// degenerate outline).
fn xclip_region(ins: &cadcraft_doc::Insert, xf: &Mat3) -> Option<(clip::PolyClip, bool)> {
    let c = ins.clip.as_ref().filter(|c| c.active())?;
    let world: Vec<Vec2> = c.polygon().into_iter().map(|p| xf.apply(p)).collect();
    Some((clip::PolyClip::new(&world)?, c.inverted))
}

/// The clipping boundary's frame as XCLIPFRAME says: 0 hidden, 1 shown and plotted, 2 shown but
/// not plotted (the default). [`crate::Options::clip_frames`] draws it as 1 does.
fn xclip_frame(b: &mut Builder, ctx: &Ctx, region: &clip::PolyClip, rgb: Ink) {
    if b.straight {
        // A selection along a fence looks for the block's own edges, not its clip frame.
        return;
    }
    let mode = if b.opts.clip_frames { 1 } else { ctx.d.header.i64("XCLIPFRAME", 2) };
    if mode == 0 || (b.plotting && mode != 1) {
        return;
    }
    let mut frame = region.polygon().to_vec();
    if let Some(first) = frame.first().copied() {
        frame.push(first);
    }
    // The outline is in drawing coordinates already.
    let top = Ctx { xf: Mat3::IDENTITY, ..ctx.clone() };
    b.polyline(&top, rgb, 0.0, &frame);
}

/// Whether an attribute (or a constant attribute definition) is drawn under ATTMODE (ATTDISP):
/// 0 shows no attributes, 1 the visible ones, 2 all of them, the invisible ones included. Picking
/// follows the same rule, so what can't be seen can't be picked.
pub fn attribute_shown(invisible: bool, attmode: i64) -> bool {
    attmode != 0 && (!invisible || attmode == 2)
}

/// A block's attribute definitions by their tags in lower case.
type AttribDefs<'a> = std::collections::HashMap<String, &'a Entity>;

/// The attributes of block reference `e` (`ins`), whose block has the definitions `defs`; `rgb` and
/// `own` are the reference's colour and transparency.
fn attributes(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, defs: &AttribDefs, (rgb, own): (Ink, u8)) {
    if b.opts.text {
        // ATTMODE (ATTDISP): 0 shows no attributes, 1 the visible ones, 2 all of them.
        let attmode = ctx.d.header.i64("ATTMODE", 1);
        // The reference's transparency; each attribute draws with its own.
        let reference = (b.transparency, b.own_transparency);
        // In plots each attribute is on its own layer (that of the reference when it follows the
        // reference): what the reference drew before them is the reference's.
        claim_layer(b, ctx, || common_layer(ctx, &e.common));
        for a in &ins.attribs {
            // Hidden by a visibility state: hidden whatever ATTDISP says, as its definition is.
            if !attribute_shown(a.invisible, attmode) || a.modes.hidden {
                continue;
            }
            // A multiline attribute is drawn as its multiline text.
            let multiline = a.multiline_text();
            let sh = if multiline.is_none() { Some(place_text_entity(ctx.d, &a.text, &a.text.value).0) } else { None };
            // Properties of the attribute's definition (as AutoCAD copies them to the attribute
            // on insertion), except those set on the attribute itself: ByBlock = the reference's,
            // layer 0 from the definition = the reference's layer.
            let def = defs.get(&a.tag.to_ascii_lowercase()).copied();
            let (ink, lw, shown, t, attr_ctx, attr_layer) = match (def, a.props.is_empty()) {
                // Without a definition or properties of its own it follows the reference, hidden
                // with it (on a layer that is off).
                (None, true) => {
                    let (_, lw, _, _, shown, _, _) = resolve(ctx, e, b.plotting);
                    (rgb, lw, shown, reference, sub_ctx(ctx, e, Mat3::IDENTITY), e.common.layer.clone())
                }
                (def, _) => {
                    let c = a.props.over(&def.map(|d| d.common.clone()).unwrap_or_else(by_block));
                    let mut sub = sub_ctx(ctx, e, Mat3::IDENTITY);
                    // An attribute set on layer 0 itself is on layer 0 where its reference is,
                    // not on the reference's layer.
                    if a.props.layer.is_some() {
                        sub.block_layer.clone_from(&ctx.block_layer);
                    }
                    let (ink, lw, _, _, shown, layer_t, fade) = resolve_common(&sub, &c, b.plotting);
                    // ByBlock takes the reference's own transparency, not its locked-layer fade.
                    let t = if b.opts.transparency { transparency(c.transparency, layer_t, own) } else { 0 };
                    let shown_t = if b.opts.on_screen { t.max(fade) } else { t };
                    (ink, lw, shown, (shown_t, t), sub, c.layer)
                }
            };
            if shown {
                (b.transparency, b.own_transparency) = t;
                let lw = if b.opts.lineweights { lw } else { 0.0 };
                match (&multiline, &sh) {
                    (Some(m), _) => mtext(b, &attr_ctx, &attr_layer, m, ink, lw),
                    (None, Some(sh)) => b.shaped(ctx, ink, lw, sh),
                    (None, None) => {}
                }
                claim_layer(b, ctx, || named_layer(&attr_ctx, &attr_layer));
            }
        }
        (b.transparency, b.own_transparency) = reference;
    }
}

/// Properties that follow the block reference's (an attribute without a definition).
fn by_block() -> cadcraft_doc::Common {
    cadcraft_doc::Common {
        color: Color::ByBlock,
        linetype: "ByBlock".into(),
        lineweight: Lineweight::ByBlock,
        transparency: cadcraft_doc::Transparency::ByBlock,
        ..cadcraft_doc::Common::default()
    }
}
