use super::draw::stroke_with;
use super::props::default_lineweight;
use super::text_entity::{layout_mtext_entity, place_text_entity, style_font, text_style};
use super::{Builder, Color, Ctx, DimGeometry, DimText, Drawing, Entity, EntityKind, Ink, LineRole, Lineweight, Vec2, dim, ink};

/// The font settings of a dimension style's text style.
pub fn dim_text(d: &Drawing, st: &cadcraft_doc::DimStyle) -> DimText {
    let ts = text_style(d, &st.text_style);
    DimText { font: style_font(&ts), fixed_height: ts.height, width_factor: ts.width_factor, oblique: ts.oblique }
}

/// Geometry of a dimension in a drawing: its style, overrides and text font, measured as in
/// model space.
pub fn dimension_in(d: &Drawing, dm: &cadcraft_doc::Dimension) -> DimGeometry {
    dimension_in_space(d, dm, false)
}

/// Geometry of a dimension in a drawing, in paper space (`paper`) or model space: a negative
/// DIMLFAC scales the measurement in paper space only.
pub fn dimension_in_space(d: &Drawing, dm: &cadcraft_doc::Dimension, paper: bool) -> DimGeometry {
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
    styled_dimension(d, dm, style, paper, d.header.i64("TEXTFILL", 1) != 0)
}

pub(super) fn styled_dimension(
    d: &Drawing,
    dm: &cadcraft_doc::Dimension,
    style: cadcraft_doc::DimStyle,
    paper: bool,
    fill_glyphs: bool,
) -> DimGeometry {
    let font = dim_text(d, &style);
    dim::geometry_with_style(dm, style, d.header.f64("DIMSCALE", 1.0), &font, paper, fill_glyphs)
}

/// The definition top-level object `e` draws from when it is a dimension drawn from its
/// definition whose text can stand past the document's box ([`cadcraft_doc::entity_bounds`]),
/// which has room only beside the definition points: a linear or aligned one that may move its
/// text off the dimension line (DIMTMOVE 1 and 2, #2513), and any whose text style fixes the
/// height of its text, as those of Revit exports do: that box has room for the height, not for a
/// long text beside a short dimension. `shown` gives `e` as it draws at the view's annotation
/// scale, asked only for a dimension without a block or an annotative one (which draws from its
/// definition, whatever block it keeps). `None` for any other object; a dimension drawn from its
/// block is measured by the block. Selection measures what these draw, and a viewport does not
/// cull them by their box.
pub fn dimension_past_its_box(d: &Drawing, e: &Entity, shown: impl FnOnce() -> EntityKind) -> Option<cadcraft_doc::Dimension> {
    let from_block = |dm: &cadcraft_doc::Dimension| dm.block.as_ref().is_some_and(|n| d.block(n).is_some());
    let EntityKind::Dimension(stored) = &e.kind else { return None };
    if from_block(stored) && !cadcraft_doc::is_annotative(e) {
        return None;
    }
    let EntityKind::Dimension(dm) = shown() else { return None };
    if from_block(&dm) {
        return None;
    }
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
    let straight = matches!(dm.kind, cadcraft_doc::DimKind::Linear { .. } | cadcraft_doc::DimKind::Aligned);
    let moves = straight && !dm.user_text_pos && style.text_move != 0;
    if !moves && d.text_style(&style.text_style).is_none_or(|t| t.height <= 0.0) {
        return None;
    }
    Some(dm)
}

/// The box of what dimension `dm` of `style` (its own, with its overrides) draws from its definition
/// in model space. The document's box has room for its text and arrows, but not for all that large
/// sizes in the style, or a long text, make of them.
pub(crate) fn drawn_from_definition(d: &Drawing, dm: &cadcraft_doc::Dimension, style: &cadcraft_doc::DimStyle) -> cadcraft_geom::Bounds2 {
    let measured = |fill_glyphs: bool| {
        let g = styled_dimension(d, dm, style.clone(), false, fill_glyphs);
        let drawn = g.lines.iter().chain(&g.text).chain(g.text_glyphs.iter().flatten()).chain(&g.fills).flatten().chain(&g.text_fill);
        cadcraft_geom::Bounds2::from_points(drawn.copied().filter(|p| p.is_finite()))
    };
    // The outline of a letter holds its filled inside, which takes far longer to work out. But text the
    // user placed on a straight dimension moves clear of its lines, and how far depends on which of the
    // two is drawn.
    let outlined = measured(false);
    let straight = matches!(dm.kind, cadcraft_doc::DimKind::Linear { .. } | cadcraft_doc::DimKind::Aligned);
    if straight && dm.user_text_pos { outlined.union(&measured(true)) } else { outlined }
}

