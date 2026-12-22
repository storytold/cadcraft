use std::collections::BTreeMap;

use cadcraft_doc::TagKey;

use super::draw::entity;
use super::props::{layer_shown, resolve, resolve_common, transparency};
use super::text_entity::{mtext, mtext_rect, place_text_entity, text_rect};
use super::{Builder, Clip, Color, Ctx, Drawing, Entity, EntityKind, Ink, Lineweight, Mat3, Vec2, append_clipped_keep, clip, pen};
use crate::work::WorkBudget;
use cadcraft_geom::Bounds2;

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

/// A kept record's saved graphics, the objects [`proxy`] draws as part of the record's block.
pub(crate) fn saved_graphics(e: &Entity) -> &[Entity] {
    match &e.kind {
        EntityKind::Unknown(u) => &u.graphics,
        _ => &[],
    }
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

/// Whether `e`, drawn in `ctx`, can draw past its box before the viewport clips it, so culling it
/// by its box would lose what shows: text or shapes of its effective linetype (its own, its
/// layer's, the block reference's, or a plot style's in its place), or a plot style's line ends
/// and joins on a line wider than [`pen::WIDE_MM`] (#3898).
fn draws_past_box(b: &Builder, ctx: &Ctx, e: &Entity) -> bool {
    // Nothing to resolve (the common case, and the one the cull is for) when no linetype of the
    // drawing is decorated and no plot style can widen a line or bring its own decorated linetype.
    if !ctx.cull.is_some_and(|c| c.decorated_linetypes) && !b.styles.is_some_and(|s| s.may_draw_past_box()) {
        return false;
    }
    let (rgb, lw, lt, ..) = resolve(ctx, e, b.plotting, b.opts.linetypes);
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

/// `own` is the reference's resolved transparency without its locked-layer fade: what ByBlock
/// children inherit (a child fades only for its own layer).
pub(crate) fn insert(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, rgb: Ink, own: u8) {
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
        if let Some(path) = blk.xref_path.as_deref()
            && matches!(blk.xref_status, cadcraft_doc::XrefStatus::NotFound | cadcraft_doc::XrefStatus::Unresolved)
            && blk.entities.is_empty()
        {
            missing_xref(b, ctx, e, ins, path);
        }
        // ATTMODE (ATTDISP) for the block's constant attributes, as for its other attributes.
        let attmode = ctx.d.header.i64("ATTMODE", 1);
        // The reference's attributes by tag, gathered at the first constant definition that asks
        // and kept for the others and every copy.
        let mut carried = None;
        let mut refused = false;
        // A constant definition whose value the exact allowance refused: nothing else of this
        // reference may draw, as for a refused clip, because the value it could not pay for would
        // otherwise be copied or drawn for free.
        let mut refused_attribute = false;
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
            let clip = match ins.clip.as_ref() {
                None => XClip::None,
                Some(c) => xclip_region_within(b, c, &sub.xf),
            };
            let clip = match clip {
                XClip::None => None,
                XClip::Region(region, inverted) => Some((region, inverted)),
                // The allowance could not build the region: the copy must not draw unclipped,
                // because the clip removes targets the unclipped copy would add.
                XClip::Refused => {
                    refused = true;
                    break 'copies;
                }
            };
            let mut part = clip.as_ref().map(|_| b.part());
            let target = part.as_mut().unwrap_or(&mut *b);
            let mut stop = false;
            for be in blk.entities.iter() {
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
                // are), except a constant one: its value draws with the block's geometry. The
                // exact build charges the tag lookup, the carried map and the value's copies
                // before it makes them; the ordinary build keeps its unchanged helper.
                if let EntityKind::AttDef(a) = &be.kind {
                    if !draw_constant_attribute(target, &sub, be, a, ins, attmode, &mut carried) {
                        refused_attribute = true;
                        stop = true;
                        break;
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
                    let (_, _, _, _, visible, _, _) = resolve(&sub, be, target.plotting, false);
                    if !visible {
                        continue;
                    }
                }
                if sub.cull.is_some_and(|c| !c.reaches(be, &sub.xf, sub.depth)) && !draws_past_box(target, &sub, be) {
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
                if !append_clipped_keep(&mut b.list, &part.list, &if *inverted { Clip::Outside(region) } else { Clip::Poly(region) }, limits, b.work)
                {
                    b.spend();
                }
                xclip_frame(b, ctx, region, rgb);
            }
            if stop {
                break 'copies;
            }
        }
        // A refused region or constant value marked the build truncated. Nothing else of this
        // reference may draw: the attributes would be drawn without the clip too.
        if refused || refused_attribute {
            return;
        }
    }
    // Attributes are cut by the reference's clip too.
    let attr_clip = match ctx.d.block(&ins.block).and_then(|blk| {
        let xf = ctx.xf.then_before(ins.transform(blk.base.xy()));
        ins.clip.as_ref().map(|c| xclip_region_within(b, c, &xf))
    }) {
        Some(XClip::Region(region, inverted)) => Some((region, inverted)),
        // A refused attribute region draws no attribute at all, as for the copy above.
        Some(XClip::Refused) => return,
        _ => None,
    };
    let mut part = attr_clip.as_ref().map(|_| b.part());
    attributes(part.as_mut().unwrap_or(&mut *b), ctx, e, ins, rgb, own);
    if let (Some(part), Some((region, inverted))) = (part, &attr_clip) {
        b.list.truncated |= part.list.truncated;
        let limits = b.limits();
        if !append_clipped_keep(&mut b.list, &part.list, &if *inverted { Clip::Outside(region) } else { Clip::Poly(region) }, limits, b.work) {
            b.spend();
        }
    }
}

/// The parent and content geometry contexts a text-box walk reads.
#[derive(Clone, Copy)]
struct BoxContexts<'d, 'g, 's> {
    /// The context of the object being walked.
    geo: &'g GeoCtx<'d>,
    /// The context the object is drawn in (its block's placement).
    sub: &'s GeoCtx<'d>,
}

/// The box a non-container block entity draws: its own text, or a constant attribute definition's
/// value. `Err(())` when the work budget is spent.
fn plain_entity_box<'i>(
    contexts: BoxContexts<'_, '_, '_>,
    be: &Entity,
    gates: &[Gate],
    ins: Option<&'i cadcraft_doc::Insert>,
    carried: &mut Option<BTreeMap<TagKey<'i>, &'i cadcraft_doc::Attrib>>,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) -> std::result::Result<(), ()> {
    let BoxContexts { sub, .. } = contexts;
    if matches!(be.kind, EntityKind::AttDef(_)) {
        return constant_definition_box(contexts, be, ins, gates, carried, work, out);
    }
    if !text_box(sub, be, gates, work, out) {
        work.stopped();
        return Err(());
    }
    Ok(())
}

/// Add the box of a constant attribute definition `be` of the reference `ins` (`None` for a
/// dimension's block, which draws no values), charged before the value is copied: the build draws
/// that value with the block's geometry, so it is displayed content. `Err(())` when the work
/// budget is spent; `Ok(())` for a definition the build does not draw here.
fn constant_definition_box<'i>(
    contexts: BoxContexts<'_, '_, '_>,
    be: &Entity,
    ins: Option<&'i cadcraft_doc::Insert>,
    gates: &[Gate],
    carried: &mut Option<BTreeMap<TagKey<'i>, &'i cadcraft_doc::Attrib>>,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) -> std::result::Result<(), ()> {
    let BoxContexts { geo, sub } = contexts;
    let (EntityKind::AttDef(a), Some(ins)) = (&be.kind, ins) else { return Ok(()) };
    let attmode = geo.d.header.i64("ATTMODE", 1);
    let text = match constant_attribute_within(be, a, ins, attmode, carried, |n| work.charge(n)) {
        ConstantAttribute::None => return Ok(()),
        ConstantAttribute::Text(text) => text,
        ConstantAttribute::Refused => return Err(()),
    };
    if !text_box(sub, &text, gates, work, out) {
        work.stopped();
        return Err(());
    }
    Ok(())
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

/// Draw the constant value, returning false when the exact build cannot pay for it.
fn draw_constant_attribute<'i>(
    b: &mut Builder,
    ctx: &Ctx,
    be: &Entity,
    a: &cadcraft_doc::Attrib,
    ins: &'i cadcraft_doc::Insert,
    attmode: i64,
    carried: &mut Option<BTreeMap<TagKey<'i>, &'i cadcraft_doc::Attrib>>,
) -> bool {
    if b.work.is_none() {
        if let Some(text) = constant_attribute(be, a, ins, attmode, carried) {
            entity(b, ctx, &text);
        }
    } else {
        match constant_attribute_within(be, a, ins, attmode, carried, |n| b.spend_work(n)) {
            ConstantAttribute::None => {}
            ConstantAttribute::Text(text) => entity(b, ctx, &text),
            ConstantAttribute::Refused => return false,
        }
    }
    true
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

/// What [`constant_attribute_within`] found for one definition. [`ConstantAttribute::None`] is a
/// definition that draws nothing here; [`ConstantAttribute::Text`] its charged value. A refusal is
/// not the same as an absent value: the build must stop, or the value it could not pay for would
/// be copied and drawn for free.
enum ConstantAttribute {
    None,
    Text(Box<Entity>),
    Refused,
}

/// [`constant_attribute`] on an exact-selection build: the tag lookup, the carried map built on
/// first use and every payload the value copies are charged before they run. A definition that
/// draws nothing (a variable or hidden one, or a tag the reference carries) is
/// [`ConstantAttribute::None`]; the ordinary build keeps [`constant_attribute`] and never reaches
/// this, so it evaluates no estimate.
fn constant_attribute_within<'i>(
    be: &Entity,
    a: &cadcraft_doc::Attrib,
    ins: &'i cadcraft_doc::Insert,
    attmode: i64,
    carried: &mut Option<BTreeMap<TagKey<'i>, &'i cadcraft_doc::Attrib>>,
    mut charge: impl FnMut(usize) -> bool,
) -> ConstantAttribute {
    if !a.constant || attmode == 0 || (a.invisible && attmode != 2) {
        return ConstantAttribute::None;
    }
    // The map lookup compares the definition's tag with the map's keys; the map itself is built
    // once for the reference, not once per definition.
    if !charge(a.tag.len()) {
        return ConstantAttribute::Refused;
    }
    if carried.is_none() && !charge_carried_tags(ins, &mut charge) {
        return ConstantAttribute::Refused;
    }
    let map = carried.get_or_insert_with(|| {
        #[cfg(test)]
        CONSTANT_TAG_MAPS.with(|n| n.set(n.get().saturating_add(1)));
        ins.attribs_by_tag()
    });
    if map.contains_key(&TagKey(&a.tag)) {
        return ConstantAttribute::None;
    }
    // The value's copies: its text or multiline text and the properties its entity carries.
    if !charge_constant_value(a, &be.common, charge) {
        return ConstantAttribute::Refused;
    }
    #[cfg(test)]
    CONSTANT_VALUES.with(|n| n.set(n.get().saturating_add(1)));
    let kind = match a.multiline_text() {
        Some(m) => EntityKind::MText(m),
        None => EntityKind::Text(a.text.clone()),
    };
    ConstantAttribute::Text(Box::new(Entity { handle: be.handle, common: be.common.clone(), kind }))
}

/// Pay for the reference's carried-attribute tag map before `Insert::attribs_by_tag` builds it:
/// one entry per attribute and the tag its key compares by. The same shape as
/// [`charge_definition_tags`], which pays the block's own definitions.
fn charge_carried_tags(ins: &cadcraft_doc::Insert, mut charge: impl FnMut(usize) -> bool) -> bool {
    charge(ins.attribs.len().saturating_mul(32)) && ins.attribs.iter().all(|a| charge(a.tag.len()))
}

/// Pay for the value and common properties before cloning them. Charge the strings the estimator
/// reads and each common-property list before walking them.
fn charge_constant_value(a: &cadcraft_doc::Attrib, c: &cadcraft_doc::Common, mut charge: impl FnMut(usize) -> bool) -> bool {
    let (multiline_reads, multiline_copy) = a.multiline.as_ref().map_or((0, 0), |m| {
        let reads = m.mtext.contents.len().saturating_add(m.read_as.len());
        let columns = m.mtext.columns.as_ref().map_or(0, |cols| std::mem::size_of_val(cols.heights.as_slice()));
        // The scan prices its layout, but the value copy takes all the column heights and the
        // entire MTEXT style name.
        (reads, columns.saturating_add(m.mtext.style.len()))
    });
    let common = std::mem::size_of::<cadcraft_doc::Common>()
        .saturating_add(c.layer.len())
        .saturating_add(c.linetype.len())
        .saturating_add(c.plot_style.len())
        .saturating_add(std::mem::size_of_val(c.anno_scales.as_slice()))
        .saturating_add(std::mem::size_of_val(c.anno_moves.as_slice()))
        .saturating_add(std::mem::size_of_val(c.xdata.as_slice()));
    charge(a.text.value.len().saturating_add(multiline_reads))
        && charge(attrib_work(a).saturating_add(multiline_copy))
        && charge(common)
        && c.anno_scales.iter().all(|s| charge(s.name.len()))
        && c.anno_moves.iter().all(|m| charge(m.scale.len()))
        && c.xdata.iter().all(|t| charge(t.value.len()))
}

