//! Where the objects of a drawing draw, for a screen build that leaves out what is off its window.
//! An object is left out by its box only if it is of a kind that is known to draw inside it, as
//! the contents of a layout viewport are (`Cull::cull_box`): anything else is drawn always.

use std::collections::{HashMap, HashSet};

use cadcraft_doc::{BlockBoundsCache, Drawing, Entity, EntityKind, Insert};

use super::text_entity::text_ink_box;
use super::{Bounds2, Cull, blocks, dim_draw, point};

/// Measures where objects of `d` draw, keeping what it finds of each block definition. Use one
/// only while the drawing is unchanged; what the boxes depend on besides the object is in
/// `pipeline::bounds_context`.
pub(crate) struct Reach<'d> {
    d: &'d Drawing,
    boxes: BlockBoundsCache<'d>,
    /// What the objects of each block draw, in block coordinates: `None` when one may draw outside
    /// any box known of it, and while the block is being worked out, which a block that leads back
    /// to itself meets.
    contents: HashMap<&'d str, Option<Bounds2>>,
    /// The same of the blocks of dimensions, whose texts and points are measured another way.
    dimension_blocks: HashMap<&'d str, Option<Bounds2>>,
    /// The linetypes with text or shapes, which are drawn beside the line, by their name in lower case.
    decorated: HashSet<String>,
}

impl<'d> Reach<'d> {
    pub(crate) fn new(d: &'d Drawing) -> Self {
        let decorated = d.linetypes.iter().filter(|lt| super::decorated(lt)).map(|lt| lt.name.to_ascii_lowercase()).collect();
        Reach { d, boxes: BlockBoundsCache::default(), contents: HashMap::new(), dimension_blocks: HashMap::new(), decorated }
    }

    /// The document's box of `e` at nesting depth `depth`, and whether it is only an estimate:
    /// then `e` may draw anywhere and must not be left out. Otherwise the box holds all that `e`
    /// draws, or `e` draws nothing.
    pub(crate) fn of(&mut self, e: &Entity, depth: usize) -> (Bounds2, bool) {
        match self.drawn(e, depth) {
            Some(b) => (b, false),
            None => (cadcraft_doc::entity_bounds_cached(self.d, e, depth, &mut self.boxes), true),
        }
    }