/// The room the dimensions of block definitions take past the boxes the document gives them
/// ([`dimension_room`]), measured so far: by nesting depth and space (a negative DIMLFAC scales
/// the text in paper space only), the box in block coordinates of each block. Use one only while
/// the drawing it measured is unchanged.
#[derive(Default)]
pub struct DimensionRoom {
    blocks: std::collections::HashMap<(usize, bool), std::collections::HashMap<String, cadcraft_geom::Bounds2>>,
}

/// The box of what the dimensions in the block of reference `ins`, and in the blocks nested in it,
/// draw where the document's box can miss it, in the coordinates `ins` is placed in: those
/// [`dimension_past_its_box`] names, a dimension drawn from its definition whose text can stand
/// past the room beside its definition points, which is all the box of a block holds of it
/// ([`cadcraft_doc::entity_bounds`]). The text of a short dimension at the height its text style
/// fixes stands past that room. Each copy of an array is placed as the document's box places it
/// (its four corner copies). What a reference's clip keeps is inside its boundary, which its box
/// holds, so a clipped reference adds nothing; neither does a dimension that is hidden itself or
/// on a layer of its own that is off or frozen. `paper`: whether the reference is in paper space.
/// `room` keeps the box of each block measured, so each is measured once.
pub fn dimension_room(d: &Drawing, ins: &cadcraft_doc::Insert, paper: bool, room: &mut DimensionRoom) -> cadcraft_geom::Bounds2 {
    reference_room(d, ins, 0, paper, room)
}

/// [`dimension_room`] of `ins` at nesting depth `depth`.
fn reference_room(d: &Drawing, ins: &cadcraft_doc::Insert, depth: usize, paper: bool, room: &mut DimensionRoom) -> cadcraft_geom::Bounds2 {
    use cadcraft_geom::Bounds2;
    if depth >= cadcraft_doc::MAX_BLOCK_DEPTH || ins.clip.as_ref().is_some_and(|c| c.active() && !c.inverted) {
        return Bounds2::EMPTY;
    }
    let Some(blk) = d.block(&ins.block) else { return Bounds2::EMPTY };
    let inner = block_room(d, blk, depth, paper, room);
    if inner.is_empty() {
        return Bounds2::EMPTY;
    }
    let m = ins.transform(blk.base.xy());
    let one = Bounds2::from_points(inner.corners().map(|c| m.apply(c)));
    let (rows, cols) = ins.array_size();
    let (last_row, last_col) = (rows.saturating_sub(1), cols.saturating_sub(1));
    [(0, 0), (0, last_col), (last_row, 0), (last_row, last_col)].into_iter().fold(Bounds2::EMPTY, |b, (r, c)| {
        let off = ins.copy_offset(r, c);
        b.union(&Bounds2 { min: one.min + off, max: one.max + off })
    })
}