#[cfg(test)]
std::thread_local! {
    /// How many carried-attribute tag maps an exact build started to build (the test witness for
    /// a refusal that must precede the map).
    pub(crate) static CONSTANT_TAG_MAPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many constant attribute values an exact build started to copy.
    pub(crate) static CONSTANT_VALUES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn clip_candidate(clip: &cadcraft_doc::ClipBoundary) -> bool {
    clip.enabled && (2..=cadcraft_doc::MAX_CLIP_VERTICES).contains(&clip.points.len())
}

fn clip_outline_len(clip: &cadcraft_doc::ClipBoundary) -> usize {
    if clip.is_rectangle() { 4 } else { clip.points.len() }
}

/// The XCLIP region of `clip` drawn through `xf` (block to drawing coordinates), and whether it
/// is inverted. `None` when the boundary is not active or its outline is degenerate.
fn xclip_region(clip: &cadcraft_doc::ClipBoundary, xf: &Mat3) -> Option<(clip::PolyClip, bool)> {
    let c = Some(clip).filter(|c| c.enabled)?;
    let world: Vec<Vec2> = c.polygon().into_iter().map(|p| xf.apply(p)).collect();
    Some((clip::PolyClip::new(&world)?, c.inverted))
}

/// What an XCLIP build found: no active or usable boundary, a region, or the exact allowance's
/// refusal to pay for it. A refusal is not the same as an absent clip: the copy must not draw
/// unclipped, or it would add targets the clip removes.
enum XClip {
    None,
    Region(clip::PolyClip, bool),
    Refused,
}

/// [`xclip_region`] charged to the exact-selection allowance before the outline is copied,
/// mapped or built. `b.list` is marked truncated on a refusal. The ordinary build has no
/// allowance: its charges pass and it builds the same region as [`xclip_region`].
fn xclip_region_within(b: &mut Builder, clip: &cadcraft_doc::ClipBoundary, xf: &Mat3) -> XClip {
    if !clip_candidate(clip) {
        return XClip::None;
    }
    let c = clip;
    // The boundary copy, then the mapped world outline, then the region's own cleaning, bands and
    // triangulation. Each is charged before it is made.
    if !b.spend_work(c.points.len().saturating_add(clip_outline_len(c))) {
        return XClip::Refused;
    }
    let points = c.polygon();
    if !b.spend_work(points.len()) {
        return XClip::Refused;
    }
    let world: Vec<Vec2> = points.into_iter().map(|p| xf.apply(p)).collect();
    match b.clip_region(&world) {
        None => XClip::Refused,
        Some(None) => XClip::None,
        Some(Some(region)) => XClip::Region(region, c.inverted),
    }
}

/// The clipping boundary's frame as XCLIPFRAME says: 0 hidden, 1 shown and plotted, 2 shown but
/// not plotted (the default).
fn xclip_frame(b: &mut Builder, ctx: &Ctx, region: &clip::PolyClip, rgb: Ink) {
    if b.straight {
        // A selection along a fence looks for the block's own edges, not its clip frame.
        return;
    }
    let mode = ctx.d.header.i64("XCLIPFRAME", 2);
    if mode == 0 || (b.plotting && mode != 1) {
        return;
    }
    if !b.spend_work(region.polygon().len().saturating_add(1)) {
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

/// The attributes of block reference `e` (`ins`).
fn attributes(b: &mut Builder, ctx: &Ctx, e: &Entity, ins: &cadcraft_doc::Insert, rgb: Ink, own: u8) {
    if b.opts.text {
        // The reference's transparency; each attribute draws with its own.
        let reference = (b.transparency, b.own_transparency);
        // The block's first definition per tag (without case), built once for all the attributes.
        if b.work.is_some()
            && !ins.attribs.is_empty()
            && let Some(blk) = ctx.d.block(&ins.block)
            && !charge_definition_tags(blk, |n| b.spend_work(n))
        {
            return;
        }
        let defs = attribute_defs(ctx.d, ins);
        for a in &ins.attribs {
            if !b.spend_work(a.tag.len().saturating_add(1)) {
                break;
            }
            // ATTMODE (ATTDISP): 0 shows no attributes, 1 the visible ones, 2 all of them.
            let def = defs.get(&a.tag.to_ascii_lowercase()).copied();
            if !attribute_value_shown(ctx.d, ctx.block_layer.as_deref(), ctx.frozen, e, a, def, b.plotting) {
                continue;
            }
            if let Some(def) = def
                && b.entity_layout_payload(def).is_none()
            {
                break;
            }
            // A multiline attribute is drawn as its multiline text.
            if b.work.is_some() && a.multiline.is_some() && !b.spend_work(attrib_work(a)) {
                break;
            }
            let multiline = a.multiline_text();
            let sh = if multiline.is_none() {
                // The value's placement is charged before its style is looked up or it is shaped,
                // using the bounded attribute scan's own payload estimate.
                if !b.text_place(ctx.d, Some(&a.text.style), || attrib_work(a)) {
                    break;
                }
                Some(place_text_entity(ctx.d, &a.text, &a.text.value).0)
            } else {
                None
            };
            // Properties of the attribute's definition (as AutoCAD copies them to the attribute
            // on insertion), except those set on the attribute itself: ByBlock = the reference's,
            // layer 0 from the definition = the reference's layer.
            let (ink, lw, shown, t, attr_ctx, attr_layer) = match (def, a.props.is_empty()) {
                (None, true) => (rgb, resolve(ctx, e, b.plotting, false).1, true, reference, sub_ctx(ctx, e, Mat3::IDENTITY), e.common.layer.clone()),
                (def, _) => {
                    let c = attribute_common(a, def);
                    let mut sub = sub_ctx(ctx, e, Mat3::IDENTITY);
                    // An attribute set on layer 0 itself is on layer 0 where its reference is,
                    // not on the reference's layer.
                    if a.props.layer.is_some() {
                        sub.block_layer.clone_from(&ctx.block_layer);
                    }
                    let (ink, lw, _, _, shown, layer_t, fade) = resolve_common(&sub, &c, b.plotting, false);
                    // ByBlock takes the reference's own transparency, not its locked-layer fade.
                    let t = if b.opts.transparency { transparency(c.transparency, layer_t, own) } else { 0 };
                    let shown_t = if b.opts.on_screen { t.max(fade) } else { t };
                    (ink, lw, shown, (shown_t, t), sub, c.layer)
                }
            };
            if !shown {
                continue;
            }
            (b.transparency, b.own_transparency) = t;
            let lw = if b.opts.lineweights { lw } else { 0.0 };
            match (&multiline, &sh) {
                (Some(m), _) => mtext(b, &attr_ctx, &attr_layer, m, ink, lw, false),
                (None, Some(sh)) => b.shaped(ctx, ink, lw, sh),
                (None, None) => {}
            }
        }
        (b.transparency, b.own_transparency) = reference;
    }
}
/// The block's first attribute definition per tag, without case: the one an attribute's
/// properties are taken from.
fn attribute_defs<'a>(d: &'a Drawing, ins: &cadcraft_doc::Insert) -> std::collections::HashMap<String, &'a Entity> {
    attribute_defs_of(d, &ins.block, &ins.attribs)
}

/// [`attribute_defs`] for a container that does not carry an `Insert` of its own (a dimension's
/// `*D` block holds no values, so this is only reached for references and multileaders).
fn attribute_defs_of<'a>(d: &'a Drawing, block: &str, attribs: &[cadcraft_doc::Attrib]) -> std::collections::HashMap<String, &'a Entity> {
    let mut defs: std::collections::HashMap<String, &Entity> = std::collections::HashMap::new();
    if !attribs.is_empty()
        && let Some(blk) = d.block(block)
    {
        for be in blk.entities.iter() {
            if let EntityKind::AttDef(ad) = &be.kind {
                defs.entry(ad.tag.to_ascii_lowercase()).or_insert(be.as_ref());
            }
        }
    }
    defs
}

/// Pay for the scan and the folded tag copies before building the definition lookup.
fn charge_definition_tags(blk: &cadcraft_doc::Block, mut charge: impl FnMut(usize) -> bool) -> bool {
    charge(blk.entities.len().saturating_mul(32))
        && blk.entities.iter().all(|e| match &e.kind {
            EntityKind::AttDef(a) => charge(a.tag.len()),
            _ => true,
        })
}

/// The properties attribute `a` draws with: its own and its definition's (as AutoCAD copies
/// them to the attribute on insertion), or ByBlock when it has neither. Layer 0 then takes the
/// reference's effective layer in [`resolve_common`], as every layer-0 object in a block does.
fn attribute_common(a: &cadcraft_doc::Attrib, def: Option<&Entity>) -> cadcraft_doc::Common {
    a.props.over(&def.map(|d| d.common.clone()).unwrap_or_else(by_block))
}

/// Whether a build draws attribute `a` of block reference `e` here: ATTMODE, the attribute's own
/// invisible flag, and the visibility the properties it takes from its first matching definition
/// (or from the reference, without one) resolve to — its effective layer's on/thawed state, the
/// layers frozen in the view and the definition's own visible flag. Only those two properties
/// decide visibility, so this borrows them from the value and its definition rather than copying
/// the properties the build resolves colours from.
fn attribute_value_shown(
    d: &Drawing,
    inherited: Option<&str>,
    frozen: &[String],
    e: &Entity,
    a: &cadcraft_doc::Attrib,
    def: Option<&Entity>,
    plotting: bool,
) -> bool {
    let attmode = d.header.i64("ATTMODE", 1);
    if !attribute_shown(a.invisible, attmode) || a.modes.hidden {
        return false;
    }
    let layer = a.props.layer.as_deref().or(def.map(|d| d.common.layer.as_str())).unwrap_or("0");
    let visible = def.is_none_or(|d| d.common.visible);
    // As the build resolves it: layer 0 set on the attribute itself is layer 0 where its reference
    // is, and layer 0 from the definition takes the reference's effective layer (`sub_ctx`).
    let block_layer = if a.props.layer.is_some() { inherited } else { inherited_layer(inherited, e) };
    layer_shown(d, frozen, block_layer, layer, visible, plotting)
}

/// The most attribute text boxes [`drawn_attribute_boxes`] returns (a hostile file can hold any
/// number of attributes). The definition scan is bounded by the same number: a block with more
/// entities than this is not searched for value text at all, because a partial definition map
/// could report a value the renderer hides.
pub const MAX_ATTRIBUTE_BOXES: usize = 4096;

/// The most work one [`drawn_attribute_boxes`] call may stand for, in the share of bytes
/// [`cadcraft_doc::anno_work`] and the lengths it measures: the annotation copy, the definition
/// scan, the value text it shapes into a box, and the clip region it builds. A pick runs on every
/// mouse move, so a hostile reference with megabytes of value text must be refused **before** the
/// copy, the map or the region is made — a count cap applied after the work does not bound it.
pub const MAX_ATTRIBUTE_WORK: usize = cadcraft_doc::MAX_ANNO_WORK;

/// The most block-reference visits one [`drawn_attribute_boxes`] call makes while it collects the
/// values of nested references and their row/column copies. A hostile block graph or a huge array
/// would otherwise make one pick walk without bound; stopping early only leaves out further
/// values, never the clip of one it reports.
const MAX_ATTRIBUTE_VISITS: usize = MAX_ATTRIBUTE_BOXES;

/// The drawing-owned style tables one bounded text scan has charged whole. The by-name lookup
/// builds its lazy name index at most once per table change, so a scan pays that build once; every
/// later lookup in the same scan pays its own names.
#[derive(Default)]
pub(crate) struct StyleCharges {
    pub(crate) text: bool,
    pub(crate) dim: bool,
    pub(crate) table: bool,
}

impl StyleCharges {
    /// Whether this is the scan's first lookup in the table: only then is the whole table charged.
    pub(crate) fn whole(paid: &mut bool) -> bool {
        let first = !*paid;
        *paid = true;
        first
    }
}

/// The bounded work of one [`drawn_attribute_boxes`] call: the bytes of the payloads it copies or
/// shapes, checked against [`MAX_ATTRIBUTE_WORK`], and its reference visits, checked against
/// [`MAX_ATTRIBUTE_VISITS`]. Both are charged before the work they stand for. `complete` records
/// whether a limit stopped the walk: the boxes it collected are then not the whole set, and a
/// caller that must prove a whole reference is inside a window refuses instead.
struct AttributeWork {
    bytes: usize,
    /// The scan's own allowance ([`MAX_ATTRIBUTE_WORK`], or the smaller share of a caller's
    /// view-wide allowance it was handed). Every copy, lookup and placement is checked against
    /// it **before** the work runs.
    limit: usize,
    visits: usize,
    complete: bool,
    /// The style tables this scan has already paid for whole ([`StyleCharges`]).
    style_tables: StyleCharges,
    /// Lookup name (without case) -> the style table index it resolved to (`None`: no style). A
    /// name searched once in this scan costs only the found style's payload when it repeats, so a
    /// large table with many values on one style stays inside the allowance.
    styles: std::collections::HashMap<String, Option<usize>>,
}

impl AttributeWork {
    #[cfg(test)]
    fn new() -> AttributeWork {
        AttributeWork::with_limit(MAX_ATTRIBUTE_WORK)
    }
    /// A scan that may charge at most `limit` bytes, so a caller measuring many containers draws
    /// them from one view-wide allowance instead of a fresh per-container cap.
    fn with_limit(limit: usize) -> AttributeWork {
        AttributeWork {
            bytes: 0,
            limit: limit.min(MAX_ATTRIBUTE_WORK),
            visits: 0,
            complete: true,
            style_tables: StyleCharges::default(),
            styles: std::collections::HashMap::new(),
        }
    }
    /// Charge `bytes`; false once the call's budget is spent.
    fn charge(&mut self, bytes: usize) -> bool {
        self.bytes = self.bytes.saturating_add(bytes);
        self.bytes <= self.limit
    }
    /// Charge the drawing-owned text-style search and the copy a placement makes of the found
    /// style, before either runs. The search is charged as each style is read; a name this scan
    /// already searched is not read again, so only its payload is charged on a repeat. False once
    /// the allowance is spent, and nothing is looked up for free.
    fn charge_style(&mut self, d: &Drawing, name: &str) -> bool {
        let key = name.to_ascii_lowercase();
        if let Some(found) = self.styles.get(&key).copied() {
            return match found.and_then(|i| d.text_styles.get(i)) {
                Some(ts) => self.charge(ts.name.len().saturating_add(ts.font.len()).saturating_add(ts.big_font.len()).saturating_add(128)),
                None => self.charge(128),
            };
        }
        // The cache key is copied for this scan; charge it before the allocation.
        if !self.charge(name.len().saturating_add(1)) {
            return false;
        }
        // The first lookup in the drawing's text-style table pays the whole table, covering the
        // lazy name index the by-name lookup builds at most once per table change. Later
        // lookups in this scan pay their own names.
        let whole_table = StyleCharges::whole(&mut self.style_tables.text);
        let mut found = None;
        for (i, ts) in d.text_styles.iter().enumerate() {
            if !self.charge(ts.name.len().saturating_add(name.len()).saturating_add(1).saturating_mul(2)) {
                return false;
            }
            if found.is_none() && ts.name.eq_ignore_ascii_case(name) {
                found = Some(i);
                if !whole_table {
                    break;
                }
            }
        }
        let ok = match found.and_then(|i| d.text_styles.get(i)) {
            Some(ts) => self.charge(ts.name.len().saturating_add(ts.font.len()).saturating_add(ts.big_font.len()).saturating_add(128)),
            None => self.charge(128),
        };
        if !ok {
            return false;
        }
        self.styles.insert(key, found);
        true
    }

    /// Charge one visited reference, block entity or row/column cell; false once the cap is spent.
    fn visit(&mut self) -> bool {
        self.visits = self.visits.saturating_add(1);
        self.visits <= MAX_ATTRIBUTE_VISITS && self.charge(1)
    }
    /// Charge `objects` a block-graph loop search looked at against the same visit budget;
    /// false once the caller's allowance is spent, which stops the scan as an incomplete one.
    fn work(&mut self, objects: usize, cap: usize) -> bool {
        self.visits = self.visits.saturating_add(objects);
        self.visits <= cap && self.charge(objects)
    }
    /// A limit stopped the walk before it covered the reference's values: what it collected is not
    /// proof of completeness.
    fn stopped(&mut self) {
        self.complete = false;
    }
}

/// One clip a value draws through: its region and whether it hides what is inside it.
///
/// Shared: one region covers every value of a reference, and a title block has many.
type Gate = std::sync::Arc<(clip::PolyClip, bool)>;

/// The most triangles one composed value region may hold: an area probe refuses a value whose
/// clips would make more, rather than allocating them or returning a partial region.
pub const MAX_CLIP_TRIANGLES: usize = 1024;

/// A value's text box and the clips that decide which part of it draws.
///
/// Text is hit anywhere inside its box, so a value whose reference (or a containing reference)
/// clips the box is an eligible target only where every clip keeps the box — not over the whole
/// uncut rectangle. An inverted clip keeps what is outside the region. Only a box whose clip
/// cannot be built (a degenerate outline) is the whole box, as the renderer draws it uncut.
#[derive(Clone, Debug)]
pub struct TextBox {
    /// The value's own text box, before clipping: the final placed rectangle's axis-aligned box,
    /// as plain text is hit anywhere inside its own.
    pub boxed: Bounds2,
    /// The clips it draws through, from its own reference out to the drawing's top level, shared
    /// with the reference's other values.
    clips: Vec<Gate>,
    /// The work composing the visible region may stand for, charged to the call's budget before
    /// the box is reported ([`clip_cost`]). An area test that would spend more refuses the value.
    clip_budget: usize,
    /// The composed visible triangles, or `None` when composing them would pass
    /// [`TextBox::clip_budget`] or [`MAX_CLIP_TRIANGLES`]: an area test then refuses the value
    /// instead of returning a partial or uncut region. Composed once per box, not per probe.
    region: std::sync::OnceLock<Option<Vec<Vec2>>>,
}

