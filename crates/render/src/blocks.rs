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
        // Proxy graphics are plain entities; what they draw inside is drawn as they are.
        proxy: ctx.proxy,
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
    let sub = Ctx { block_pstyle: b.named, block_transparency: own, proxy: true, ..sub_ctx(ctx, e, Mat3::IDENTITY) };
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

/// Whether `e`, drawn in `ctx`, can draw past its box before the viewport or the plot window clips
/// it, so culling it by its box would lose what shows: text or shapes of its effective linetype
/// (its own, its layer's, the block reference's, or a plot style's in its place), or a plot style's
/// line ends and joins on a line wider than [`pen::WIDE_MM`] (#3898).
pub(crate) fn draws_past_box(b: &Builder, ctx: &Ctx, e: &Entity) -> bool {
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
                // Model space seen through a viewport, or plotted over a window, builds only what
                // can reach the window, not the whole block to clip it away afterwards (#1719). An
                // object that draws past its box before the clip (a decorated linetype, a plot
                // style's wide ends) is built and clipped as before.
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
    // that reach it are drawn, by the box of their centre lines; not when a plot style may draw them
    // past it (the mitres of a wide stroke), when each copy is built and clipped later.
    let (rows, cols) = ins.array_size();
    let boxed = (rows > 1 || cols > 1) && !b.styles.is_some_and(|s| s.may_draw_past_box());
    let near = ctx.cull.and_then(|c| c.win).filter(|_| boxed).map(|win| (win, attributes_box(b, ctx, e, ins, &defs, (rgb, own))));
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
        // The attributes seen so far per tag: the file keeps an attribute's field by it.
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for a in &ins.attribs {
            let n = seen.entry(a.tag.trim().to_ascii_uppercase()).or_insert(0);
            let nth = *n;
            *n += 1;
            // Hidden by a visibility state: hidden whatever ATTDISP says, as its definition is.
            if !attribute_shown(a.invisible, attmode) || a.modes.hidden {
                continue;
            }
            // A CTAB field (a title block's sheet name) shows the tab being drawn, until the
            // attribute is edited.
            let field = b.opts.tab.as_deref().and_then(|tab| Some((ctx.d.foreign.attrib_field(e.handle, &a.tag, nth)?, tab)));
            // A multiline attribute is drawn as its multiline text.
            let mut multiline = a.multiline_text();
            if let (Some(m), Some((f, tab))) = (&mut multiline, &field)
                && let Some(c) = f.in_contents(&m.contents, tab)
            {
                m.contents = c;
            }
            let shown_value = field.as_ref().and_then(|(f, tab)| f.text_for(&a.text.value, tab));
            let sh =
                if multiline.is_none() { Some(place_text_entity(ctx.d, &a.text, shown_value.as_deref().unwrap_or(&a.text.value)).0) } else { None };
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