/// The room of the dimensions of block `blk` (drawn `depth` blocks down) and of the references
/// nested in it, in block coordinates ([`dimension_room`]).
fn block_room(d: &Drawing, blk: &cadcraft_doc::Block, depth: usize, paper: bool, room: &mut DimensionRoom) -> cadcraft_geom::Bounds2 {
    use cadcraft_geom::Bounds2;
    if let Some(b) = room.blocks.get(&(depth, paper)).and_then(|m| m.get(blk.name.as_str())) {
        return *b;
    }
    // A block that leads back to itself is measured again one level down, until the depth runs
    // out: once per depth, however many references lead there.
    let mut b = Bounds2::EMPTY;
    for be in blk.entities.iter() {
        match &be.kind {
            EntityKind::Dimension(_) => {
                let hidden = !be.common.visible || (be.common.layer != "0" && d.layer(&be.common.layer).is_some_and(|l| !l.visible()));
                // In a block a dimension draws as it is stored: only a top-level one is scaled
                // for annotation.
                if let Some(dm) = (!hidden).then(|| dimension_past_its_box(d, be, || be.kind.clone())).flatten() {
                    let g = dimension_in_space(d, &dm, paper);
                    let drawn = g.lines.iter().chain(&g.text).chain(g.text_glyphs.iter().flatten()).flatten();
                    b = b.union(&Bounds2::from_points(drawn.copied().filter(|p| p.is_finite())));
                }
            }
            EntityKind::Insert(nested) => b = b.union(&reference_room(d, nested, depth + 1, paper, room)),
            _ => {}
        }
    }
    room.blocks.entry((depth, paper)).or_default().insert(blk.name.clone(), b);
    b
}

/// Whether the object `ctx` draws (or the block reference it is part of) is in paper space.
pub(crate) fn in_paper(ctx: &Ctx) -> bool {
    ctx.d.space_of(ctx.top).is_some_and(|s| s.is_paper())
}

/// The colour a dimension style colour variable (`color`: DIMCLRD, DIMCLRE, DIMCLRT) gives a part
/// of `e`: ByBlock is the object's own colour and ByLayer its layer's, as [`dimension`] resolves
/// them.
pub(crate) fn style_ink(ctx: &Ctx, e: &Entity, color: Color) -> Ink {
    let layer_name = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    let own = match e.common.color {
        Color::ByLayer => layer_color,
        Color::ByBlock => ctx.block_color,
        c => c,
    };
    ink(color, layer_color, own)
}

/// `lw` / `lt` are the dimension's own lineweight and linetype (ByBlock in DIMLWD, DIMLWE,
/// DIMLTYPE, DIMLTEX1 and DIMLTEX2).
pub(crate) fn dimension(
    b: &mut Builder,
    ctx: &Ctx,
    e: &Entity,
    dm: &cadcraft_doc::Dimension,
    lw: f32,
    lt: Option<&cadcraft_doc::Linetype>,
    ltscale: f64,
) {
    let d = ctx.d;
    let mut style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
    // With fills disabled the builder draws neither glyph interiors nor the DIMTFILL mask.
    if !b.opts.fill {
        style.text_fill = 0;
    }
    let g = styled_dimension(d, dm, style.clone(), in_paper(ctx), b.opts.fill && d.header.i64("TEXTFILL", 1) != 0);
    // DIMCLRD / DIMCLRE / DIMCLRT: ByBlock = the dimension's own colour.
    let layer_name = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    let own = match e.common.color {
        Color::ByLayer => layer_color,
        Color::ByBlock => ctx.block_color,
        c => c,
    };
    let dim_rgb = ink(style.dim_line_color, layer_color, own);
    let ext_rgb = ink(style.ext_line_color, layer_color, own);
    let txt_rgb = ink(style.text_color, layer_color, own);
    let layer = d.layer(layer_name);
    let weight = |v: i16| -> f32 {
        if !b.opts.lineweights {
            return 0.0;
        }
        match Lineweight::from_dxf(v) {
            Lineweight::ByBlock => lw,
            Lineweight::Mm100(x) => f32::from(x) / 100.0,
            Lineweight::ByLayer => match layer.map(|l| l.lineweight) {
                Some(Lineweight::Mm100(x)) => f32::from(x) / 100.0,
                _ => default_lineweight(d),
            },
            Lineweight::Default => default_lineweight(d),
        }
    };
    let ltype = |name: &str| -> Option<cadcraft_doc::Linetype> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "byblock" => lt.cloned(),
            "bylayer" => layer.and_then(|l| d.linetype(&l.linetype)).filter(|l| !l.pattern.is_empty()).cloned(),
            _ => d.linetype(name.trim()).filter(|l| !l.pattern.is_empty()).cloned(),
        }
    };
    let (dim_lw, ext_lw) = (weight(style.dim_lineweight), weight(style.ext_lineweight));
    let (dim_lt, ext1_lt, ext2_lt) = (ltype(&style.dim_linetype), ltype(&style.ext_linetype1), ltype(&style.ext_linetype2));
    let line_style = |i: usize| match g.line_roles.get(i).unwrap_or(&LineRole::Dim) {
        LineRole::Ext if g.ext2_lines.contains(&i) => (ext_rgb, ext_lw, ext2_lt.as_ref()),
        LineRole::Ext => (ext_rgb, ext_lw, ext1_lt.as_ref()),
        LineRole::Dim => (dim_rgb, dim_lw, dim_lt.as_ref()),
    };
    // The text's marks (arc length symbol, DIMINSPECT frame) come last, over the text background.
    // A selection along a fence takes a dimension's straight lines, not a curve's chords.
    let skipped: &[usize] = if b.straight { &g.curves } else { &[] };
    for (i, l) in g.lines.iter().enumerate().filter(|(i, _)| !g.text_marks.contains(i) && !skipped.contains(i)) {
        let (rgb, w, t) = line_style(i);
        stroke_with(b, ctx, rgb, w, t, ltscale, l);
    }
    for t in &g.fills {
        b.tris(ctx, dim_rgb, t);
    }
    // A selection along a fence takes the straight sides of a filled arrowhead.
    if b.straight {
        for s in &g.fill_sides {
            b.polyline(ctx, dim_rgb, dim_lw, s);
        }
    }
    dim_text_fill(b, ctx, e, &style, &g.text_fill);
    for (i, l) in g.lines.iter().enumerate().filter(|(i, _)| g.text_marks.contains(i) && !skipped.contains(i)) {
        let (rgb, w, t) = line_style(i);
        stroke_with(b, ctx, rgb, w, t, ltscale, l);
    }
    if b.opts.text {
        // Colours typed in the text show as in the MTEXT of its saved `*D` block (#4970).
        let by_layer = ink(Color::ByLayer, layer_color, ctx.block_color);
        for run in &g.text_colors {
            b.shaped(ctx, crate::text_entity::mtext_color(run.color, txt_rgb, by_layer), lw, &g.shaped_run(run));
        }
    }
}