impl TextBox {
    /// A box that takes the whole work its own clips stand for: the unit tests build boxes
    /// without the collector's charge. The collector uses [`TextBox::with_budget`].
    #[cfg(test)]
    fn new(boxed: Bounds2, clips: Vec<Gate>) -> TextBox {
        let clip_budget = clip_cost(&clips, &boxed);
        TextBox::with_budget(boxed, clips, clip_budget)
    }
    /// A box whose composed region may spend `clip_budget` work, already charged to the call.
    fn with_budget(boxed: Bounds2, clips: Vec<Gate>, clip_budget: usize) -> TextBox {
        TextBox { boxed, clips, clip_budget, region: std::sync::OnceLock::new() }
    }
    /// Whether the drawn part of the value covers `p`.
    pub fn contains(&self, p: Vec2) -> bool {
        self.allow(p)
    }
    /// Whether the drawn part of the value meets the segment `a`→`b`: the fence and polygon tests.
    pub fn hits_segment(&self, a: Vec2, b: Vec2) -> bool {
        let Some((p, q)) = clip::clip_segment(a, b, &self.boxed) else { return false };
        if self.clips.is_empty() {
            return true;
        }
        // `clip_segment` left the piece inside the box: split it where every clip's outline
        // crosses it, and each piece is wholly kept or wholly hidden.
        let d = q - p;
        let mut ts = vec![0.0, 1.0];
        for gate in &self.clips {
            let (region, _) = &**gate;
            let poly = region.polygon();
            let n = poly.len();
            for i in 0..n {
                let (Some(u), Some(v)) = (poly.get(i), poly.get((i + 1) % n)) else { continue };
                let e = *v - *u;
                let den = d.cross(e);
                if den.abs() < 1e-300 {
                    continue;
                }
                let t = (*u - p).cross(e) / den;
                if (0.0..=1.0).contains(&t) {
                    ts.push(t);
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup();
        if ts.iter().any(|t| self.allow(p + d * *t))
            || ts.windows(2).any(|w| {
                let (Some(t0), Some(t1)) = (w.first(), w.get(1)) else { return false };
                t1 > t0 && self.allow(p + d * ((t0 + t1) / 2.0))
            })
        {
            return true;
        }
        // A tangent or a contact at the end of the fence may have no kept interval. The
        // clipped triangles describe the closed boundary even where the parity test is open.
        let fence = cadcraft_geom::Line::new(p, q);
        self.visible_triangles().is_some_and(|tris| {
            tris.as_chunks::<3>().0.iter().any(|t| {
                t.iter().zip(t.iter().cycle().skip(1)).take(3).any(|(&u, &v)| {
                    let side = cadcraft_geom::Line::new(u, v);
                    side.dist(p) <= 1e-9 || side.dist(q) <= 1e-9 || cadcraft_geom::line_line(&fence, &side).is_some()
                })
            })
        })
    }
    /// Whether the probe box `bx` meets the drawn part of the value: the crossing-window test.
    pub fn intersects(&self, bx: &Bounds2) -> bool {
        let area = box_intersection(&self.boxed, bx);
        if area.is_empty() {
            return false;
        }
        if self.clips.is_empty() {
            return true;
        }
        if area.corners().iter().any(|c| self.allow(*c)) {
            return true;
        }
        // A kept component can sit entirely inside the probe, including a hole of an inverted
        // even-odd clip. Test the filled region too; no box corner reaches that case. A region
        // whose composition is past this value's budget is refused rather than approximated.
        let Some(tris) = self.visible_triangles() else { return false };
        clip::clip_triangles(tris, &area).as_chunks::<3>().0.iter().any(|tri| {
            let [a, b, c] = tri;
            (*b - *a).cross(*c - *a).abs() > 0.0 && self.allow(*a / 3.0 + *b / 3.0 + *c / 3.0)
        })
    }
    /// Whether a crossing polygon meets the drawn part of the value, including full containment.
    pub fn intersects_polygon(&self, poly: &[Vec2]) -> bool {
        if poly.len() < 3 {
            return false;
        }
        if poly.iter().any(|p| self.allow(*p))
            || poly.iter().zip(poly.iter().cycle().skip(1)).take(poly.len()).any(|(a, b)| self.hits_segment(*a, *b))
        {
            return true;
        }
        // No query edge enters the value: only an enclosed kept component can make the hit.
        let Some(tris) = self.visible_triangles() else { return false };
        tris.as_chunks::<3>().0.iter().any(|tri| {
            let [a, b, c] = tri;
            [*a, *b, *c, *a / 3.0 + *b / 3.0 + *c / 3.0].iter().any(|p| self.allow(*p) && cadcraft_geom::point_in_polygon(poly, *p))
        })
    }
    /// Whether the whole drawn part of this value lies inside `poly`: a window polygon's
    /// enclosure proof, on a fresh [`WindowProof`]. A caller proving several values against one
    /// window shares a [`WindowProof`] instead, so their proofs together stay inside one bound.
    pub fn inside_polygon(&self, poly: &[Vec2]) -> bool {
        WindowProof::new(poly).is_some_and(|mut proof| proof.encloses(self))
    }
    /// Filled eligible region, composed once within this value's [`TextBox::clip_budget`]. Each
    /// clip keeps or removes its part of the triangles before it: an inverted clip subtracts its
    /// region, including even-odd holes. The renderer's approximate outside-triangle helper
    /// deliberately retains boundary-crossing triangles, so it cannot decide exact hit regions.
    /// `None` when the composition would spend more than the budget charged for it, or hold more
    /// than [`MAX_CLIP_TRIANGLES`]: the area tests then refuse the value, never cut short.
    fn visible_triangles(&self) -> Option<&[Vec2]> {
        self.region.get_or_init(|| self.compose_region()).as_deref()
    }
    fn compose_region(&self) -> Option<Vec<Vec2>> {
        let mut budget = WorkBudget::new(self.clip_budget, MAX_CLIP_TRIANGLES.saturating_mul(3));
        self.compose_with(&mut budget)
    }
    /// The same composition, spending `budget`: the unit tests pass their own to check the work it
    /// charges and the lists it builds. Every scan, clip, triangulation and append is charged
    /// before it runs; a spend the budget refuses returns `None` for the whole region, so a probe
    /// never hits with a partial or uncut value.
    fn compose_with(&self, budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
        let c = self.boxed.corners();
        if !budget.keep(6, 6) {
            return None;
        }
        let mut tris = vec![c[0], c[1], c[2], c[0], c[2], c[3]];
        for gate in &self.clips {
            let (region, inverted) = &**gate;
            tris = if *inverted { subtract_region(&tris, region, budget)? } else { region.clip_triangles_bounded(&tris, budget)? };
        }
        // Every append above keeps the cap; this also states the final region's contract.
        (tris.len() / 3 <= MAX_CLIP_TRIANGLES).then_some(tris)
    }
    /// Whether the drawn part of the value covers `p`.
    fn allow(&self, p: Vec2) -> bool {
        self.boxed.contains(p)
            && self.clips.iter().all(|gate| {
                let (region, inverted) = &**gate;
                region.contains(p) != *inverted
            })
    }
}

/// The work composing a value's visible region from `clips` stands for, in [`WorkBudget`] units,
/// and charged to the call before a box is reported. Each gate cuts the pieces before it: a
/// clipping gate pays a wholly-inside probe over its outline — its band scans included — and its
/// region triangles; an inverted gate pays the even-odd triangulation of a difference, so its
/// bound grows with the outline squared. `boxed` is the value's own box, which holds every piece
/// the gates cut it into, so the probe's band range is bounded by it. At most
/// [`MAX_CLIP_TRIANGLES`] pieces pass on, and the budget built from this charge is what the
/// composition actually spends, so a region the charge cannot cover is refused whole rather than
/// cut short.
fn clip_cost(clips: &[Gate], boxed: &Bounds2) -> usize {
    // The starting box is two triangles, six vertices.
    let mut cost = 6usize;
    let mut pieces = 2usize;
    for gate in clips {
        let (region, inverted) = &**gate;
        let n = region.polygon().len().max(3);
        let per_piece = if *inverted {
            // Its bounds test, the copies fed to the triangulator and the kept pieces it checks,
            // plus the triangulation itself.
            SUBTRACT_PIECE_WORK.saturating_add(subtract_triangulation_work(n))
        } else {
            // The wholly-inside probe over the bands this box spans, one test and one clip against
            // each region triangle.
            3usize
                .saturating_add(clip::CLIP_PROBE_WORK)
                .saturating_add(region.probe_band_work(boxed))
                .saturating_add(n)
                .saturating_add(region.tri_count().saturating_mul(clip::CLIP_REGION_WORK))
        };
        cost = cost.saturating_add(pieces.saturating_mul(per_piece));
        pieces = pieces.saturating_mul(n.saturating_add(3)).min(MAX_CLIP_TRIANGLES);
    }
    cost
}

/// Work one piece spends in [`subtract_region`] beyond the triangulation: its bounds test, the
/// copies fed to the triangulator, and the kept pieces it checks and appends.
const SUBTRACT_PIECE_WORK: usize = 32;

/// Work triangulating the even-odd difference of one piece and a region outline of `n` vertices:
/// the slabs, crossings and pieces the triangulator builds grow with the outline squared.
fn subtract_triangulation_work(n: usize) -> usize {
    n.saturating_mul(n).saturating_mul(16)
}

/// `tris` with `region` cut out of each triangle, exactly: the parts inside the region go,
/// including its even-odd holes, while the parts outside it stay. Triangles wholly clear of the
/// region are kept whole. Every scan, copy, triangulation and append is charged to `budget`
/// before it runs; `None` once the budget or the output cap is spent, so the caller refuses the
/// whole composition rather than using a partial cut.
fn subtract_region(tris: &[Vec2], region: &clip::PolyClip, budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
    // The region's bounds scan runs once, before any piece is tested against it.
    if !budget.spend(region.polygon().len()) {
        return None;
    }
    let rb = Bounds2::from_points(region.polygon().iter().copied());
    let mut out = Vec::new();
    for t in tris.as_chunks::<3>().0 {
        if !budget.spend(3) {
            return None;
        }
        let tb = Bounds2::from_points(t.iter().copied());
        if tb.is_empty() || !tb.intersects(&rb) {
            if !budget.keep(out.len().saturating_add(3), 3) {
                return None;
            }
            out.extend_from_slice(t);
            continue;
        }
        // XOR of the triangle and the region: the region's part is clipped away by keeping only
        // the triangles whose middle is inside the triangle. Both loops' edges cut the slabs, so
        // a kept piece never straddles the triangle's own edge. The two loops are copied into the
        // triangulator before its list is built, so their vertices are charged first.
        if !budget.spend(t.len().saturating_add(region.polygon().len())) {
            return None;
        }
        let xor = crate::fill::triangulate_evenodd_bounded(&[t.to_vec(), region.polygon().to_vec()], budget)?;
        for piece in xor.as_chunks::<3>().0 {
            if !budget.spend(1) {
                return None;
            }
            let [a, b, c] = piece;
            if (*b - *a).cross(*c - *a).abs() > 0.0 && cadcraft_geom::point_in_polygon(t, *a / 3.0 + *b / 3.0 + *c / 3.0) {
                if !budget.keep(out.len().saturating_add(3), 3) {
                    return None;
                }
                out.extend_from_slice(piece);
            }
        }
    }
    Some(out)
}

/// The most work one window polygon's enclosure proof may spend across the values it proves: each
/// value's corner point tests and boundary scans, charged before they run. A window too dense, or
/// too many values for the remaining work, refuses rather than guessing.
const ENCLOSURE_WORK: usize = 1 << 20;

/// A window polygon prepared once for the enclosure proofs of one reference's values and text. It
/// borrows the closed boundary instead of copying its edges per value, and it carries the work all
/// those proofs share — a fresh budget per value would let a long value list each spend the whole
/// allowance. Nothing is allocated before the work is charged, and a proof whose remaining work
/// cannot cover it refuses the enclosure (false) instead of answering from a partial one.
pub struct WindowProof<'p> {
    poly: &'p [Vec2],
    budget: WorkBudget,
}

impl<'p> WindowProof<'p> {
    /// A proof over `poly` with the whole [`ENCLOSURE_WORK`] allowance. `None` for a polygon with
    /// fewer than three points: it encloses nothing.
    pub fn new(poly: &'p [Vec2]) -> Option<Self> {
        Self::with_work(poly, ENCLOSURE_WORK)
    }

    /// A proof that may spend at most `work` units over every value it is asked about. The window
    /// edges are borrowed, so preparing the proof copies none of them.
    pub fn with_work(poly: &'p [Vec2], work: usize) -> Option<Self> {
        (poly.len() >= 3).then(|| WindowProof { poly, budget: WorkBudget::new(work, MAX_CLIP_TRIANGLES.saturating_mul(3)) })
    }

    /// The work this proof has spent over the values it proved.
    #[cfg(test)]
    fn spent(&self) -> usize {
        self.budget.spent()
    }

    /// Whether the whole drawn part of `value` lies inside the window. Its own box is tried first,
    /// which proves a box the window holds whole without composing anything; only a box a clip cuts
    /// does the composed region get tested, and one that cannot be composed within the value's
    /// charge (or that would pass [`MAX_CLIP_TRIANGLES`]) is refused rather than answered from a
    /// partial region.
    pub fn encloses(&mut self, value: &TextBox) -> bool {
        let boxed = value.boxed.corners();
        match convex_inside(&boxed, self.poly, &mut self.budget) {
            Some(true) => return true,
            // A box the window does not hold whole is still inside it when every part a clip keeps
            // is. Only then is the composed region needed.
            Some(false) => {}
            None => return false,
        }
        if value.clips.is_empty() {
            return false;
        }
        let Some(tris) = value.visible_triangles() else { return false };
        tris.as_chunks::<3>().0.iter().all(|tri| convex_inside(tri, self.poly, &mut self.budget) == Some(true))
    }
}

/// Whether the closed convex outline `pts` lies inside `poly`, spending `budget` before each point
/// test and each boundary scan: every corner must be inside and no outline edge may cross the
/// boundary, which a concave window needs because its corners alone do not prove the outline
/// between them stays in. `None` once the work is spent, so a caller refuses the enclosure instead
/// of answering from a partial proof.
fn convex_inside(pts: &[Vec2], poly: &[Vec2], budget: &mut WorkBudget) -> Option<bool> {
    if pts.len() < 3 {
        return Some(false);
    }
    let n = poly.len();
    let edges = poly.iter().zip(poly.iter().cycle().skip(1)).take(n);
    let mut contains = |point: Vec2| {
        budget
            .spend(n.saturating_mul(2))
            .then(|| cadcraft_geom::point_in_polygon(poly, point) || edges.clone().any(|(a, b)| cadcraft_geom::Line::new(*a, *b).dist(point) <= 1e-9))
    };
    for &point in pts {
        if !contains(point)? {
            return Some(false);
        }
    }
    for (&a, &b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
        if !window_edge_inside(a, b, edges.clone(), poly, budget)? {
            return Some(false);
        }
    }
    Some(true)
}

fn window_edge_inside<'a>(
    a: Vec2,
    b: Vec2,
    edges: impl Iterator<Item = (&'a Vec2, &'a Vec2)> + Clone,
    poly: &[Vec2],
    budget: &mut WorkBudget,
) -> Option<bool> {
    let mut cuts = vec![0.0, 1.0];
    if !budget.spend(poly.len()) {
        return None;
    }
    for (p, q) in edges.clone() {
        if let Some(t) = window_crossing_parameter(a, b, *p, *q)? {
            if !budget.keep(cuts.len().saturating_add(1), 1) {
                return None;
            }
            cuts.push(t);
        }
    }
    let sorting = cuts.len().saturating_mul((usize::BITS - cuts.len().leading_zeros()) as usize);
    if !budget.spend(sorting) {
        return None;
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    for (lo, hi) in cuts.iter().zip(cuts.iter().skip(1)) {
        if !budget.spend(poly.len().saturating_mul(2)) {
            return None;
        }
        let p = a.lerp(b, (lo + hi) * 0.5);
        if !cadcraft_geom::point_in_polygon(poly, p) && !edges.clone().any(|(a, b)| cadcraft_geom::Line::new(*a, *b).dist(p) <= 1e-9) {
            return Some(false);
        }
    }
    Some(true)
}

/// Where a window side crosses the candidate edge. Use signed distances so a shallow crossing
/// still produces a cut. An outer `None` means the coordinates could not resolve the crossing.
fn window_crossing_parameter(a: Vec2, b: Vec2, p: Vec2, q: Vec2) -> Option<Option<f64>> {
    let d = b - a;
    let sp = d.cross(p - a);
    let sq = d.cross(q - a);
    if !sp.is_finite() || !sq.is_finite() {
        return None;
    }
    if sp == sq || (sp != 0.0 && sq != 0.0 && sp.is_sign_positive() == sq.is_sign_positive()) {
        return Some(None);
    }
    let scale = sp.abs().max(sq.abs());
    let u = (sp / scale) / (sp / scale - sq / scale);
    let v = p.lerp(q, u) - a;
    let t = if d.x.abs() >= d.y.abs() { v.x / d.x } else { v.y / d.y };
    t.is_finite().then_some((t > 0.0 && t < 1.0).then_some(t))
}

/// The part of `a` inside `b`.
fn box_intersection(a: &Bounds2, b: &Bounds2) -> Bounds2 {
    // `Bounds2::new` sorts the corners and would turn a disjoint intersection into a real box.
    Bounds2 { min: a.min.max(b.min), max: a.max.min(b.max) }
}

/// The text boxes the attributes of block container `e` draw, in the drawing's coordinates: its
/// value text as a drafter sees it, for hit testing. This is the renderer's own walk: the
/// container's values, then every nested reference's values through their row/column copies,
/// wherever the build would draw them. A box is the placed rectangle of the attribute's text
/// (its multiline text when it has one), so a click hits it where plain text is hit: anywhere
/// inside that box — limited to the parts every reference's clip keeps ([`TextBox`]).
///
/// `anno` is the view's annotation context ([`cadcraft_doc::AnnoView`]): a top-level annotative
/// reference draws at that scale, and so do its attributes and contents, exactly as
/// `entity_parts`/`anno_scaled` scale them before the build draws them. The visibility is
/// [`attributes`]'s ([`attribute_shown`]), so a box exists for exactly the values a drafter sees,
/// on the effective layers and at the definition properties the build resolves. `e` is a block
/// content container drawn at the top level (in the drawing's own stores, not inside another
/// block, whose coordinates a parent transform would change); anything else, a missing block or a
/// hidden reference has none. [`MAX_ATTRIBUTE_BOXES`], [`MAX_ATTRIBUTE_VISITS`] and
/// [`MAX_ATTRIBUTE_WORK`] bound the work, and the work is charged before it is done.
///
/// A container is a block reference ([`EntityKind::Insert`]), a multileader's block content
/// ([`crate::draw::draw_mleader`]) or a dimension's `*D` block
/// ([`crate::draw::draw_dimension`]): each draws block content the same [`BlockContent`] describes,
/// so its values are hit where a drafter sees them too.
pub fn drawn_attribute_boxes(d: &Drawing, e: &Entity, anno: cadcraft_doc::AnnoView, frozen: &[String]) -> Vec<TextBox> {
    drawn_attribute_boxes_scan(d, e, anno, frozen).boxes
}

/// The text boxes one scan collected and whether that set is the whole one. A caller that must
/// prove a whole reference sits inside a window needs the flag: a walk a limit stopped early
/// cannot prove it, and its partial list must not stand in for the complete set.
pub struct AttributeBoxScan {
    pub boxes: Vec<TextBox>,
    pub complete: bool,
    /// The bytes the scan charged: what a caller that keeps the boxes (the spatial index's
    /// displayed envelopes) adds to its own work budget.
    pub work: usize,
}

/// [`drawn_attribute_boxes`] with the completeness of its scan.
pub fn drawn_attribute_boxes_scan(d: &Drawing, e: &Entity, anno: cadcraft_doc::AnnoView, frozen: &[String]) -> AttributeBoxScan {
    scan_text_boxes(d, e, anno, frozen, false, &super::loops::BlockLoops::new(), MAX_ATTRIBUTE_WORK)
}

/// Every displayed text region of `e`, with the completeness of the scan: its attribute values and
/// the plain text its block content draws. Whole-reference enclosure needs both once the
/// reference's own bounds are withdrawn: a window polygon that excludes a displayed label cannot
/// prove the reference inside it, and a label is not an attribute value.
pub fn drawn_content_boxes_scan(d: &Drawing, e: &Entity, anno: cadcraft_doc::AnnoView, frozen: &[String]) -> AttributeBoxScan {
    scan_text_boxes(d, e, anno, frozen, true, &super::loops::BlockLoops::new(), MAX_ATTRIBUTE_WORK)
}

/// [`drawn_content_boxes_scan`] sharing the block-graph loops `loops` already holds, so a caller
/// measuring several containers searches the graph at most once.
pub fn drawn_content_boxes_scan_with(
    d: &Drawing,
    e: &Entity,
    anno: cadcraft_doc::AnnoView,
    frozen: &[String],
    loops: &super::loops::BlockLoops,
) -> AttributeBoxScan {
    scan_text_boxes(d, e, anno, frozen, true, loops, MAX_ATTRIBUTE_WORK)
}

/// [`drawn_content_boxes_scan_with`] drawing on at most `work` units of a caller's view-wide
/// allowance: the annotation copy, every value it places, the style lookups and the clip regions
/// are charged **before** they run and stop at that share. The result's own `work` reports what it
/// charged, so the caller pays it once from the same counter. A caller that has no larger limit
/// keeps using [`drawn_content_boxes_scan_with`] and its per-scan cap.
pub fn drawn_content_boxes_scan_within(
    d: &Drawing,
    e: &Entity,
    anno: cadcraft_doc::AnnoView,
    frozen: &[String],
    loops: &super::loops::BlockLoops,
    work: usize,
) -> AttributeBoxScan {
    scan_text_boxes(d, e, anno, frozen, true, loops, work)
}

/// The scan both entry points share: attribute values alone, or with the plain text the block
/// content draws. One walk, so the two sets cannot disagree about the container, its transform,
/// its copies, its clips or its visibility.
fn scan_text_boxes(
    d: &Drawing,
    e: &Entity,
    anno: cadcraft_doc::AnnoView,
    frozen: &[String],
    with_text: bool,
    loops: &super::loops::BlockLoops,
    limit: usize,
) -> AttributeBoxScan {
    let mut work = AttributeWork::with_limit(limit);
    if BlockContent::of(&e.kind).is_none() && saved_graphics(e).is_empty() {
        return AttributeBoxScan { boxes: Vec::new(), complete: true, work: 0 };
    }
    if d.is_hidden_object(e.handle) || !layer_shown(d, frozen, None, &e.common.layer, e.common.visible, false) {
        return AttributeBoxScan { boxes: Vec::new(), complete: true, work: 0 };
    }
    // The annotation copy's own bytes, charged before it is made: a value list of any size must
    // not be cloned just because a pick looked at the reference.
    if !work.charge(cadcraft_doc::anno_work(e)) {
        return AttributeBoxScan { boxes: Vec::new(), complete: false, work: work.bytes };
    }
    let scaled;
    let e = match d.anno_draw_for(e, anno) {
        cadcraft_doc::AnnoDraw::Hidden => return AttributeBoxScan { boxes: Vec::new(), complete: true, work: work.bytes },
        cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
            let mut s = d.anno_placed(e, factor, by);
            s.common.anno_scales.clear();
            scaled = s;
            &scaled
        }
        cadcraft_doc::AnnoDraw::Plain => e,
    };
    if BlockContent::of(&e.kind).is_none() && saved_graphics(e).is_empty() {
        return AttributeBoxScan { boxes: Vec::new(), complete: work.complete, work: work.bytes };
    }
    let geo = GeoCtx { d, xf: Mat3::IDENTITY, block_layer: None, frozen, block: None, loops };
    let mut out = Vec::new();
    collect_content_boxes(&geo, e, 0, &[], with_text, &mut work, &mut out);
    AttributeBoxScan { boxes: out, complete: work.complete, work: work.bytes }
}

/// What the value walk needs of the reference chain it stands in: the drawing, the transform the
/// reference's contents are placed through, the layer a layer-0 object inherits and the viewport's
/// frozen layers. It borrows all four, so a pick that only needs placement and visibility never
/// clones a drawing-owned layer or linetype string — those belong to the drawing, not to the entity
/// the caller charged for.
struct GeoCtx<'a> {
    d: &'a Drawing,
    xf: Mat3,
    block_layer: Option<&'a str>,
    frozen: &'a [String],
    /// The block whose contents this context draws (`None` at the top level), as the build's
    /// geometry context knows it: a dimension whose own block leads back to it is drawn from its
    /// definition points instead (see [`super::loops`]).
    block: Option<&'a cadcraft_doc::Block>,
    /// The block graph's loops, found once for the scan when a search near a dimension's block does
    /// not settle whether it leads back.
    loops: &'a super::loops::BlockLoops,
}