    /// The box of what `e` draws; `None`: not known.
    fn drawn(&mut self, e: &Entity, depth: usize) -> Option<Bounds2> {
        let d = self.d;
        if depth >= cadcraft_doc::MAX_BLOCK_DEPTH || self.decorates(e) {
            return None;
        }
        // At the top level an annotative object draws at the current annotation scale. The box and
        // `Cull::drawn_box` measure it so; its parts, read here, are not scaled.
        let annotative = cadcraft_doc::is_annotative(e);
        let own = |boxes: &mut BlockBoundsCache<'d>| cadcraft_doc::entity_bounds_cached(d, e, depth, boxes);
        match &e.kind {
            // A dimension is measured by the parts of its block, or without one by its geometry; a
            // leader's arrowhead and a feature control frame by drawing them. On paper a negative
            // DIMLFAC gives a dimension another text.
            EntityKind::Dimension(_) | EntityKind::Leader(_) | EntityKind::Tolerance(_) if self.hidden(e) => Some(Bounds2::EMPTY),
            EntityKind::Dimension(_) if annotative => (depth == 0).then(|| Cull::drawn_box(d, e)).flatten(),
            EntityKind::Dimension(dm) => {
                let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
                let own = own(&mut self.boxes);
                if let Some(blk) = dm.block.as_ref().and_then(|n| d.block(n)) {
                    let parts = self.dimension_block(blk, depth)?;
                    let off = dm.insertion_point.xy();
                    let b = own.union(&Bounds2 { min: parts.min + off, max: parts.max + off });
                    if style.text_fill == 0 {
                        return Some(b);
                    }
                    // DIMTFILL: a background around each text of the block, as wide as an MTEXT's column.
                    let gap = style.text_gap.abs() * style.effective_scale(d.header.f64("DIMSCALE", 1.0));
                    let corners = blk.entities.iter().filter_map(|be| dim_draw::block_text_box(d, be, gap)).flatten();
                    return Some(b.union(&Bounds2::from_points(corners.map(|p| p + off).filter(|p| p.is_finite()))));
                }
                if style.linear_factor < 0.0
                    || [&style.dim_linetype, &style.ext_linetype1, &style.ext_linetype2].into_iter().any(|n| self.decorated_name(n))
                {
                    return None;
                }
                Some(own.union(&dim_draw::drawn_from_definition(d, dm, &style)))
            }
            EntityKind::Leader(_) | EntityKind::Tolerance(_) => (!annotative || depth == 0).then(|| Cull::drawn_box(d, e)).flatten(),
            EntityKind::Text(_) if annotative && depth == 0 => Cull::drawn_box(d, e),
            EntityKind::Text(t) if e.common.matches_layout_orientation() => Some(line_of_text(d, &cadcraft_doc::Text { rotation: 0.0, ..t.clone() })),
            EntityKind::Text(t) => Some(line_of_text(d, t)),
            EntityKind::Polyline3d(_) => Some(own(&mut self.boxes)),
            // As shown while it is edited: a reference draws the value of a constant one instead.
            EntityKind::AttDef(a) => {
                (!a.constant && !annotative).then(|| line_of_text(d, &cadcraft_doc::Text { value: a.tag.clone(), ..a.text.clone() }))
            }
            // A sized figure (PDMODE) reaches around the point, by the view's height.
            EntityKind::Point(_) => (!point::sized(d.header.i64("PDMODE", 0))).then(|| own(&mut self.boxes)),
            EntityKind::Insert(_) if annotative && depth == 0 => match d.anno_draw(e) {
                cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
                    let mut placed = d.anno_placed(e, factor, by);
                    placed.common.anno_scales.clear();
                    let EntityKind::Insert(ins) = &placed.kind else { return None };
                    self.reference(&placed, ins, depth)
                }
                _ => None,
            },
            EntityKind::Insert(ins) => self.reference(e, ins, depth),
            EntityKind::Unknown(u) if u.is_ole_frame() => None,
            EntityKind::Unknown(u) => u.graphics.iter().try_fold(Bounds2::EMPTY, |b, g| Some(b.union(&self.drawn(g, depth + 1)?))),
            _ => Cull::shape_box(e, || own(&mut self.boxes)),
        }
    }

    /// The box of what block reference `ins` (of object `e`) draws: its block's contents at each
    /// copy, its attributes and the frame of its clip.
    fn reference(&mut self, e: &Entity, ins: &Insert, depth: usize) -> Option<Bounds2> {
        let d = self.d;
        // An attribute hidden by itself shows with ATTMODE 2, and one of several lines is wrapped.
        let shown = d.header.i64("ATTMODE", 1) == 2;
        if ins.attribs.iter().any(|a| a.multiline.is_some() || (a.invisible && shown)) {
            return None;
        }
        // Its attributes, the frame of its clip, and its block as the document measures it.
        let own = cadcraft_doc::entity_bounds_cached(d, e, depth, &mut self.boxes);
        let blk = d.block(&ins.block)?;
        // The path that stands for a missing external reference has no box.
        if blocks::missing_xref_path(blk).is_some() {
            return None;
        }
        let inner = self.contents(blk, depth)?;
        let m = ins.transform(blk.base.xy());
        if cuts(ins, &m) {
            return Some(own);
        }
        let block = if inner.is_empty() { inner } else { Bounds2::from_points(inner.corners().map(|c| m.apply(c))) };
        let one = ins.attribs.iter().filter(|a| !a.invisible).fold(block, |b, a| b.union(&line_of_text(d, &a.text)));
        if one.is_empty() {
            return Some(own);
        }
        // The four corner copies of an array hold the others.
        let (rows, cols) = ins.array_size();
        let (last_row, last_col) = (rows.saturating_sub(1), cols.saturating_sub(1));
        Some([(0, 0), (0, last_col), (last_row, 0), (last_row, last_col)].into_iter().fold(own, |b, (r, c)| {
            let off = ins.copy_offset(r, c);
            b.union(&Bounds2 { min: one.min + off, max: one.max + off })
        }))
    }

    /// The box of what a dimension draws from its own block `blk`, in the block's coordinates. The
    /// document's box of an MTEXT holds what is drawn unless its paragraphs are formatted (spacing,
    /// indents and tabs are codes that start with `\p`): then it is drawn to measure it, which
    /// for each of thousands of dimensions would take longer than the build.
    fn dimension_block(&mut self, blk: &'d cadcraft_doc::Block, depth: usize) -> Option<Bounds2> {
        if let Some(known) = self.dimension_blocks.get(blk.name.as_str()) {
            return *known;
        }
        self.dimension_blocks.insert(&blk.name, None);
        let d = self.d;
        let b = blk.entities.iter().try_fold(Bounds2::EMPTY, |b, be| {
            let part = match &be.kind {
                _ if self.hidden(be) => Bounds2::EMPTY,
                EntityKind::MText(t) if t.contents.contains("\\p") || t.background.is_some() || t.columns.is_some() => Cull::drawn_text_box(d, be)?,
                EntityKind::MText(_) => roomy(cadcraft_doc::entity_bounds_cached(d, be, depth + 1, &mut self.boxes)),
                // Its points are the definition points, dots whatever PDMODE is.
                EntityKind::Point(_) => cadcraft_doc::entity_bounds_cached(d, be, depth + 1, &mut self.boxes),
                _ => self.drawn(be, depth + 1)?,
            };
            Some(b.union(&part))
        });
        self.dimension_blocks.insert(&blk.name, b);
        b
    }

    /// The box of what the objects of `blk` draw, in its coordinates; `None`: not known.
    fn contents(&mut self, blk: &'d cadcraft_doc::Block, depth: usize) -> Option<Bounds2> {
        if let Some(known) = self.contents.get(blk.name.as_str()) {
            return *known;
        }
        self.contents.insert(&blk.name, None);
        // An attribute definition that is not constant is not drawn: the reference's attribute is.
        let mut parts = blk.entities.iter().filter(|be| !matches!(&be.kind, EntityKind::AttDef(a) if !a.constant));
        let b = parts.try_fold(Bounds2::EMPTY, |b, be| if self.hidden(be) { Some(b) } else { Some(b.union(&self.drawn(be, depth + 1)?)) });
        self.contents.insert(&blk.name, b);
        b
    }

    /// Whether `e` draws nothing wherever it is placed: it is invisible, or on a layer of its own
    /// that is off or frozen. Not a reference, whose block can hold objects on other layers.
    fn hidden(&self, e: &Entity) -> bool {
        !matches!(e.kind, EntityKind::Insert(_))
            && (!e.common.visible || (e.common.layer != "0" && self.d.layer(&e.common.layer).is_some_and(|l| !l.visible())))
    }

    fn decorated_name(&self, name: &str) -> bool {
        !self.decorated.is_empty() && self.decorated.contains(&name.to_ascii_lowercase())
    }

    /// Whether `e`, or what its block takes from it, has a linetype with text or shapes. What a
    /// block takes from the reference drawn is not known here: see [`blocks::insert`].
    fn decorates(&self, e: &Entity) -> bool {
        if self.decorated.is_empty() {
            return false;
        }
        let named = |n: &str| self.decorated_name(n);
        let by_layer = e.common.linetype.eq_ignore_ascii_case("bylayer") || matches!(e.kind, EntityKind::Insert(_) | EntityKind::Unknown(_));
        named(&e.common.linetype) || (by_layer && self.d.layer(&e.common.layer).is_some_and(|l| named(&l.linetype)))
    }
}