/// DIMTFILL: a dimension's text background (`corners` from [`DimGeometry::text_fill`]) hides
/// what is drawn before it, in the drawing's background color (1) or DIMTFILLCLR (2).
pub(crate) fn dim_text_fill(b: &mut Builder, ctx: &Ctx, e: &Entity, style: &cadcraft_doc::DimStyle, corners: &[Vec2]) {
    let [p0, p1, p2, p3] = corners else { return };
    if !b.opts.fill || style.text_fill == 0 {
        return;
    }
    // DIMTFILLCLR ByBlock = the dimension's own color, as DIMCLRT.
    let layer_name = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    let own = match e.common.color {
        Color::ByLayer => layer_color,
        Color::ByBlock => ctx.block_color,
        c => c,
    };
    let n = b.list.prims.len();
    b.tris(ctx, ink(style.text_fill_color, layer_color, own), &[*p0, *p1, *p2, *p0, *p2, *p3]);
    if style.text_fill == 1 {
        b.mask(n);
    }
}

/// A dimension block's text, or one of the text's marks in `g` as the `*D` block writer makes
/// them: where the background goes. A mark is a line or, of several pieces, one open polyline;
/// blocks of earlier versions have a line for each piece. The block is drawn moved by `off`, to
/// where `g` has the marks.
pub(crate) fn starts_text_marks(be: &Entity, off: Vec2, g: &DimGeometry) -> bool {
    let near = |p: Vec2, q: Vec2| p.dist(q + off) < 1e-6;
    let mut marks = g.text_marks.iter().filter_map(|i| g.lines.get(*i));
    match &be.kind {
        EntityKind::MText(_) | EntityKind::Text(_) => true,
        EntityKind::Line(l) => {
            let (a, b) = (l.a.xy(), l.b.xy());
            marks.any(|m| m.windows(2).any(|w| matches!(w, [p, q] if near(*p, a) && near(*q, b))))
        }
        // The whole of a mark, point by point: a dimension line that is an arc is a polyline too.
        EntityKind::LwPolyline(l) if !l.closed => {
            marks.any(|m| m.len() == l.vertices.len() && m.iter().zip(&l.vertices).all(|(p, v)| v.bulge == 0.0 && near(*p, v.p)))
        }
        _ => false,
    }
}