/// How one container draws its block definition's row/column copies: the build's array, clamped
/// to [`MAX_BLOCK_COPIES`] as [`insert`] clamps it. A dimension has the one placement the renderer
/// gives its block.
#[derive(Clone, Copy)]
pub struct BlockCopies {
    pub cols: u32,
    pub rows: u32,
    pub rotation: f64,
    pub col_spacing: f64,
    pub row_spacing: f64,
}

/// The most rows or columns one reference can make, as [`insert`] clamps both: a larger array
/// draws only this many copies, so every walker of the build follows the same count.
pub const MAX_BLOCK_COPIES: u32 = 10_000;

/// A block definition's content as the renderer draws it: a block reference ([`insert`]), a
/// multileader's block content ([`crate::draw::draw_mleader`]) or a dimension's `*D` block
/// ([`crate::draw::draw_dimension`]). Borrows the entity's own container, so the image walk and the
/// value walk cannot disagree about which containers draw block content or where it is placed.
///
/// A dimension is not an INSERT: the build translates its block by the dimension's insertion point
/// (DXF group 12) and does not subtract the block's base. Its content draws once, unclipped and
/// without the reference's own attribute values.
#[derive(Clone, Copy)]
pub enum BlockContent<'a> {
    /// A reference [`insert`] draws: row/column copies, a base-relative transform, XCLIP and
    /// attribute values.
    Reference(&'a cadcraft_doc::Insert),
    /// A dimension's `*D` block [`crate::draw::draw_dimension`] draws.
    Dimension(&'a cadcraft_doc::Dimension),
}

impl<'a> BlockContent<'a> {
    /// The container `kind` draws block content through, or `None` for an object without block
    /// content. An empty block name names no definition, so it is not a container.
    pub fn of(kind: &'a EntityKind) -> Option<Self> {
        match kind {
            EntityKind::Insert(i) => (!i.block.is_empty()).then_some(Self::Reference(i)),
            EntityKind::MLeader(m) => m.block.as_ref().filter(|i| !i.block.is_empty()).map(Self::Reference),
            EntityKind::Dimension(dm) => dm.block.as_ref().filter(|name| !name.is_empty()).map(|_| Self::Dimension(dm)),
            _ => None,
        }
    }

    /// The definition the content comes from.
    pub fn block(&self) -> &'a str {
        match self {
            Self::Reference(i) => &i.block,
            Self::Dimension(dm) => dm.block.as_deref().unwrap_or(""),
        }
    }

    /// The transform the definition's contents are placed through, given its base point: the
    /// reference's own group 10/41/50/51 transform, or a dimension's group 12 translation (the
    /// base is ignored — `draw_dimension` does not subtract it).
    pub fn placement(&self, base: Vec2) -> Mat3 {
        match self {
            Self::Reference(i) => i.transform(base),
            Self::Dimension(dm) => Mat3::translate(dm.insertion_point.xy()),
        }
    }

    /// The row/column copies the build draws of the definition.
    pub fn copies(&self) -> BlockCopies {
        match self {
            Self::Reference(i) => BlockCopies {
                cols: i.cols.clamp(1, MAX_BLOCK_COPIES),
                rows: i.rows.clamp(1, MAX_BLOCK_COPIES),
                rotation: i.rotation,
                col_spacing: i.col_spacing,
                row_spacing: i.row_spacing,
            },
            // `draw_dimension` draws the block's entities once, in store order.
            Self::Dimension(_) => BlockCopies { cols: 1, rows: 1, rotation: 0.0, col_spacing: 0.0, row_spacing: 0.0 },
        }
    }

    /// The XCLIP boundary that cuts each copy, if the container has one.
    pub fn clip(&self) -> Option<&'a cadcraft_doc::ClipBoundary> {
        match self {
            Self::Reference(i) => i.clip.as_ref(),
            Self::Dimension(_) => None,
        }
    }

    /// The container's own attribute values, which [`insert`] draws after its copies.
    pub fn attribs(&self) -> &'a [cadcraft_doc::Attrib] {
        match self {
            Self::Reference(i) => &i.attribs,
            Self::Dimension(_) => &[],
        }
    }
}

/// Whether the block `blk` of a dimension inside the block `geo.block` is drawn as the build draws
/// it: not when `blk` leads back to the block that holds the dimension, because `draw_dimension`
/// then draws the dimension from its definition points. `None` when the work budget refuses a
/// whole-graph loop search before it runs, which stops the scan rather than reporting a partial set.
fn dimension_block_drawn(geo: &GeoCtx<'_>, blk: &cadcraft_doc::Block, work: &mut AttributeWork) -> Option<bool> {
    let Some(outer) = geo.block else { return Some(true) };
    if std::ptr::eq(outer, blk) {
        return Some(false);
    }
    if geo.loops.initialised() {
        return Some(!geo.loops.leads_back(geo.d, outer, blk));
    }
    match super::loops::BlockLoops::nearby(geo.d, outer, blk) {
        Some(back) => Some(!back),
        None => {
            // The estimate is measured once for the cache and remembered with its refusal, so a
            // scan that cannot afford the search does not count the graph again.
            let estimate = geo.loops.whole_graph_estimate(geo.d)?;
            if !work.work(estimate, MAX_ATTRIBUTE_VISITS) {
                return None;
            }
            Some(!geo.loops.leads_back(geo.d, outer, blk))
        }
    }
}

/// Collect the text boxes the build draws for container `e`, whose parent's geometry context is
/// `geo`: the container's own values once ([`attributes`] draws them after, not inside, its
/// row/column copies), cut by its own XCLIP, and then what each copy's block content holds —
/// nested references' values, and with `with_text` the plain text it draws — cut by the ancestor
/// clips too. `gates` are those clips, in drawing coordinates. Mirrors [`insert`]'s copies and
/// [`crate::draw::draw_dimension`]'s single placement, their definition skip, effective-layer
/// visibility and the block-depth limit; `depth` is the container's depth in the build.
fn collect_content_boxes<'a>(
    geo: &GeoCtx<'a>,
    e: &'a Entity,
    depth: usize,
    gates: &[Gate],
    with_text: bool,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) {
    // A kept record draws its saved graphics like block contents (`render::blocks::proxy`): no
    // extra placement, layer 0 and ByBlock from the record, one more depth level. Their text is
    // displayed content of the container just as a block's is.
    if matches!(e.kind, EntityKind::Unknown(_)) {
        collect_saved_content_boxes(geo, e, depth, gates, with_text, work, out);
        return;
    }
    collect_container_content_boxes(geo, e, depth, gates, with_text, work, out);
}