/// The document's box `b` of a text is for the widest letters of the built-in font. As much room again
/// on every side is for those of any other.
fn roomy(b: Bounds2) -> Bounds2 {
    if b.is_empty() { b } else { b.expand(b.width().max(b.height())) }
}

/// The box of what a TEXT, or an attribute, draws. Its letters are measured only where the document's
/// box says little of them: stretched between two points, oblique or vertical. To measure each of
/// thousands of texts takes as long as to draw them.
fn line_of_text(d: &Drawing, t: &cadcraft_doc::Text) -> Bounds2 {
    use cadcraft_doc::HAlign;
    let vertical = || d.text_style(&t.style).is_some_and(|s| s.vertical);
    if t.oblique != 0.0 || matches!(t.halign, HAlign::Aligned | HAlign::Fit) || vertical() {
        return text_ink_box(d, t);
    }
    roomy(cadcraft_doc::entity_bounds(d, &Entity::new(cadcraft_doc::Handle(0), EntityKind::Text(t.clone())), 0))
}

/// Whether the clip of `ins`, placed by `m`, leaves only what is inside its boundary, which the
/// document's box holds: not an inverted one, nor one the reference's scale makes flat.
fn cuts(ins: &Insert, m: &cadcraft_geom::Mat3) -> bool {
    ins.clip.as_ref().filter(|c| c.active() && !c.inverted).is_some_and(|c| {
        let outline: Vec<_> = c.polygon().into_iter().map(|p| m.apply(p)).collect();
        let b = Bounds2::from_points(outline.iter().copied());
        cadcraft_geom::shoelace(&outline).abs() > 1e-15 && b.width() > 1e-9 && b.height() > 1e-9
    })
}