/// The background of a dimension block's MTEXT or TEXT: its box widened by `gap` on every side,
/// turned with the text (corners in order); `None` for other entities.
pub(crate) fn block_text_box(d: &Drawing, be: &Entity, gap: f64) -> Option<Vec<Vec2>> {
    let t = match &be.kind {
        EntityKind::MText(t) => t,
        EntityKind::Text(t) => return text_box(d, t, gap),
        _ => return None,
    };
    let (bounds, at, rot) = (layout_mtext_entity(d, &cadcraft_doc::MText { rotation: 0.0, ..t.clone() }).bounds, t.insert.xy(), t.rotation);
    if !(bounds.width().is_finite() && bounds.height().is_finite()) || bounds.width() <= 0.0 {
        return None;
    }
    let (lo, hi) = (bounds.min - Vec2::new(gap, gap), bounds.max + Vec2::new(gap, gap));
    let (x, y) = (Vec2::from_angle(rot), Vec2::from_angle(rot).perp());
    let turn = |p: Vec2| at + x * (p.x - at.x) + y * (p.y - at.y);
    Some([lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)].into_iter().map(turn).collect())
}

/// The background of a TEXT as placed: the box of its strokes and glyph outlines along the text's
/// direction (the baseline from the insertion to the alignment point for Aligned and Fit),
/// widened by `gap` on every side.
fn text_box(d: &Drawing, t: &cadcraft_doc::Text, gap: f64) -> Option<Vec<Vec2>> {
    let (sh, _) = place_text_entity(d, t, &t.value);
    let rot = match (t.halign, t.align_pt) {
        (cadcraft_doc::HAlign::Aligned | cadcraft_doc::HAlign::Fit, Some(p)) if p.xy().dist(t.insert.xy()) > 1e-12 => t.insert.xy().angle_to(p.xy()),
        _ => t.rotation,
    };
    let (x, y) = (Vec2::from_angle(rot), Vec2::from_angle(rot).perp());
    let pts: Vec<Vec2> = sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).copied().collect();
    let first = pts.first()?;
    let start = (first.dot(x), first.dot(y), first.dot(x), first.dot(y));
    let (s0, u0, s1, u1) = pts.iter().fold(start, |(s0, u0, s1, u1), p| (s0.min(p.dot(x)), u0.min(p.dot(y)), s1.max(p.dot(x)), u1.max(p.dot(y))));
    if !(s1 - s0 > 0.0 && (s0 + s1 + u0 + u1).is_finite()) {
        return None;
    }
    let at = |s: f64, u: f64| x * s + y * u;
    Some(vec![at(s0 - gap, u0 - gap), at(s1 + gap, u0 - gap), at(s1 + gap, u1 + gap), at(s0 - gap, u1 + gap)])
}

/// Most texts of one dimension block that get a DIMTFILL background, and most of its SOLIDs
/// checked for covering one.
pub(crate) const MAX_FILL_TEXTS: usize = 64;

pub(crate) const MAX_FILL_SOLIDS: usize = 256;

/// Whether `be` is a SOLID that covers `p` (a text background the block holds already, as the
/// `*D` block of DIMTFILL 2 does).
pub(crate) fn solid_covers(be: &Entity, p: Vec2) -> bool {
    let EntityKind::Solid(s) = &be.kind else { return false };
    // SOLID corners go 1, 2, 4, 3 around the outline.
    let [c1, c2, c3, c4] = s.corners.map(|c| c.xy());
    let ring = [c1, c2, c4, c3];
    let next = [c2, c4, c3, c1];
    let sides: Vec<f64> = ring.iter().zip(next.iter()).map(|(a, b)| (*b - *a).cross(p - *a)).filter(|c| c.abs() > 1e-12).collect();
    !sides.is_empty() && (sides.iter().all(|c| *c > 0.0) || sides.iter().all(|c| *c < 0.0))
}