/// [`collect_content_boxes`] for a block container (an INSERT, a multileader's block content or a
/// dimension's `*D` block).
fn collect_container_content_boxes<'a>(
    geo: &GeoCtx<'a>,
    e: &'a Entity,
    depth: usize,
    gates: &[Gate],
    with_text: bool,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) {
    let Some(content) = BlockContent::of(&e.kind) else { return };
    // A multileader draws its own text as well as its block content, and that text is in its
    // parent's coordinates, unclipped by the reference's own boundary — as `draw_mleader` draws it,
    // even when the depth limit stops its block content.
    if with_text && matches!(&e.kind, EntityKind::MLeader(m) if m.text.is_some()) && !text_box(geo, e, gates, work, out) {
        work.stopped();
        return;
    }
    if depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        // draw_dimension falls back to generated geometry at the depth limit, even when its
        // stored block exists. Its label still belongs to a complete displayed-content proof.
        if with_text && matches!(content, BlockContent::Dimension(_)) && !text_box(geo, e, gates, work, out) {
            work.stopped();
        }
        return;
    }
    let blk = geo.d.block(content.block());
    // A dimension whose own block leads back to the block that holds it is drawn from its
    // definition points, as one whose block is missing is (`draw_dimension`): its stored block
    // contributes nothing, and only the generated label below belongs to it.
    let blk = match (blk, matches!(content, BlockContent::Dimension(_))) {
        (Some(b), true) => match dimension_block_drawn(geo, b, work) {
            Some(true) => Some(b),
            Some(false) => None,
            None => {
                work.stopped();
                return;
            }
        },
        (b, _) => b,
    };
    // The container's own values: drawn in its parent's coordinates, once, and cut by this
    // reference's XCLIP alone (which [`insert`] builds without a copy's row/column offset).
    if !content.attribs().is_empty() {
        let Some(defs) = attribute_defs_charged(geo.d, content.block(), content.attribs(), work) else { return };
        // INSERT still draws saved values without a definition, but its own clip is absent then.
        let Some(clip) = blk.map_or(Some(None), |blk| attribute_clip(content.clip(), &geo.xf.then_before(content.placement(blk.base.xy())), work))
        else {
            return;
        };
        let mut clips = gates.to_vec();
        if let Some(clip) = clip {
            clips.push(clip);
        }
        for a in content.attribs() {
            if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
                work.stopped();
                return;
            }
            // Every payload this value's box copies or measures is charged before the copy: its
            // tag, text, style and multiline data, including the literal its multiline text is
            // built from.
            if !work.charge(attrib_work(a)) {
                work.stopped();
                return;
            }
            let def = defs.get(&a.tag.to_ascii_lowercase()).copied();
            // The definition a value resolves against is charged per value: each value reads its
            // layer and visible flag, so an oversized definition is not consulted for a title
            // block's values for free (the resource regression requires the count).
            if !work.charge(def.map_or(0, cadcraft_doc::anno_work)) {
                work.stopped();
                return;
            }
            if !attribute_value_shown(geo.d, geo.block_layer, geo.frozen, e, a, def, false) {
                continue;
            }
            // The drawing-owned style the value draws with is cloned and resolved by the placement
            // below. Its strings are not the value's, so [`attrib_work`] cannot stand for them:
            // charge them before [`attrib_rect`] copies and resolves the style.
            if !work.charge_style(geo.d, value_style(a)) {
                work.stopped();
                return;
            }
            let Some(corners) = attrib_rect(geo.d, a) else { continue };
            // The text is drawn through the parent's transform, not the reference's own: its
            // stored position is already in the parent's coordinates. The placed rectangle is
            // transformed whole and reduced once, so a parent and value rotation cannot make the
            // first reduction's looser box the target.
            let boxed = Bounds2::from_points(corners.map(|p| geo.xf.apply(p)));
            if boxed.is_empty() {
                continue;
            }
            // The area tests compose these clips; that work is charged before the box is reported,
            // so one probe never spends more than the call's budget on composed regions.
            let clip_budget = clip_cost(&clips, &boxed);
            if !work.charge(clip_budget) {
                work.stopped();
                return;
            }
            out.push(TextBox::with_budget(boxed, clips.clone(), clip_budget));
        }
    }
    let Some(blk) = blk else {
        // A dimension without its `*D` definition, or whose block leads back to the block that
        // holds it, still draws its generated label. Other containers have no block content, but
        // their saved values above can remain visible.
        if with_text && matches!(content, BlockContent::Dimension(_)) && !text_box(geo, e, gates, work, out) {
            work.stopped();
        }
        return;
    };
    // The block's contents, once per row/column copy, as the build draws them: the container's
    // placement and spacing put each copy, and its XCLIP cuts that copy. The container's own layer
    // is the one its layer-0 contents inherit.
    let copies = content.copies();
    let placement = content.placement(blk.base.xy());
    let base_layer = inherited_layer(geo.block_layer, e);
    // The reference whose constant attribute definitions draw with the block's geometry (an
    // INSERT only: a dimension draws no values). The reference's values by tag are gathered once
    // for all definitions and copies, as `insert` gathers them.
    let constant_reference = match content {
        BlockContent::Reference(ins) => Some(ins),
        BlockContent::Dimension(_) => None,
    };
    let mut carried = None;
    'copies: for r in 0..copies.rows {
        for c in 0..copies.cols {
            if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
                work.stopped();
                break 'copies;
            }
            let off = Vec2::new(copies.col_spacing * f64::from(c), copies.row_spacing * f64::from(r)).rotate(copies.rotation);
            let m = Mat3::translate(off).then_before(placement);
            // The copy's context borrows the drawing's own data: the build would resolve a colour,
            // weight and linetype for it, but this walk only needs where it places the copy and
            // the layer its layer-0 contents inherit — nothing is copied for them.
            let sub = GeoCtx { d: geo.d, xf: geo.xf.then_before(m), block_layer: base_layer, frozen: geo.frozen, block: Some(blk), loops: geo.loops };
            let Some(cell_clip) = attribute_clip(content.clip(), &sub.xf, work) else {
                work.stopped();
                break 'copies;
            };
            let mut inner = gates.to_vec();
            if let Some(clip) = cell_clip {
                inner.push(clip);
            }
            for be in blk.entities.iter() {
                if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
                    work.stopped();
                    break 'copies;
                }
                // The object must be drawn: its own visible flag, HIDEOBJECTS and its effective
                // layer's on/thawed state decide that, resolved from borrowed properties (the
                // build would copy a layer's linetype and its pattern, which this check must not).
                if geo.d.is_hidden_object(be.handle) {
                    continue;
                }
                if !layer_shown(geo.d, geo.frozen, sub.block_layer, &be.common.layer, be.common.visible, false) {
                    continue;
                }
                if !saved_graphics(be).is_empty() {
                    if !saved_content_box(&sub, be, depth + 1, &inner, with_text, work, out) {
                        break 'copies;
                    }
                    continue;
                }
                if BlockContent::of(&be.kind).is_none() {
                    // Plain text is drawn by the build but holds no values. A whole-content scan
                    // reports its box too: once the reference's own bounds are withdrawn, a window
                    // that excludes a drawn label must not prove the reference inside it. A
                    // constant attribute definition draws its own value the same way.
                    if with_text && plain_entity_box(BoxContexts { geo, sub: &sub }, be, &inner, constant_reference, &mut carried, work, out).is_err()
                    {
                        work.stopped();
                        break 'copies;
                    }
                    continue;
                }
                // The nested reference's own payload — its value text, styles, multiline parts and
                // clip — is what its boxes copy or shape. Charge it before the recursion, as the
                // top-level copy is charged, so an oversized nested reference is refused whole.
                if !work.charge(cadcraft_doc::anno_work(be)) {
                    work.stopped();
                    continue;
                }
                collect_content_boxes(&sub, be, depth + 1, &inner, with_text, work, out);
            }
        }
    }
}

/// Collect the text boxes the saved graphics of the kept record `e` draw, as [`proxy`] draws them:
/// at the record's own placement, on the record's effective layer, one depth level down. A graphic
/// that is a plain text object contributes its box; a container (or nested saved graphics) is
/// walked by [`collect_content_boxes`] under the same rules. The work is charged before each box
/// is measured or copied, and a spent budget stops the whole scan.
fn collect_saved_content_boxes<'a>(
    geo: &GeoCtx<'a>,
    e: &'a Entity,
    depth: usize,
    gates: &[Gate],
    with_text: bool,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) {
    let EntityKind::Unknown(u) = &e.kind else { return };
    if depth >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return;
    }
    let base_layer = inherited_layer(geo.block_layer, e);
    let sub = GeoCtx { d: geo.d, xf: geo.xf, block_layer: base_layer, frozen: geo.frozen, block: geo.block, loops: geo.loops };
    let mut carried = None;
    for g in &u.graphics {
        if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
            work.stopped();
            return;
        }
        if geo.d.is_hidden_object(g.handle) {
            continue;
        }
        if !layer_shown(geo.d, geo.frozen, base_layer, &g.common.layer, g.common.visible, false) {
            continue;
        }
        if saved_graphics(g).is_empty() && BlockContent::of(&g.kind).is_none() {
            if with_text && plain_entity_box(BoxContexts { geo, sub: &sub }, g, gates, None, &mut carried, work, out).is_err() {
                work.stopped();
                return;
            }
            continue;
        }
        if !work.charge(cadcraft_doc::anno_work(g)) {
            work.stopped();
            return;
        }
        collect_content_boxes(&sub, g, depth + 1, gates, with_text, work, out);
    }
}

/// Charge a nested kept record's own payload and walk the boxes its saved graphics draw. False when
/// the work budget is spent (the caller stops the whole scan).
fn saved_content_box<'a>(
    geo: &GeoCtx<'a>,
    e: &'a Entity,
    depth: usize,
    gates: &[Gate],
    with_text: bool,
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) -> bool {
    if !work.charge(cadcraft_doc::anno_work(e)) {
        work.stopped();
        return false;
    }
    collect_content_boxes(geo, e, depth, gates, with_text, work, out);
    true
}

/// Add the box the label `be` draws inside a block, at the block's placement: its placed region,
/// cut by the clips in force, with the copy's own text and style bytes and the layout it takes
/// charged before the box is measured. `be` is on a visible effective layer (the caller checked).
/// A plain TEXT or MTEXT, a multileader's own text, and the label a dimension generates when no
/// stored `*D` block draws it are all reported here; a table's cell labels and a feature control
/// frame's symbols and runs have their own walks below. An object with no such label, or one whose
/// value draws no glyph, adds nothing. False when the work budget is spent: the whole scan then
/// stops instead of reporting a partial set.
fn text_box(geo: &GeoCtx<'_>, be: &Entity, gates: &[Gate], work: &mut AttributeWork, out: &mut Vec<TextBox>) -> bool {
    if let EntityKind::Table(t) = &be.kind {
        return table_text_boxes(geo, be, t, gates, work, out);
    }
    // The hit build draws a frame without its text (`text: false`), so its symbols and runs are
    // drawn content the polygon proof would otherwise have no region for.
    if let EntityKind::Tolerance(t) = &be.kind {
        return tolerance_text_boxes(geo, t, gates, work, out);
    }
    let payload = match &be.kind {
        EntityKind::Text(t) => t.value.len().saturating_add(t.style.len()).saturating_add(shape_work(&t.value)).saturating_add(96),
        EntityKind::MText(t) => mtext_work(t),
        EntityKind::MLeader(m) => match &m.text {
            Some(t) => mtext_work(t),
            None => return true,
        },
        // This leaf is not necessarily a container, so its nested override JSON has not been
        // charged by the recursive-container path. Measure it before style coercion can clone it.
        EntityKind::Dimension(_) => cadcraft_doc::anno_work(be).saturating_add(512),
        _ => return true,
    };
    if !work.charge(payload) {
        return false;
    }
    // The drawing-owned style this label draws with is cloned and resolved by the placement below
    // (`text_rect`/`mtext_rect`, and the dimension style's own text style for a generated label).
    // Charge its strings before them: the label names the style, the drawing owns its payload.
    let style = match &be.kind {
        EntityKind::Text(t) => Some(t.style.as_str()),
        EntityKind::MText(t) => Some(t.style.as_str()),
        EntityKind::MLeader(m) => m.text.as_ref().map(|t| t.style.as_str()),
        EntityKind::Dimension(dm) => return dimension_text_box(geo, dm, payload, gates, work, out),
        _ => None,
    };
    if let Some(s) = style
        && !work.charge_style(geo.d, s)
    {
        return false;
    }
    let Some(corners) = drawn_label(geo.d, be) else { return true };
    push_label_box(geo, corners, gates, work, out)
}

/// Every cell label the table actually draws, including overflow and broken-table repeats. The
/// table's shared layout supplies attachment, overrides and style semantics; only ancestor clips
/// cut the resulting regions. All copies, layout buffers, shaping and output consume this scan's
/// existing allowance before running. A stopped table cannot certify complete content.
fn table_text_boxes(
    geo: &GeoCtx<'_>,
    be: &Entity,
    table: &cadcraft_doc::Table,
    gates: &[Gate],
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) -> bool {
    let payload = cadcraft_doc::anno_work(be);
    if !work.charge(payload) {
        return false;
    }
    let mut table_paid = work.style_tables.table;
    let geometry = super::table::bounded_geometry(geo.d, table, payload, &mut table_paid, |n| work.charge(n));
    work.style_tables.table = table_paid;
    let Some(geometry) = geometry else { return false };
    for tx in &geometry.texts {
        if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
            return false;
        }
        let mut text_paid = work.style_tables.text;
        let styled = super::table::charge_text_style(geo.d, &tx.style, &mut text_paid, |n| work.charge(n));
        work.style_tables.text = text_paid;
        if !work.charge(tx.text.len().saturating_add(tx.style.len()).saturating_add(shape_work(&tx.text)).saturating_add(96)) || !styled {
            return false;
        }
        let layout = super::table::layout_table_text(geo.d, tx);
        // Whitespace and MTEXT formatting alone can have layout bounds but draw no ink. The
        // renderer emits no target for them, so they cannot restore a filled image-interior hit.
        let drawn = layout.pieces.iter().any(|piece| {
            piece.shaped.strokes.iter().any(|path| !path.is_empty()) || piece.shaped.glyphs.iter().flatten().any(|path| !path.is_empty())
        });
        // Cell labels use the same shaped ink the table renderer emits. Nominal layout metrics
        // alone can omit oblique strokes and let a whole-window proof exclude visible content.
        let bounds = layout.bounds.union(&Bounds2::from_points(layout.strokes.iter().flatten().copied()));
        if drawn && !bounds.is_empty() && !push_label_box(geo, bounds.corners(), gates, work, out) {
            return false;
        }
    }
    true
}

/// Every region a feature control frame draws in its text colour — its symbols and its text runs —
/// as the frame renderer lays them out, cut by the clips in force. The hit build draws a frame
/// without its text (`text: false`), so without these boxes a whole-window proof could enclose the
/// frame while excluding the frame's real ink: an oblique run or a symbol can draw past the frame's
/// own bounds. An empty frame, or a run or symbol that draws nothing, supplies no region. The
/// frame's string, its drawing-owned styles, the layout it measures, every symbol and every shaped
/// run are charged before they run; a refused charge certifies no partial set.
fn tolerance_text_boxes(geo: &GeoCtx<'_>, t: &cadcraft_doc::Tolerance, gates: &[Gate], work: &mut AttributeWork, out: &mut Vec<TextBox>) -> bool {
    // The frame's own bytes: the string it parses run by run and the style name it draws with,
    // refused before an estimator walks the string.
    let payload = t.text.len().saturating_add(t.style.len()).saturating_add(shape_work(&t.text)).saturating_add(96);
    if !work.charge(payload) {
        return false;
    }
    let mut dim_paid = work.style_tables.dim;
    let mut text_paid = work.style_tables.text;
    let boxes = super::tolerance::ink_boxes(geo.d, t, &mut dim_paid, &mut text_paid, |n| work.charge(n));
    work.style_tables.dim = dim_paid;
    work.style_tables.text = text_paid;
    let Some(boxes) = boxes else { return false };
    for corners in boxes {
        if out.len() >= MAX_ATTRIBUTE_BOXES || !work.visit() {
            return false;
        }
        // The box is charged before it is reported; [`push_label_box`] charges the clip it composes.
        if !work.charge(128) || !push_label_box(geo, corners, gates, work, out) {
            return false;
        }
    }
    true
}

/// Report the placed label `corners` marks, cut by the clips in force, with the work composing it
/// charged before the box is reported. False when the work budget is spent.
fn push_label_box(geo: &GeoCtx<'_>, corners: [Vec2; 4], gates: &[Gate], work: &mut AttributeWork, out: &mut Vec<TextBox>) -> bool {
    // The placed region is transformed whole and reduced once, so a parent and text rotation
    // cannot make a first, looser box the target.
    let boxed = Bounds2::from_points(corners.map(|p| geo.xf.apply(p)));
    if boxed.is_empty() {
        return true;
    }
    let clip_budget = clip_cost(gates, &boxed);
    if !work.charge(clip_budget) {
        return false;
    }
    out.push(TextBox::with_budget(boxed, gates.to_vec(), clip_budget));
    true
}

/// [`text_box`] for a dimension, whose generated label draws with its dimension style's text style
/// (`dim_draw::dim_text`) rather than with a style of its own: the drawing-owned style's strings are
/// charged before [`dimension_label`] resolves and lays the label out. The caller reaches this
/// only when the renderer generates the label instead of drawing the stored block.
fn dimension_text_box(
    geo: &GeoCtx<'_>,
    dm: &cadcraft_doc::Dimension,
    payload: usize,
    gates: &[Gate],
    work: &mut AttributeWork,
    out: &mut Vec<TextBox>,
) -> bool {
    let mut paid = work.style_tables.dim;
    let Some(text_style) = charge_dimension_style(geo.d, dm, payload, &mut paid, |n| work.charge(n)) else {
        return false;
    };
    work.style_tables.dim = paid;
    // The generated label's text style is taken from the scan just charged, not looked up again:
    // a second lookup by name could build the drawing's lazy name index before its bytes are
    // paid. [`AttributeWork::charge_style`] charges the whole text-style table before the layout
    // resolves the name. A style the overrides could name is already covered by
    // [`charge_dimension_style`]'s table pass when there are overrides.
    if dm.overrides.is_empty() && !work.charge_style(geo.d, text_style) {
        return false;
    }
    let Some(corners) = dimension_label(geo.d, dm) else { return true };
    push_label_box(geo, corners, gates, work, out)
}

/// Find the first matching dimension style by borrowing the table. The first lookup pays for
/// every name before a later name-index build. Stop on a refused charge, distinguished from a
/// completed lookup that found no style.
pub(crate) fn charged_dim_style<'a>(
    d: &'a Drawing,
    name: &str,
    table_paid: &mut bool,
    mut charge: impl FnMut(usize) -> bool,
) -> Option<Option<&'a cadcraft_doc::DimStyle>> {
    let mut found = None;
    for st in &d.dim_styles {
        if !charge(st.name.len().saturating_add(name.len()).saturating_add(1).saturating_mul(2)) {
            return None;
        }
        if found.is_none() && st.name.eq_ignore_ascii_case(name) {
            found = Some(st);
            if *table_paid {
                break;
            }
        }
    }
    *table_paid = true;
    Some(found)
}

/// The bytes a clone of a drawing-owned dimension style holds.
pub(crate) fn dim_style_payload(st: &cadcraft_doc::DimStyle) -> usize {
    [
        &st.name,
        &st.arrow_block,
        &st.text_style,
        &st.post,
        &st.arrow_block1,
        &st.arrow_block2,
        &st.decimal_separator,
        &st.alt_post,
        &st.leader_arrow_block,
        &st.dim_linetype,
        &st.ext_linetype1,
        &st.ext_linetype2,
    ]
    .iter()
    .fold(std::mem::size_of::<cadcraft_doc::DimStyle>(), |n, s| n.saturating_add(s.len()))
}

/// Pay for dimension styles, override coercion and generated layout. A name is returned only
/// after the checks complete under the caller's allowance.
pub(crate) fn charge_dimension_style<'a>(
    d: &'a Drawing,
    dm: &cadcraft_doc::Dimension,
    payload: usize,
    table_paid: &mut bool,
    mut charge: impl FnMut(usize) -> bool,
) -> Option<&'a str> {
    let base = charged_dim_style(d, &dm.style, table_paid, &mut charge)?;
    let text_style = base.map_or("Standard", |st| st.text_style.as_str());
    let own = base.map_or(512, dim_style_payload);
    // Each applied field can copy the evolving style; only the last spelling of each fixed
    // dimension field is applied. Include repeated coercion, generated text and shaping, not just
    // override string lengths. anno_work already bounded the override tree before this estimate.
    let rounds = dm.overrides.len().min(cadcraft_doc::DIMVARS.len().saturating_add(2)).saturating_add(1);
    if !charge(own.saturating_add(payload).saturating_mul(rounds.saturating_mul(32))) {
        return None;
    }
    if dm.overrides.is_empty() {
        // The generated label's own text style is charged by the caller before its lookup.
        return Some(text_style);
    }
    // An override can name a different style, including a number coerced to a name. Cover the
    // drawing's style payloads without performing that coercion or cloning a style here.
    if !charge(std::mem::size_of_val(d.text_styles.as_slice())) {
        return None;
    }
    for ts in &d.text_styles {
        let bytes = ts.name.len().saturating_add(ts.font.len()).saturating_add(ts.big_font.len());
        if !charge(bytes) {
            return None;
        }
    }
    Some(text_style)
}

/// The bytes one MTEXT label copies or lays out: its contents, its style, and the column heights
/// the layout copies, charged before [`text_entity::layout_mtext_entity`] shapes anything. The
/// bounded renderer shares this estimate with the attribute-box scan.
pub(crate) fn mtext_work(t: &cadcraft_doc::MText) -> usize {
    let columns = t.columns.as_ref().map_or(0, |c| c.heights.len().saturating_mul(8).saturating_add(32));
    let shape = shape_work(&t.contents);
    t.contents.len().saturating_add(t.style.len()).saturating_add(columns).saturating_add(shape).saturating_add(96)
}

/// The region the build draws `be`'s own label in, in the container's coordinates and in the
/// label's orientation: a plain TEXT/MTEXT at the rotation the build draws it at, or a
/// multileader's own text. `None` for an object with no such label, or one whose value draws no
/// glyph. A dimension's generated label is not here: it draws with its dimension style's text style
/// and [`dimension_text_box`] charges and measures it.
fn drawn_label(d: &Drawing, be: &Entity) -> Option<[Vec2; 4]> {
    let corners = match &be.kind {
        EntityKind::Text(t) => text_rect(d, t, &t.value, label_rotation(&be.common, t.rotation))?,
        EntityKind::MText(t) if cadcraft_doc::draws_glyphs(&t.contents) => mtext_rect(d, t, &t.contents, label_rotation(&be.common, t.rotation))?,
        EntityKind::MLeader(m) => {
            let t = m.text.as_ref().filter(|t| cadcraft_doc::draws_glyphs(&t.contents))?;
            mtext_rect(d, t, &t.contents, t.rotation)?
        }
        _ => return None,
    };
    corners.iter().all(|q| q.is_finite()).then_some(corners)
}

/// The rotation the build draws a text at: text that matches the layout's orientation is drawn
/// upright, whatever rotation it stores (`draw::entity_parts`, and [`cadcraft_doc::entity_bounds`]
/// agree).
fn label_rotation(common: &cadcraft_doc::Common, rotation: f64) -> f64 {
    if common.matches_layout_orientation() { 0.0 } else { rotation }
}

/// The box of the label a dimension generates when its `*D` block does not draw it, in the
/// dimension's coordinates and turned with the text: the renderer's own generated geometry
/// ([`crate::dimension_in`]), so a whole-content proof includes the label a drafter sees. `None`
/// when the dimension generates no text. The caller follows `draw_dimension`'s block/depth
/// decision: an existing block does not replace generated geometry at the depth limit.
fn dimension_label(d: &Drawing, dm: &cadcraft_doc::Dimension) -> Option<[Vec2; 4]> {
    let g = crate::dimension_in(d, dm);
    let angle = if g.text_angle.is_finite() { g.text_angle } else { 0.0 };
    let pts = g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).copied().filter(|q| q.is_finite());
    // The label is drawn along `text_angle`: measure it in that frame and turn the box back, so
    // the region keeps the text's orientation instead of a looser axis-aligned box.
    let local = Bounds2::from_points(pts.map(|q| q.rotate(-angle)));
    if local.is_empty() {
        return None;
    }
    Some(local.corners().map(|q| q.rotate(angle)))
}

/// The oriented corners of the region the build draws attribute value `a` in, in the container's
/// own coordinates: the value's multiline text where it has one (with the literal its edited value
/// replaced the stored contents with, as [`insert`] draws it), else its single-line text. Taken
/// from the renderer's own placement, so an Aligned or Fit value spans its two points and a
/// wrapped, spaced or columned multiline value takes the region it is laid out in. `None` for a
/// value that draws no glyph, which [`cadcraft_doc::entity_bounds`] gives no box either.
fn attrib_rect(d: &Drawing, a: &cadcraft_doc::Attrib) -> Option<[Vec2; 4]> {
    let corners = match &a.multiline {
        None => text_rect(d, &a.text, &a.text.value, a.text.rotation)?,
        Some(m) if a.text.value == m.read_as => {
            cadcraft_doc::draws_glyphs(&m.mtext.contents).then(|| mtext_rect(d, &m.mtext, &m.mtext.contents, m.mtext.rotation)).flatten()?
        }
        // The value was edited since: its literal form is what the renderer draws.
        Some(m) => {
            let literal = cadcraft_doc::mtext_literal(&a.text.value);
            cadcraft_doc::draws_glyphs(&literal).then(|| mtext_rect(d, &m.mtext, &literal, m.mtext.rotation)).flatten()?
        }
    };
    corners.iter().all(|q| q.is_finite()).then_some(corners)
}

/// The layer a layer-0 object inside reference `e` inherits: `e`'s own effective layer, as
/// [`super::props::effective_layer`] resolves it, borrowed from the chain instead of copied.
fn inherited_layer<'a>(inherited: Option<&'a str>, e: &'a Entity) -> Option<&'a str> {
    if e.common.layer == "0" { inherited } else { Some(e.common.layer.as_str()) }
}

/// The block's first attribute definition per tag, charged before the case-folded map is made:
/// the scan lowercases (and so copies) one tag per definition, and a partial map could report a
/// value the renderer hides. `None` when the container has no values or the budget is spent.
fn attribute_defs_charged<'a>(
    d: &'a Drawing,
    block: &str,
    attribs: &[cadcraft_doc::Attrib],
    work: &mut AttributeWork,
) -> Option<std::collections::HashMap<String, &'a Entity>> {
    if attribs.is_empty() {
        return None;
    }
    let Some(blk) = d.block(block) else { return Some(std::collections::HashMap::new()) };
    if blk.entities.len() > MAX_ATTRIBUTE_BOXES || !charge_definition_tags(blk, |n| work.charge(n)) {
        work.stopped();
        return None;
    }
    Some(attribute_defs_of(d, block, attribs))
}

/// The style an attribute value draws with: its multiline text's style where it has one (whose
/// contents the value replaced), else its own single-line style. [`attrib_rect`] places the same one.
fn value_style(a: &cadcraft_doc::Attrib) -> &str {
    match &a.multiline {
        Some(m) => &m.mtext.style,
        None => &a.text.style,
    }
}

/// The payload of one attribute value its box may copy or measure, bounded before the copy: its
/// tag, text and style, the width of text the renderer shapes for it, and its multiline text (the
/// stored contents, the value read back from it, the column data the layout copies and, where the
/// value replaced them, the literal the build makes of the value, at most twice its length). A
/// caller charges this before [`attrib_rect`] places and shapes the box.
fn attrib_work(a: &cadcraft_doc::Attrib) -> usize {
    let shape = shape_work(&a.text.value);
    let mut n = a.tag.len().saturating_add(a.text.value.len()).saturating_add(a.text.style.len()).saturating_add(shape).saturating_add(96);
    if let Some(m) = &a.multiline {
        n = n.saturating_add(m.mtext.contents.len()).saturating_add(m.read_as.len()).saturating_add(mtext_work(&m.mtext) / 4);
        if a.text.value != m.read_as {
            n = n.saturating_add(a.text.value.len().saturating_mul(2));
        }
    }
    n
}

/// What one shaped character may cost, in the same bytes unit as [`MAX_ATTRIBUTE_WORK`]: the
/// shaping, the glyphs it keeps and the region they produce are bounded by the text's length, so
/// the budget is charged per character **before** the font shapes it.
const SHAPE_PER_CHAR: usize = 16;

#[cfg(test)]
std::thread_local! {
    static TEXT_MEASURED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Refuse a hostile byte length before counting UTF-8 characters: the cost estimator itself must
/// not walk an arbitrarily large label before its caller can refuse that label.
pub(crate) fn shape_work(text: &str) -> usize {
    if text.len() > MAX_ATTRIBUTE_WORK {
        return text.len();
    }
    #[cfg(test)]
    TEXT_MEASURED_BYTES.with(|n| n.set(n.get().saturating_add(text.len())));
    text.chars().count().saturating_mul(SHAPE_PER_CHAR)
}

/// The reference's XCLIP region for values placed through `xf`, charged before the region is
/// built. The inner `None` is an unclipped reference, as [`xclip_region`] returns it; the outer
/// `None` stops the caller when the budget is spent — a clip must never be dropped from a box that
/// is still reported.
fn attribute_clip(clip: Option<&cadcraft_doc::ClipBoundary>, xf: &Mat3, work: &mut AttributeWork) -> Option<Option<Gate>> {
    let Some(c) = clip.filter(|c| clip_candidate(c)) else { return Some(None) };
    // Its bands and triangle fill are quadratic in the outline, so that bound is charged before
    // the region is built — a dense boundary must not be triangulated just because a pick looked
    // at the reference.
    let n = clip_outline_len(c);
    if !work.charge(n.saturating_mul(n).saturating_add(c.points.len())) {
        work.stopped();
        return None;
    }
    Some(xclip_region(c, xf).map(std::sync::Arc::new))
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

#[cfg(test)]
mod text_box_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn boxed(lo: (f64, f64), hi: (f64, f64)) -> Bounds2 {
        Bounds2::new(Vec2::new(lo.0, lo.1), Vec2::new(hi.0, hi.1))
    }

    /// One clip gate, as [`drawn_attribute_boxes`] shares one region with a reference's values.
    fn gate(region: clip::PolyClip, inverted: bool) -> Vec<Gate> {
        vec![std::sync::Arc::new((region, inverted))]
    }

    /// A 10 x 2 value cut at x = 5: the kept left half is a target, the hidden right half is not.
    fn half_clipped() -> TextBox {
        let region = clip::PolyClip::new(&[Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]).unwrap();
        TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), gate(region, false))
    }

    /// A constant attribute definition draws its value with the block's geometry. A block whose
    /// only other object is a short line, with the value placed beyond the stored bounds, still
    /// reports the value's box: a probe there reaches the reference, as it does without the lock.
    #[test]
    fn a_constant_attribute_definition_is_displayed_content() {
        use cadcraft_doc::{Attrib, AttribProps, Block, EntityKind, HAlign, Handle, Insert, Line, Text, VAlign};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        let mut b = Block::new("CONSTBOX");
        b.entities.push(Entity::new(Handle(0x700), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        b.entities.push(Entity::new(
            Handle(0x701),
            EntityKind::AttDef(Attrib {
                tag: "NOTE".into(),
                text: Text {
                    insert: Vec3::new(5.0, 0.0, 0.0),
                    align_pt: None,
                    height: 1.0,
                    value: "FAR".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: HAlign::Left,
                    valign: VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: true,
                prompt: String::new(),
                props: AttribProps::default(),
                multiline: None,
                modes: Default::default(),
            }),
        ));
        d.blocks.insert("CONSTBOX".into(), std::sync::Arc::new(b));
        let top = Entity::new(Handle(0xA00), EntityKind::Insert(Insert { block: "CONSTBOX".into(), ..Default::default() }));
        let scan = drawn_content_boxes_scan(&d, &top, cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(scan.complete);
        let probe = boxed((4.5, -0.5), (6.5, 1.5));
        assert!(scan.boxes.iter().any(|t| t.intersects(&probe)), "the constant value's box is part of the displayed content: {:?}", scan.boxes);
    }

    #[test]
    fn an_uncut_value_is_a_target_anywhere_in_its_box() {
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), Vec::new());
        assert!(t.contains(Vec2::new(5.0, 1.0)));
        assert!(!t.contains(Vec2::new(11.0, 1.0)));
        assert!(t.intersects(&boxed((4.0, 0.5), (6.0, 1.5))), "a crossing probe inside the value");
        assert!(t.intersects_polygon(&boxed((4.0, 0.5), (6.0, 1.5)).corners()), "a polygon inside the value");
        assert!(t.intersects(&boxed((9.0, 0.5), (12.0, 1.5))), "a probe over its edge");
        assert!(t.hits_segment(Vec2::new(5.0, -1.0), Vec2::new(5.0, 3.0)));
    }

    #[test]
    fn a_partly_clipped_value_does_not_keep_its_hidden_half() {
        let t = half_clipped();
        assert!(t.contains(Vec2::new(2.0, 1.0)), "the kept half is a target");
        assert!(!t.contains(Vec2::new(8.0, 1.0)), "the hidden half is not");
        assert!(t.intersects(&boxed((1.0, 0.5), (3.0, 1.5))));
        assert!(!t.intersects(&boxed((7.0, 0.5), (9.0, 1.5))), "a crossing probe wholly in the hidden half");
        assert!(!t.intersects_polygon(&boxed((7.0, 0.5), (9.0, 1.5)).corners()), "a polygon wholly in the hidden half");
        assert!(t.hits_segment(Vec2::new(2.0, -1.0), Vec2::new(2.0, 3.0)));
        assert!(!t.hits_segment(Vec2::new(8.0, -1.0), Vec2::new(8.0, 3.0)), "a fence wholly in the hidden half");
        // A fence that crosses from the kept half into the hidden one still reaches the value.
        assert!(t.hits_segment(Vec2::new(1.0, 1.0), Vec2::new(9.0, 1.0)));
        assert!(!t.intersects(&boxed((6.0, 0.5), (8.0, 1.5))), "a probe wholly past the clip boundary");
    }

    #[test]
    fn a_clip_inside_the_box_keeps_a_value_without_any_box_corner_in_it() {
        // A narrow strip through the middle: no corner of the box is inside it, and the renderer
        // still draws the text there.
        let region = clip::PolyClip::new(&[Vec2::new(4.0, -5.0), Vec2::new(6.0, -5.0), Vec2::new(6.0, 5.0), Vec2::new(4.0, 5.0)]).unwrap();
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), gate(region, false));
        assert!(t.contains(Vec2::new(5.0, 1.0)), "the visible middle keeps its target");
        assert!(!t.contains(Vec2::new(1.0, 1.0)), "the cut-away outside does not");
        assert!(t.intersects(&boxed((4.5, 0.5), (5.5, 1.5))), "a probe inside the strip");
        assert!(!t.intersects(&boxed((7.0, 0.5), (9.0, 1.5))), "a probe past the strip");
    }

    #[test]
    fn an_inverted_clip_keeps_the_value_outside_its_region() {
        let region = clip::PolyClip::new(&[Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 2.0), Vec2::new(0.0, 2.0)]).unwrap();
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), gate(region, true));
        assert!(t.contains(Vec2::new(8.0, 1.0)), "outside the hidden region the value is drawn");
        assert!(!t.contains(Vec2::new(2.0, 1.0)), "inside it the value is hidden");
        assert!(t.intersects(&boxed((7.0, 0.5), (9.0, 1.5))));
        assert!(!t.intersects(&boxed((1.0, 0.5), (4.0, 1.5))), "a probe wholly in the hidden region");
    }

    #[test]
    fn a_non_rectangular_clip_keeps_only_what_is_inside_it() {
        let tri = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 2.0)];
        let region = clip::PolyClip::new(&tri).unwrap();
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), gate(region, false));
        assert!(t.contains(Vec2::new(1.0, 0.5)), "inside the triangle");
        assert!(!t.contains(Vec2::new(9.0, 1.8)), "in the box but outside the triangle");
    }

    /// A block that draws one plain MTEXT with the drawing-owned style `SAMPLE_HEAVY_A`.
    fn styled_label(d: &mut Drawing, big_font: String) -> cadcraft_doc::Handle {
        let mut blk = cadcraft_doc::Block::new("HEAVY_LABEL");
        blk.entities.push(Entity::new(
            cadcraft_doc::Handle(0x71_0000),
            EntityKind::MText(cadcraft_doc::MText {
                background: None,
                insert: cadcraft_geom::Vec3::ZERO,
                height: 1.0,
                width: 0.0,
                attach: 1,
                rotation: 0.0,
                style: "SAMPLE_HEAVY_A".into(),
                contents: "LABEL".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
            }),
        ));
        d.blocks.insert("HEAVY_LABEL".into(), std::sync::Arc::new(blk));
        d.text_styles.push(cadcraft_doc::TextStyle { name: "SAMPLE_HEAVY_A".into(), big_font, ..Default::default() });
        d.add(
            &cadcraft_doc::Space::Model,
            cadcraft_doc::Common::default(),
            EntityKind::Insert(cadcraft_doc::Insert { block: "HEAVY_LABEL".into(), ..Default::default() }),
        )
        .unwrap()
    }

    /// A label names its style in a few bytes, and the drawing owns the style's strings. Placing the
    /// label clones them and resolves the font, so a value walk that charged only the name would
    /// report a region whose work it never paid for. The same block with an ordinary style reports
    /// its label, so the refusal is the payload and not the fixture.
    #[test]
    fn a_label_with_an_oversized_drawing_style_reports_no_region() {
        let mut d = Drawing::new_metric();
        let h = styled_label(&mut d, "X".repeat(MAX_ATTRIBUTE_WORK + 1));
        let e = d.entity(h).unwrap();
        let scan = drawn_content_boxes_scan(&d, e.as_ref(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(!scan.complete && scan.boxes.is_empty(), "the style's payload is past the whole allowance before any region");
        // The same label with the oversized font removed is a region: the charge, not the block.
        d.text_styles.last_mut().unwrap().big_font.clear();
        let e = d.entity(h).unwrap();
        let scan = drawn_content_boxes_scan(&d, e.as_ref(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(scan.complete && scan.boxes.len() == 1, "an affordable style still reports its label");
    }

    #[test]
    fn oversized_text_is_refused_before_character_measurement() {
        TEXT_MEASURED_BYTES.with(|n| n.set(0));
        let text = "é".repeat(MAX_ATTRIBUTE_WORK / 2 + 1);
        assert!(shape_work(&text) > MAX_ATTRIBUTE_WORK);
        assert_eq!(TEXT_MEASURED_BYTES.with(std::cell::Cell::get), 0, "the length refusal precedes the character scan");
        assert_eq!(shape_work("é中"), 2 * SHAPE_PER_CHAR, "ordinary UTF-8 keeps its per-character charge");
        assert_eq!(TEXT_MEASURED_BYTES.with(std::cell::Cell::get), "é中".len());
    }

    #[test]
    fn dimension_style_and_override_copies_are_charged_before_resolution() {
        let mut d = Drawing::new_metric();
        d.dim_styles.push(cadcraft_doc::DimStyle {
            name: "SAMPLE_DIM_WORK".into(),
            arrow_block1: "X".repeat(MAX_ATTRIBUTE_WORK + 1),
            ..Default::default()
        });
        let mut dm = cadcraft_doc::Dimension {
            kind: cadcraft_doc::DimKind::Aligned,
            defpt: cadcraft_geom::Vec3::new(8.0, 6.0, 0.0),
            text_mid: cadcraft_geom::Vec3::new(4.0, 6.0, 0.0),
            p13: cadcraft_geom::Vec3::ZERO,
            p14: cadcraft_geom::Vec3::new(8.0, 0.0, 0.0),
            p15: cadcraft_geom::Vec3::ZERO,
            p16: cadcraft_geom::Vec3::ZERO,
            text: "LABEL".into(),
            style: "SAMPLE_DIM_WORK".into(),
            measurement: 8.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: cadcraft_geom::Vec3::ZERO,
            overrides: serde_json::Map::new(),
            assoc: Vec::new(),
            marks: Default::default(),
        };
        dm.overrides.insert("DIMTXSTY".into(), serde_json::json!("Standard"));
        let leaf = Entity::new(cadcraft_doc::Handle(0x72_0000), EntityKind::Dimension(dm.clone()));
        let mut block = cadcraft_doc::Block::new("SAMPLE_DIM_WORK");
        block.entities.push(leaf);
        d.blocks.insert("SAMPLE_DIM_WORK".into(), std::sync::Arc::new(block));
        let h = d
            .add(
                &cadcraft_doc::Space::Model,
                cadcraft_doc::Common::default(),
                EntityKind::Insert(cadcraft_doc::Insert { block: "SAMPLE_DIM_WORK".into(), ..Default::default() }),
            )
            .unwrap();
        let scan = drawn_content_boxes_scan(&d, d.entity(h).unwrap(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(
            !scan.complete && scan.boxes.is_empty(),
            "all dimension-style strings are copied by resolution, even an arrow name unused by the text"
        );
        d.dim_styles.last_mut().unwrap().arrow_block1.clear();
        let scan = drawn_content_boxes_scan(&d, d.entity(h).unwrap(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(scan.complete && scan.boxes.len() == 1, "an affordable override still produces its label");
        dm.overrides.insert("DIMPOST".into(), serde_json::json!(["X".repeat(MAX_ATTRIBUTE_WORK + 1)]));
        let e = Entity::new(cadcraft_doc::Handle(0x72_0000), EntityKind::Dimension(dm));
        let mut work = AttributeWork::new();
        let loops = crate::loops::BlockLoops::new();
        let geo = GeoCtx { d: &d, xf: Mat3::IDENTITY, block_layer: None, frozen: &[], block: None, loops: &loops };
        let mut out = Vec::new();
        assert!(!text_box(&geo, &e, &[], &mut work, &mut out), "nested override JSON must be refused before coercion clones it");
        assert!(out.is_empty());
    }

    /// A feature control frame names its dimension style in a few bytes, and the drawing owns that
    /// style's strings. Laying the frame out clones the style and resolves its text style, so an
    /// oversized style must stop the scan before that work: a region it never paid for cannot stand
    /// in for the reference's displayed content.
    #[test]
    fn a_tolerance_with_an_oversized_style_reports_no_region() {
        let mut d = Drawing::new_metric();
        let mut block = cadcraft_doc::Block::new("SAMPLE_TOL_WORK");
        block.entities.push(Entity::new(
            cadcraft_doc::Handle(0x73_0000),
            EntityKind::Tolerance(cadcraft_doc::Tolerance {
                insert: cadcraft_geom::Vec3::ZERO,
                dir: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0),
                style: "SAMPLE_TOLWORK".into(),
                text: "E".into(),
            }),
        ));
        d.blocks.insert("SAMPLE_TOL_WORK".into(), std::sync::Arc::new(block));
        d.dim_styles.push(cadcraft_doc::DimStyle {
            name: "SAMPLE_TOLWORK".into(),
            arrow_block1: "X".repeat(MAX_ATTRIBUTE_WORK + 1),
            text_height: 1.0,
            ..Default::default()
        });
        let h = d
            .add(
                &cadcraft_doc::Space::Model,
                cadcraft_doc::Common::default(),
                EntityKind::Insert(cadcraft_doc::Insert { block: "SAMPLE_TOL_WORK".into(), ..Default::default() }),
            )
            .unwrap();
        let e = d.entity(h).unwrap();
        let scan = drawn_content_boxes_scan(&d, e.as_ref(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(!scan.complete && scan.boxes.is_empty(), "the style's payload is past the allowance before the frame is laid out");
        d.dim_styles.last_mut().unwrap().arrow_block1.clear();
        let e = d.entity(h).unwrap();
        let scan = drawn_content_boxes_scan(&d, e.as_ref(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(scan.complete && scan.boxes.len() == 1, "an affordable style reports the frame's run");
    }

    #[test]
    fn disjoint_value_and_probe_boxes_do_not_intersect() {
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), Vec::new());
        assert!(!t.intersects(&boxed((12.0, 0.5), (14.0, 1.5))), "normalizing reversed intersection corners must not create an overlap");
        assert!(!t.intersects_polygon(&boxed((12.0, 0.5), (14.0, 1.5)).corners()));
    }

    #[test]
    fn an_inverted_clip_keeps_a_hole_enclosed_by_the_probe() {
        let points = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 6.0),
            Vec2::new(6.0, 6.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 0.0),
        ];
        let region = clip::PolyClip::new(&points).unwrap();
        assert!(!region.contains(Vec2::new(5.0, 5.0)), "the even-odd region has a hole");
        let t = TextBox::new(boxed((-1.0, -1.0), (11.0, 11.0)), gate(region, true));
        assert!(t.contains(Vec2::new(5.0, 5.0)), "inversion keeps the hole");
        assert!(t.intersects(&boxed((2.0, 2.0), (8.0, 8.0))), "an enclosed kept island is still an area target");
        assert!(t.intersects_polygon(&boxed((2.0, 2.0), (8.0, 8.0)).corners()), "a polygon enclosing the kept hole is a target");
    }

    #[test]
    fn nested_clips_keep_only_the_part_every_reference_draws() {
        // An outer clip keeps x < 5; an inner one keeps x > 2. Only 2 < x < 5 draws, and no
        // single clip decides that on its own.
        let outer = clip::PolyClip::new(&[Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]).unwrap();
        let inner = clip::PolyClip::new(&[Vec2::new(2.0, -5.0), Vec2::new(15.0, -5.0), Vec2::new(15.0, 5.0), Vec2::new(2.0, 5.0)]).unwrap();
        let mut clips = gate(outer, false);
        clips.extend(gate(inner, false));
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), clips);
        assert!(t.contains(Vec2::new(3.5, 1.0)), "the part both clips keep is a target");
        assert!(!t.contains(Vec2::new(1.0, 1.0)), "the inner clip cuts the left away");
        assert!(!t.contains(Vec2::new(7.0, 1.0)), "the outer clip cuts the right away");
        assert!(t.intersects(&boxed((3.0, 0.5), (4.0, 1.5))), "a probe inside the kept strip");
        assert!(!t.intersects(&boxed((0.5, 0.5), (1.5, 1.5))), "a probe outside both clips");
        assert!(t.hits_segment(Vec2::new(0.0, 1.0), Vec2::new(9.0, 1.0)), "a fence through the kept strip");
        assert!(t.intersects_polygon(&boxed((3.0, 0.5), (4.0, 1.5)).corners()));
    }

    #[test]
    fn a_region_past_its_work_budget_is_refused_not_cut_short() {
        // An inverted clip with an enclosed hole: the only way a probe covering the whole hole can
        // reach it is by composing the region, so it shows refusal as a missing hit rather than as
        // an uncut box. The point and fence routes read the gates directly and still answer.
        let points = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 6.0),
            Vec2::new(6.0, 6.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 0.0),
        ];
        let clips = gate(clip::PolyClip::new(&points).unwrap(), true);
        let probe = boxed((2.0, 2.0), (8.0, 8.0));
        let t = TextBox::with_budget(boxed((-1.0, -1.0), (11.0, 11.0)), clips.clone(), 1);
        assert!(t.contains(Vec2::new(5.0, 5.0)), "the point route does not compose the region");
        assert!(t.hits_segment(Vec2::new(5.0, -1.0), Vec2::new(5.0, 11.0)), "nor the fence route");
        assert!(!t.intersects(&probe), "an area test refuses a region it cannot compose within budget");
        assert!(!t.intersects_polygon(&probe.corners()));
        // The same box with the work its clips stand for keeps the enclosed kept island.
        let t = TextBox::new(boxed((-1.0, -1.0), (11.0, 11.0)), clips);
        assert!(t.intersects(&probe));
        assert!(t.intersects_polygon(&probe.corners()));
    }

    #[test]
    fn a_composed_region_is_bounded_by_its_own_clips() {
        // Twenty gates that each keep the right-hand part: the composition's pieces and the work
        // it stands for are charged from the gates themselves, and the kept part is exact.
        let mut clips = Vec::new();
        for i in 0..20 {
            let x = f64::from(i) * 0.4;
            let region = clip::PolyClip::new(&[Vec2::new(x, -2.0), Vec2::new(100.0, -2.0), Vec2::new(100.0, 4.0), Vec2::new(x, 4.0)]).unwrap();
            clips.extend(gate(region, false));
        }
        let cost = clip_cost(&clips, &boxed((0.0, 0.0), (10.0, 2.0)));
        assert!(cost > 0);
        let t = TextBox::new(boxed((0.0, 0.0), (10.0, 2.0)), clips);
        assert!(t.contains(Vec2::new(8.5, 1.0)), "inside every kept part");
        assert!(!t.contains(Vec2::new(7.0, 1.0)), "the last gate cuts this away");
        let tris = t.visible_triangles().expect("the composition stays within the work charged for it");
        assert!(tris.len() / 3 <= MAX_CLIP_TRIANGLES, "the composed region stays within the triangle cap: {}", tris.len() / 3);
        assert!(t.intersects(&boxed((8.0, 0.5), (9.0, 1.5))), "the kept part is an area target");
        assert!(!t.intersects(&boxed((0.5, 0.5), (3.0, 1.5))), "the cut-away part is not");
    }

    #[test]
    fn a_composition_charges_its_work_and_records_its_peak() {
        // Two clippings keep a narrow strip: the composition cuts and re-cuts the box. It must say
        // how much work it spent and how large its lists grew, within the charge and the cap.
        let mut clips = Vec::new();
        for (x0, x1) in [(1.0, 9.0), (3.0, 7.0)] {
            clips.extend(gate(
                clip::PolyClip::new(&[Vec2::new(x0, -5.0), Vec2::new(x1, -5.0), Vec2::new(x1, 5.0), Vec2::new(x0, 5.0)]).unwrap(),
                false,
            ));
        }
        let cost = clip_cost(&clips, &boxed((0.0, 0.0), (10.0, 2.0)));
        let t = TextBox::with_budget(boxed((0.0, 0.0), (10.0, 2.0)), clips, cost);
        let mut budget = WorkBudget::new(cost, MAX_CLIP_TRIANGLES * 3);
        let tris = t.compose_with(&mut budget).expect("the work charged for the clips composes the kept strip");
        assert!(!tris.is_empty());
        assert!(budget.spent() > 0, "the composition records what it spent");
        assert!(budget.spent() <= cost, "it stays within the work charged for it: {} > {}", budget.spent(), cost);
        assert!(budget.peak() > 0 && budget.peak() <= budget.out_cap(), "peak list {} passes the cap {}", budget.peak(), budget.out_cap());
        assert!(t.contains(Vec2::new(5.0, 1.0)), "the kept middle is a target");
        assert!(t.intersects(&boxed((4.0, 0.5), (6.0, 1.5))), "an area probe in the kept strip is a target");
    }

    #[test]
    fn a_composition_stops_inside_a_gate_one_unit_short() {
        // A hole inside an inverted clip: the subtraction triangulates the even-odd difference, so
        // the composition spends real work inside the gate. A budget one unit short of the
        // observed spend must refuse the whole region, never return a partial cut.
        let points = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 6.0),
            Vec2::new(6.0, 6.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 0.0),
        ];
        let clips = gate(clip::PolyClip::new(&points).unwrap(), true);
        let cost = clip_cost(&clips, &boxed((-1.0, -1.0), (11.0, 11.0)));
        let t = TextBox::with_budget(boxed((-1.0, -1.0), (11.0, 11.0)), clips, cost);
        let mut full = WorkBudget::new(cost, MAX_CLIP_TRIANGLES * 3);
        assert!(t.compose_with(&mut full).is_some(), "the work charged for the hole composes it");
        let spent = full.spent();
        assert!(spent > 0 && spent <= cost, "spent {spent} within the charge {cost}");
        let mut short = WorkBudget::new(spent.saturating_sub(1), MAX_CLIP_TRIANGLES * 3);
        assert!(t.compose_with(&mut short).is_none(), "one unit short refuses the whole composition, not a partial region");
        let mut exact = WorkBudget::new(spent, MAX_CLIP_TRIANGLES * 3);
        assert!(t.compose_with(&mut exact).is_some(), "the observed spend is enough");
    }

    #[test]
    fn a_composition_past_the_output_cap_is_refused_whole() {
        let clips =
            gate(clip::PolyClip::new(&[Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]).unwrap(), false);
        let t = TextBox::with_budget(boxed((0.0, 0.0), (10.0, 2.0)), clips, 4096);
        // Room for the starting box alone: the first kept triangle a gate appends stops it.
        let mut budget = WorkBudget::new(4096, 6);
        assert!(t.compose_with(&mut budget).is_none(), "a list past the vertex cap stops the composition");
        assert!(budget.peak() > budget.out_cap(), "the attempted gate output is recorded before the refusal");
    }

    #[test]
    fn a_value_work_charge_covers_its_multiline_payload() {
        let text = cadcraft_doc::Text {
            insert: cadcraft_doc::geom::Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "short".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: cadcraft_doc::HAlign::Left,
            valign: cadcraft_doc::VAlign::Baseline,
            backwards: false,
            upside_down: false,
        };
        let mut a = cadcraft_doc::Attrib {
            tag: "NOTE".into(),
            text: text.clone(),
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: cadcraft_doc::AttribProps::default(),
            multiline: None,
            modes: cadcraft_doc::AttribModes::default(),
        };
        let plain = attrib_work(&a);
        a.multiline = Some(cadcraft_doc::MultilineAttrib {
            mtext: cadcraft_doc::MText {
                background: None,
                insert: cadcraft_doc::geom::Vec3::ZERO,
                height: 1.0,
                width: 0.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "X".repeat(4096),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
            },
            read_as: "other".into(),
        });
        assert!(attrib_work(&a) >= plain + 4096, "the multiline contents and the literal the value makes are charged");
    }

    /// A U-shaped window: two arms x < 4 and x > 6, joined below y = 4.
    fn u_window() -> Vec<Vec2> {
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(6.0, 10.0),
            Vec2::new(6.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 10.0),
            Vec2::new(0.0, 10.0),
        ]
    }

    #[test]
    fn a_concave_window_needs_the_values_edges_not_only_its_corners() {
        let window = u_window();
        let in_one_arm = TextBox::new(boxed((0.5, 0.5), (3.0, 9.0)), Vec::new());
        assert!(in_one_arm.inside_polygon(&window), "a value wholly in one arm is enclosed");
        // Every corner of this box is inside an arm, but the box spans the gap between them: the
        // corners alone do not prove a concave window holds it.
        let across = TextBox::new(boxed((3.0, 5.0), (7.0, 6.0)), Vec::new());
        assert!(across.boxed.corners().iter().all(|p| cadcraft_geom::point_in_polygon(&window, *p)));
        assert!(!across.inside_polygon(&window), "a box across the concavity is not enclosed");
        let past = TextBox::new(boxed((-1.0, -1.0), (11.0, 11.0)), Vec::new());
        assert!(!past.inside_polygon(&window), "a box past the window is not enclosed");
    }

    #[test]
    fn a_value_clipped_into_a_concave_windows_inside_encloses() {
        let window = u_window();
        // The box spans both arms; the clip keeps only its left part, which the window holds.
        let region = clip::PolyClip::new(&[Vec2::new(-1.0, -1.0), Vec2::new(3.5, -1.0), Vec2::new(3.5, 11.0), Vec2::new(-1.0, 11.0)]).unwrap();
        let t = TextBox::new(boxed((0.0, 1.0), (6.0, 9.0)), gate(region, false));
        assert!(t.intersects_polygon(&window), "the window meets the kept part, so crossing would reach it");
        assert!(t.inside_polygon(&window), "the part every clip keeps is inside the window");
        // The same box keeping its right part instead is not enclosed: the window refuses it.
        let right = clip::PolyClip::new(&[Vec2::new(5.0, -1.0), Vec2::new(11.0, -1.0), Vec2::new(11.0, 11.0), Vec2::new(5.0, 11.0)]).unwrap();
        let t = TextBox::new(boxed((0.0, 1.0), (6.0, 9.0)), gate(right, false));
        assert!(!t.inside_polygon(&window), "the kept part reaches into the window's gap");
    }

    #[test]
    fn an_unprovable_value_region_refuses_enclosure() {
        let window = u_window();
        let region = clip::PolyClip::new(&[Vec2::new(-5.0, -5.0), Vec2::new(15.0, -5.0), Vec2::new(15.0, 15.0), Vec2::new(-5.0, 15.0)]).unwrap();
        let t = TextBox::with_budget(boxed((1.0, 1.0), (12.0, 12.0)), gate(region, false), 1);
        assert!(!t.inside_polygon(&window), "a region it cannot compose is refused, never assumed inside");
    }

    #[test]
    fn a_shallow_notch_through_a_box_edge_refuses_enclosure() {
        let value = TextBox::with_budget(boxed((0.0, -10.0), (1e9, 0.0)), Vec::new(), 0);
        let window = [
            Vec2::new(-1e9, -20.0),
            Vec2::new(2e9, -20.0),
            Vec2::new(2e9, 1e-6),
            Vec2::new(3e8, 1e-7),
            Vec2::new(2e8, -1e-7),
            Vec2::new(1e8, 1e-7),
            Vec2::new(-1e9, 1e-6),
        ];
        assert!(!WindowProof::new(&window).unwrap().encloses(&value));
    }

    #[test]
    fn a_notch_touching_the_box_does_not_cross_it() {
        let value = TextBox::with_budget(boxed((2.0, 2.0), (8.0, 6.0)), Vec::new(), 0);
        let window = |tip| {
            [
                Vec2::ZERO,
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(6.0, 10.0),
                Vec2::new(5.0, tip),
                Vec2::new(4.0, 10.0),
                Vec2::new(0.0, 10.0),
            ]
        };
        assert!(WindowProof::new(&window(6.0)).unwrap().encloses(&value));
        assert!(!WindowProof::new(&window(5.5)).unwrap().encloses(&value));
    }

    #[test]
    fn a_window_proof_shares_its_work_across_values() {
        let window = u_window();
        let value = TextBox::new(boxed((0.5, 0.5), (3.0, 9.0)), Vec::new());
        let mut one = WindowProof::new(&window).expect("a closed window is a proof");
        assert!(one.encloses(&value), "a value in one arm is enclosed");
        let per_value = one.spent();
        assert!(per_value > 0, "the proof records what it spent");
        // One value's worth of work shared by two values: the first fits, the second does not.
        let mut shared = WindowProof::with_work(&window, per_value).expect("a closed window is a proof");
        assert!(shared.encloses(&value), "the first value fits the shared allowance");
        assert!(shared.spent() <= per_value, "the first value stays inside the one allowance: {} > {per_value}", shared.spent());
        assert!(!shared.encloses(&value), "the second value cannot spend another full allowance");
        // One unit short of even the first value refuses it instead of proving part of it.
        let mut short = WindowProof::with_work(&window, per_value.saturating_sub(1)).expect("a closed window is a proof");
        assert!(!short.encloses(&value), "a proof the remaining work cannot cover refuses the value");
        // A window with fewer than three points encloses nothing, and costs nothing.
        assert!(WindowProof::new(&[Vec2::ZERO, Vec2::X]).is_none());
    }
}

#[cfg(test)]
mod block_graph_work_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Arc;

    use cadcraft_doc::{AnnoView, Block, Common, DimKind, Dimension, Drawing, Entity, EntityKind, Handle, Insert, Line, Space};

    use super::drawn_content_boxes_scan_with;
    use crate::loops::{BlockLoops, estimate_count};

    /// A dimension inside a 21-block return path, plus enough unused definition content that the
    /// whole-graph search is past the scan's own allowance: the scan must refuse it, not search.
    fn dimension_on_a_long_loop() -> (Drawing, Handle) {
        let mut d = Drawing::new_metric();
        let mut outer = Block::new("OUTER");
        outer.entities.push(Entity::new(
            Handle(0x40_0000),
            EntityKind::Dimension(Dimension {
                kind: DimKind::Aligned,
                defpt: cadcraft_geom::Vec3::new(8.0, 4.0, 0.0),
                text_mid: cadcraft_geom::Vec3::new(4.0, 4.0, 0.0),
                p13: cadcraft_geom::Vec3::ZERO,
                p14: cadcraft_geom::Vec3::new(8.0, 0.0, 0.0),
                p15: cadcraft_geom::Vec3::ZERO,
                p16: cadcraft_geom::Vec3::ZERO,
                text: "A".into(),
                style: "Standard".into(),
                measurement: 8.0,
                text_rotation: 0.0,
                user_text_pos: false,
                block: Some("CHAIN0".into()),
                insertion_point: cadcraft_geom::Vec3::ZERO,
                overrides: Default::default(),
                assoc: vec![],
                marks: Default::default(),
            }),
        ));
        d.blocks.insert("OUTER".into(), Arc::new(outer));
        for i in 0..21_u64 {
            let name = format!("CHAIN{i}");
            let mut b = Block::new(&name);
            let next = if i == 20 { "OUTER".to_string() } else { format!("CHAIN{}", i + 1) };
            b.entities.push(Entity::new(Handle(0x41_0000 + i), EntityKind::Insert(Insert { block: next, ..Insert::default() })));
            d.blocks.insert(name, Arc::new(b));
        }
        // Beyond the count limit, in a definition no reference reaches: the estimate still counts
        // every definition, so the preflight cannot be settled for this query.
        let mut filler = Block::new("UNUSED");
        for i in 0..5000_u64 {
            filler.entities.push(Entity::new(
                Handle(0x50_0000 + i),
                EntityKind::Line(Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) }),
            ));
        }
        d.blocks.insert("UNUSED".into(), Arc::new(filler));
        let top = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "OUTER".into(), ..Insert::default() })).unwrap();
        (d, top)
    }

    #[test]
    fn one_query_counts_the_block_graph_once_even_when_it_refuses() {
        let (d, top) = dimension_on_a_long_loop();
        let e = d.entity(top).unwrap();
        let loops = BlockLoops::new();
        let before = estimate_count();
        let first = drawn_content_boxes_scan_with(&d, e, AnnoView::Drawing, &[], &loops);
        let second = drawn_content_boxes_scan_with(&d, e, AnnoView::Drawing, &[], &loops);
        assert!(!first.complete && !second.complete, "a scan that cannot afford the search is incomplete");
        assert!(!loops.initialised(), "neither scan ran the whole-graph search");
        assert_eq!(estimate_count() - before, 1, "the query counts the graph once, not once per scan or per container");
    }
    fn dimension_with_style(style: &str) -> Dimension {
        Dimension {
            kind: DimKind::Aligned,
            defpt: cadcraft_geom::Vec3::ZERO,
            text_mid: cadcraft_geom::Vec3::ZERO,
            p13: cadcraft_geom::Vec3::ZERO,
            p14: cadcraft_geom::Vec3::ZERO,
            p15: cadcraft_geom::Vec3::ZERO,
            p16: cadcraft_geom::Vec3::ZERO,
            text: "A".into(),
            style: style.into(),
            measurement: 0.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            insertion_point: cadcraft_geom::Vec3::ZERO,
            overrides: Default::default(),
            assoc: vec![],
            marks: Default::default(),
        }
    }

    /// The matching style is the first entry, so a charge that stopped at it would let the label
    /// layout reach its by-name lookup. The whole table is charged instead.
    #[test]
    fn a_value_style_charge_covers_the_whole_table_before_its_lookup() {
        let mut d = Drawing::new_metric();
        for i in 0..500 {
            d.text_styles.push(cadcraft_doc::TextStyle { name: format!("S{i:03}"), ..Default::default() });
        }
        let name = d.text_styles.first().map(|t| t.name.clone()).unwrap_or_default();
        let table: usize = d.text_styles.iter().map(|ts| (ts.name.len() + name.len() + 1) * 2).sum();
        let mut work = super::AttributeWork::new();
        assert!(work.charge_style(&d, &name));
        assert!(work.bytes >= table, "the whole table's names are charged: {} < {table}", work.bytes);
    }

    /// One scan pays a style table's lazy name index once. The first lookup pays every name;
    /// later lookups in the same scan pay only their own names.
    #[test]
    fn one_scan_pays_one_text_style_table_charge() {
        let mut d = Drawing::new_metric();
        for i in 0..200 {
            d.text_styles.push(cadcraft_doc::TextStyle { name: format!("S{i:03}"), ..Default::default() });
        }
        let first = d.text_styles.first().map(|t| t.name.clone()).unwrap_or_default();
        let second = d.text_styles.get(1).map(|t| t.name.clone()).unwrap_or_default();
        let table: usize = d.text_styles.iter().map(|ts| (ts.name.len() + first.len() + 1) * 2).sum();
        let mut work = super::AttributeWork::new();
        assert!(work.charge_style(&d, &first));
        let first_cost = work.bytes;
        assert!(first_cost >= table, "the first lookup pays the whole table: {first_cost} < {table}");
        assert!(work.charge_style(&d, &second));
        let second_cost = work.bytes - first_cost;
        assert!(second_cost < table, "the second lookup does not pay the whole table again: {second_cost} >= {table}");
    }

    /// The generated label's dimension style is resolved by the charged scan itself, and every
    /// entry's name is charged before the later by-name lookup: a larger table costs more, by at
    /// least its names' bytes, instead of a lookup that pays nothing for the rest of the table.
    #[test]
    fn a_generated_label_charges_its_whole_dimension_style_table() {
        let dm = dimension_with_style("D000");
        let mut one = Drawing::new_metric();
        one.dim_styles.push(cadcraft_doc::DimStyle { name: "D000".into(), ..Default::default() });
        let mut many = Drawing::new_metric();
        for i in 0..500 {
            many.dim_styles.push(cadcraft_doc::DimStyle { name: format!("D{i:03}"), ..Default::default() });
        }
        let each = (dm.style.len() + "D000".len() + 1) * 2;
        let mut one_bytes = 0;
        let text_style = super::charge_dimension_style(&one, &dm, 0, &mut false, |n| {
            one_bytes += n;
            true
        });
        let mut many_bytes = 0;
        assert!(
            super::charge_dimension_style(&many, &dm, 0, &mut false, |n| {
                many_bytes += n;
                true
            })
            .is_some()
        );
        assert!(
            many_bytes >= one_bytes + each * (many.dim_styles.len() - one.dim_styles.len()),
            "each extra style name is charged: {many_bytes} vs {one_bytes}"
        );
        assert_eq!(text_style, Some("Standard"), "the style is taken from the charged scan, not looked up again");
    }
}
