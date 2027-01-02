use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadcraft_geom::{Ellipse as GEllipse, Mat3, TAU, ccw_sweep, norm_angle};

use super::{Entity, EntityKind, Handle, PolyVertex, Polyline, Result, Segment, Session, Value, Vec2, arc_at, json, line, lwpoly, targets, v3};
use crate::cmd::blocks::purge::{leader_override_arrows, override_arrows};

// ---------------- explode / array / order / break / join ----------------

/// `ell` placed by `m` as an ELLIPSE at elevation `z`; `None` when `m` flattens it.
fn placed_ellipse(ell: GEllipse, m: &Mat3, z: f64) -> Option<EntityKind> {
    let g = ell.transformed(m);
    let len = g.major.len();
    (len.is_finite() && len > 0.0 && g.ratio.is_finite() && g.ratio > 0.0).then(|| {
        EntityKind::Ellipse(cadcraft_doc::Ellipse { center: g.center.to3(z), major: g.major.to3(0.0), ratio: g.ratio, start: g.start, end: g.end })
    })
}

/// Whether [`stretched_pieces`] splits polyline `p`: it has an arc segment and no widths.
pub(crate) fn splits_when_stretched(p: &cadcraft_doc::LwPolyline) -> bool {
    p.vertices.iter().any(|v| v.bulge != 0.0) && p.const_width == 0.0 && p.vertices.iter().all(|v| v.start_width == 0.0 && v.end_width == 0.0)
}

/// Whether [`stretched_pieces`] splits polyline `p` and at least one of its segments is a real arc,
/// as [`Polyline::segments`] makes them: an open polyline ignores the bulge of its last vertex, and
/// a bulge that is tiny, not finite, or on a segment of no length or sweep is a straight segment.
/// Without an arc the splitting only turns the polyline into lines.
pub(crate) fn arc_splits_when_stretched(p: &cadcraft_doc::LwPolyline) -> bool {
    let n = p.vertices.len();
    let used = if p.closed { n } else { n.saturating_sub(1) };
    splits_when_stretched(p)
        && (0..used).any(|i| match (p.vertices.get(i), p.vertices.get((i + 1) % n)) {
            (Some(v), Some(w)) => cadcraft_geom::bulge_to_arc(v.p, w.p, v.bulge).is_some(),
            _ => false,
        })
}

/// The pieces of block object `be` placed by `m`, a transform that stretches unevenly (a block
/// reference whose X and Y scales differ), where its own kind can't hold the result: a circle
/// or an arc becomes an ellipse or an elliptical arc, a polyline with arc segments (and no
/// widths) its lines and elliptical arcs. `None`: the object transforms as itself.
pub(crate) fn stretched_pieces(be: &Entity, m: &Mat3) -> Option<Vec<Entity>> {
    let circular = |center: Vec2, radius: f64, start: f64, end: f64| GEllipse { center, major: Vec2::X * radius, ratio: 1.0, start, end };
    let kinds = match &be.kind {
        EntityKind::Circle(c) => vec![placed_ellipse(GEllipse::full(c.center.xy(), Vec2::X * c.radius, 1.0), m, c.center.z)?],
        EntityKind::Arc(a) => vec![placed_ellipse(circular(a.center.xy(), a.radius, a.start, a.end), m, a.center.z)?],
        EntityKind::Ellipse(el) => {
            let g = GEllipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            vec![placed_ellipse(g, m, el.center.z)?]
        }
        EntityKind::LwPolyline(p) if splits_when_stretched(p) => {
            // The pieces hold world heights; a polyline facing down has its elevation along -Z.
            let z = if crate::cmd::curves::faces_down(be) { -p.elevation } else { p.elevation };
            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
            pl.segments()
                .into_iter()
                .map(|s| match s {
                    Segment::Line(l) => Some(EntityKind::Line(cadcraft_doc::Line { a: m.apply(l.a).to3(z), b: m.apply(l.b).to3(z) })),
                    Segment::Arc { arc: a, .. } => placed_ellipse(circular(a.center, a.radius, a.start, a.end), m, z),
                })
                .collect::<Option<Vec<_>>>()?
        }
        _ => return None,
    };
    // The pieces of a polyline are new objects, as when it explodes itself: its xdata goes, and no
    // piece stands for it. An ellipse does stand for its circle or arc: links to that follow.
    let (mut handle, mut common) = (be.handle, be.common.clone());
    if matches!(be.kind, EntityKind::LwPolyline(_)) {
        handle = Handle(0);
        common.xdata.clear();
    }
    Some(kinds.into_iter().map(|kind| Entity { handle, common: common.clone(), kind }).collect())
}

/// Put `piece`, made from the object `from` of block `blk` and already placed in plan, at the
/// heights the reference `ins` (with properties `common`) draws it at: Z from the block's base
/// point, times the reference's Z scale, from its insertion point. A reference in a tilted or
/// mirrored plane leaves the heights alone, as [`crate::snap::plan_z`] does; splines, regions,
/// wipeouts and proxies hold no height.
pub(crate) fn place_in_z(
    common: &cadcraft_doc::Common,
    ins: &cadcraft_doc::Insert,
    blk: &cadcraft_doc::Block,
    from: &EntityKind,
    piece: &mut Entity,
) {
    if let Some(z) = crate::snap::plan_z(common, ins, (0.0, 1.0)) {
        place_at(z, blk.base.z, from, piece);
    }
}

/// [`place_in_z`] with the reference's height already worked out: `base_z`, the Z of the block's
/// base point, lands at `at`, and heights from there are times `f`.
pub(crate) fn place_at((at, f): (f64, f64), base_z: f64, from: &EntityKind, piece: &mut Entity) {
    // The elevation of a polyline or hatch runs along its normal: for one facing down it is the
    // height's negative, so the heights it is placed by are negated too.
    let down = piece.common.extrusion.z < 0.0 && matches!(piece.kind, EntityKind::LwPolyline(_) | EntityKind::Hatch(_));
    let up = if down { -1.0 } else { 1.0 };
    piece.kind.place_heights(up * base_z, f, up * at);
    piece.common.thickness *= f;
    // Sizes along Z, which the plan transform scaled by the X and Y scale.
    match (from, &mut piece.kind) {
        (EntityKind::Helix(h), EntityKind::Helix(p)) => p.height = h.height * f,
        (EntityKind::Insert(i), EntityKind::Insert(p)) => p.scale.z = i.scale.z * f,
        (EntityKind::MLeader(m), EntityKind::MLeader(p)) => {
            if let (Some(b), Some(pb)) = (&m.block, &mut p.block) {
                pb.scale.z = b.scale.z * f;
            }
        }
        _ => {}
    }
}

/// The blocks [`keep_skewed`] made.
#[derive(Default)]
pub(crate) struct SkewedBlocks {
    /// Their names, by what they hold: the block it is from (its exact name, as names can differ only
    /// by case), whether the reference was in plan (an array's items have their heights only then),
    /// and the objects' places in it.
    names: HashMap<(String, bool, std::ops::Range<usize>), String>,
    /// The `*E` names, in upper case, that objects, dimension styles and associative arrays of the drawing refer to, defined or not.
    referred: Option<HashSet<String>>,
}

/// The names for blocks of [`keep_skewed`] that objects, dimension styles and associative arrays of
/// `d` refer to. One without a definition is not free: the reference would draw the new block.
fn referred_names(d: &cadcraft_doc::Drawing) -> HashSet<String> {
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    let mut names = HashSet::new();
    // The arrowheads that dimension styles name.
    for st in &d.dim_styles {
        names
            .extend([&st.arrow_block, &st.arrow_block1, &st.arrow_block2, &st.leader_arrow_block].into_iter().map(|n| n.trim().to_ascii_uppercase()));
    }
    // The source and the replacements of an associative array, also those outside its item grid,
    // which come back when the array grows.
    for a in d.blocks.values().filter_map(|b| b.array.as_ref()) {
        names.extend(std::iter::once(&a.source).chain(a.replaced.iter().map(|r| &r.block)).map(|n| n.to_ascii_uppercase()));
    }
    for e in stores.flat_map(|s| s.iter()) {
        let arrows: Vec<String> = match &e.kind {
            EntityKind::Dimension(dm) => override_arrows(dm).collect(),
            EntityKind::Leader(l) => leader_override_arrows(l).collect(),
            _ => Vec::new(),
        };
        // A dimension or drawing view kept as read is saved with the name of its block.
        let kept = if let EntityKind::Unknown(u) = &e.kind { u.drawn_block().map(str::to_string) } else { None };
        names.extend(crate::cmd::blocks::referenced_block(e).into_iter().chain(kept).chain(arrows).map(|n| n.to_ascii_uppercase()));
    }
    names.retain(|n| n.starts_with("*E"));
    names
}

/// Whether `m` skews block object `be`, so that no object of its kind can show it: a nested block
/// reference stretched at an angle to its axes, or a text along an arc stretched in any direction.
fn is_skewed(be: &Entity, m: &Mat3) -> bool {
    match &be.kind {
        EntityKind::Insert(i) => m.similarity_scale().is_none() && i.stretched(m).is_none(),
        EntityKind::ArcText(_) => m.similarity_scale().is_none(),
        _ => false,
    }
}

/// What EXPLODE takes from the block `blk` of reference `e`, in the block's coordinates: its
/// objects, or those of an associative array's items.
fn block_objects<'a>(d: &cadcraft_doc::Drawing, e: &Entity, blk: &'a cadcraft_doc::Block) -> Vec<Cow<'a, Entity>> {
    match crate::cmd::array::array_objects(d, e) {
        Some(items) => items.into_iter().map(Cow::Owned).collect(),
        None => blk.entities.iter().map(|be| Cow::Borrowed(&**be)).collect(),
    }
}

/// Whether exploding reference `e` would move a drawing view of its block, which can't be moved:
/// such a reference stays whole (#5428). For an associative array that is also so when an item of
/// it, which EXPLODE replaces by the objects of the source block, moves a view of that block, or
/// when the array reference itself is moved and the source block holds a view.
fn moves_a_view(d: &cadcraft_doc::Drawing, e: &Entity) -> bool {
    let EntityKind::Insert(ins) = &e.kind else { return false };
    let Some(blk) = d.block(&ins.block) else { return false };
    let moved = |m: &Mat3| [m.a - 1.0, m.b, m.c, m.d - 1.0, m.e, m.f].iter().any(|v| v.abs() > 1e-9);
    let holds_view = |b: &cadcraft_doc::Block| b.entities.iter().any(|be| matches!(&be.kind, EntityKind::Unknown(u) if u.is_view_reference()));
    let outer = moved(&ins.transform(blk.base.xy()));
    if outer && holds_view(blk) {
        return true;
    }
    let Some(p) = d.array_params(e) else { return false };
    blk.entities.iter().any(|item| match &item.kind {
        EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(&p.source) => {
            d.block(&i.block).is_some_and(|b| holds_view(b) && (outer || moved(&i.transform(b.base.xy()))))
        }
        _ => false,
    })
}

/// Whether reference `e` draws nothing but objects that it skews.
fn only_skewed(d: &cadcraft_doc::Drawing, e: &Entity) -> bool {
    let EntityKind::Insert(ins) = &e.kind else { return false };
    let Some(blk) = d.block(&ins.block) else { return false };
    let m = ins.transform(blk.base.xy());
    if minserted(ins) || m.similarity_scale().is_some() {
        return false;
    }
    let objects = block_objects(d, e, blk);
    !objects.is_empty() && objects.iter().all(|be| is_skewed(be, &m))
}

/// Give the references that EXPLODE leaves of `exploded` among its `parts` (see
/// [`explode_block_ref`]) blocks of their own, each holding a run of the objects that
/// `exploded` skews. `made` has the blocks made so far, for references to one block to share.
/// Returns whether there was such a reference.
pub(crate) fn keep_skewed(d: &mut cadcraft_doc::Drawing, exploded: Handle, parts: &mut [Entity], made: &mut SkewedBlocks) -> bool {
    let mut left = parts.iter_mut().filter(|p| p.handle == exploded).peekable();
    let Some(first) = left.peek() else { return false };
    let EntityKind::Insert(ins) = &first.kind else { return false };
    let Some((from_name, from)) = crate::cmd::blocks::block_entry(d, &ins.block).map(|(n, b)| (n.clone(), b.clone())) else { return false };
    let m = ins.transform(from.base.xy());
    let in_plan = crate::snap::plan_z(&first.common, ins, (0.0, 1.0)).is_some();
    let objects = block_objects(d, first, &from);
    let mut at = 0;
    let mut number = 1;
    for (i, rest) in left.enumerate() {
        let start = at + objects.iter().skip(at).take_while(|be| !is_skewed(be, &m)).count();
        at = start + objects.iter().skip(start).take_while(|be| is_skewed(be, &m)).count();
        let EntityKind::Insert(ins) = &mut rest.kind else { continue };
        let key = (from_name.clone(), in_plan, start..at);
        ins.block = if let Some(name) = made.names.get(&key) {
            name.clone()
        } else {
            let referred = made.referred.get_or_insert_with(|| referred_names(d));
            let name = loop {
                let name = format!("*E{number}");
                number += 1;
                if d.block(&name).is_none() && !referred.contains(&name) {
                    break name;
                }
            };
            let mut held: Vec<Entity> = objects.iter().take(at).skip(start).map(|be| (**be).clone()).collect();
            let mut blk = cadcraft_doc::Block { base: from.base, units: from.units, ..cadcraft_doc::Block::new(&name) };
            crate::cmd::blocks::renumber(d, &mut held);
            held.into_iter().for_each(|e| blk.entities.push(e));
            d.blocks.insert(name.clone(), std::sync::Arc::new(blk));
            made.names.insert(key, name.clone());
            name
        };
        // One piece has the handle of the reference; the others stand for no object of their own.
        if i > 0 {
            rest.handle = Handle(0);
        }
    }
    true
}

/// The pieces of a block reference. The objects it skews can't be pieces of their own:
/// one piece stands for each run of them (what is drawn between two runs can hide the first and be
/// hidden by the second), a copy of the reference with its handle, which [`keep_skewed`] gives a
/// block with only them. `None` when there would be no other piece.
fn explode_block_ref(d: &cadcraft_doc::Drawing, e: &Entity, ins: &cadcraft_doc::Insert) -> Option<Vec<Entity>> {
    let array = d.array_params(e).is_some();
    // A MINSERT grid stays whole, as in AutoCAD 2024 (see `explode`).
    if (minserted(ins) && !array) || only_skewed(d, e) {
        return None;
    }
    let blk = d.block(&ins.block)?;
    if moves_a_view(d, e) {
        return None;
    }
    let m = ins.transform(blk.base.xy());
    let stretched = m.similarity_scale().is_none();
    let mut out = Vec::new();
    let mut kept = false;
    for be in block_objects(d, e, blk) {
        if is_skewed(&be, &m) {
            if !kept {
                let rest = cadcraft_doc::Insert { attribs: Vec::new(), clip: None, ..ins.clone() };
                let mut rest = Entity { handle: e.handle, common: e.common.clone(), kind: EntityKind::Insert(rest) };
                rest.common.xdata.clear();
                out.push(rest);
                kept = true;
            }
            continue;
        }
        kept = false;
        let mut pieces = stretched.then(|| stretched_pieces(&be, &m)).flatten().unwrap_or_else(|| {
            let mut ne = (*be).clone();
            if let EntityKind::Hatch(h) = &mut ne.kind {
                h.keep_lines_for(d, &m);
            }
            ne.kind.transform(&m);
            crate::cmd::hatch::mark_changed_lines(&mut ne, &m);
            vec![ne]
        });
        for ne in &mut pieces {
            place_in_z(&e.common, ins, blk, &be.kind, ne);
            if array {
                crate::cmd::array::by_block(e, ne);
            }
            inherit_from_reference(d, e, ne, is_proxy_block(blk));
            // Out of an xref, a view would name a viewport of that file.
            if blk.from_xref() {
                ne.kind.forget_view_viewport();
            }
        }
        out.append(&mut pieces);
    }
    Some(out)
}

/// Whether a block is the picture of a proxy made by [`proxies_to_blocks`]: its name and its description,
/// which a block of the user's making does not carry together.
fn is_proxy_block(b: &cadcraft_doc::Block) -> bool {
    b.name.starts_with("PROXY_") && b.description.starts_with("Picture of a ") && b.description.ends_with(" object")
}

/// What a piece of an exploded reference takes from the reference: layer 0 becomes the reference's
/// layer, and ByBlock colour becomes the reference's colour.
///
/// For the picture of a proxy (`proxy`, its own object or the generated `PROXY_*` block) ByBlock
/// linetype and lineweight become the reference's too, since that picture was never a block of the
/// user's making. A reference that is itself ByLayer passes on what its layer gives only when the
/// piece stays on another layer: on the reference's own layer the piece stays ByLayer and keeps
/// following it.
fn inherit_from_reference(d: &cadcraft_doc::Drawing, reference: &Entity, piece: &mut Entity, proxy: bool) {
    if piece.common.layer == "0" {
        piece.common.layer = reference.common.layer.clone();
    }
    let own_layer = piece.common.layer.eq_ignore_ascii_case(&reference.common.layer);
    let layer = if proxy && !own_layer { d.layer(&reference.common.layer) } else { None };
    if piece.common.color == cadcraft_color::Color::ByBlock {
        piece.common.color = match (reference.common.color, layer) {
            (cadcraft_color::Color::ByLayer, Some(l)) => l.color,
            (c, _) => c,
        };
    }
    if !proxy {
        return;
    }
    if piece.common.linetype.eq_ignore_ascii_case("ByBlock") {
        piece.common.linetype = match layer {
            Some(l) if reference.common.linetype.eq_ignore_ascii_case("ByLayer") => l.linetype.clone(),
            _ => reference.common.linetype.clone(),
        };
    }
    if piece.common.lineweight == cadcraft_doc::Lineweight::ByBlock {
        piece.common.lineweight = match (reference.common.lineweight, layer) {
            (cadcraft_doc::Lineweight::ByLayer, Some(l)) => l.lineweight,
            (w, _) => w,
        };
    }
}

/// The lines of an MTEXT as TEXT, each where the MTEXT draws it: from its attachment point,
/// wrapped to its width. `None` when it holds more text than a layout reads: the rest would be lost.
fn explode_mtext(d: &cadcraft_doc::Drawing, e: &Entity, m: &cadcraft_doc::MText) -> Option<Vec<Entity>> {
    let laid = cadcraft_render::layout_mtext_rows_entity(d, m);
    if laid.cut_off {
        return None;
    }
    let (width_factor, oblique) = d.text_style(&m.style).map_or((1.0, 0.0), |s| {
        // As the layout reads it: a file can store one that is no width.
        (if s.width_factor.is_finite() && s.width_factor > 0.0 { s.width_factor } else { 1.0 }, s.oblique)
    });
    // The TEXTs do not keep the MTEXT's xdata (EXPLODE drops it from the pieces of an object): leave
    // it out of the properties each row copies.
    let mut common = e.common.clone();
    common.xdata.clear();
    let texts = laid
        .lines
        .into_iter()
        .zip(laid.line_starts)
        .map(|(value, at)| Entity {
            handle: Handle(0),
            common: common.clone(),
            kind: EntityKind::Text(cadcraft_doc::Text {
                insert: at.to3(m.insert.z),
                align_pt: None,
                height: d.mtext_height(m),
                value,
                rotation: m.rotation,
                width_factor,
                oblique,
                style: m.style.clone(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            }),
        })
        .collect();
    Some(texts)
}

/// The most letters of a text along an arc EXPLODE takes apart, each an object of its own.
const MAX_ARC_LETTERS: usize = 10_000;

/// The letters of a text along an arc, each where it stands: a TEXT, or an MTEXT when the letters
/// have a font of their own, which a TEXT can only take from its style, or the style sets a TEXT
/// downwards; and the lines under and over them, which run on between the letters, as arcs. `None` when it draws nothing, has too many letters, or is of a size or width those
/// objects are not drawn at.
fn explode_arc_text(d: &cadcraft_doc::Drawing, e: &Entity, t: &cadcraft_doc::ArcText) -> Option<Vec<Entity>> {
    let letters = cadcraft_fonts::letters(&t.value);
    // A height up to 1e-9 stands for none in a text, which is then drawn at its style's.
    if letters.len() > MAX_ARC_LETTERS || t.height <= 1e-9 {
        return None;
    }
    let laid = cadcraft_render::arc_text_in(d, t);
    let down = d.text_style(&t.style).is_some_and(|s| s.vertical);
    let switch = (down || cadcraft_render::arc_text_own_font(d, t)).then(|| font_code(&cadcraft_render::arc_text_fonts(d, t), t));
    // The width codes an MTEXT follows.
    if switch.is_some() && !(t.width_factor > 0.01 && t.width_factor < 100.0) {
        return None;
    }
    let oblique = d.text_style(&t.style).map_or(0.0, |s| s.oblique);
    let mut common = e.common.clone();
    common.xdata.clear();
    // The lines of a text are never dashed.
    let lines = cadcraft_doc::Common { linetype: "Continuous".into(), ..common.clone() };
    let pieces: Vec<Entity> = letters
        .iter()
        .zip(&laid.letters)
        .filter(|(l, _)| !l.text.trim().is_empty())
        .map(|(l, place)| {
            let kind = match &switch {
                None => EntityKind::Text(cadcraft_doc::Text {
                    insert: place.at.to3(t.center.z),
                    align_pt: None,
                    height: t.height,
                    value: l.text.clone(),
                    rotation: place.rotation,
                    width_factor: t.width_factor,
                    oblique,
                    style: t.style.clone(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                }),
                Some(font) => {
                    let mut m = cadcraft_doc::MText {
                        insert: place.at.to3(t.center.z),
                        height: t.height,
                        width: 0.0,
                        attach: 7,
                        rotation: place.rotation,
                        style: t.style.clone(),
                        contents: format!("{{{font}{}}}", cadcraft_doc::mtext_literal(&l.text)),
                        line_spacing: 1.0,
                        line_spacing_exact: false,
                        columns: None,
                        background: None,
                    };
                    // Moved so that its baseline, not its corner, starts where the letter's does.
                    if let Some(start) = cadcraft_render::layout_mtext_rows_entity(d, &m).line_starts.first() {
                        m.insert = (place.at + (place.at - *start)).to3(t.center.z);
                    }
                    EntityKind::MText(m)
                }
            };
            Entity { handle: Handle(0), common: common.clone(), kind }
        })
        .chain(laid.rules.iter().filter_map(|r| {
            let (center, radius) = (t.center, r.radius);
            let (start, end) = (norm_angle(r.from), norm_angle(r.from + r.turn));
            // A turn that only rounding keeps from a whole one is one: its two ends could be one point.
            let kind = if r.turn >= TAU - 1e-12 {
                EntityKind::Circle(cadcraft_doc::Circle { center, radius })
            } else if ccw_sweep(start, end) < TAU {
                EntityKind::Arc(cadcraft_doc::Arc { center, radius, start, end })
            } else if r.turn > 0.0 {
                // Too short for the numbers of an arc, which would go all the way round.
                let from = Vec2::polar(center.xy(), radius, r.from);
                let to = from + Vec2::polar(Vec2::ZERO, radius * r.turn, r.from).perp();
                EntityKind::Line(cadcraft_doc::Line { a: from.to3(center.z), b: to.to3(center.z) })
            } else {
                return None;
            };
            Some(Entity { handle: Handle(0), common: lines.clone(), kind })
        }))
        .collect();
    (!pieces.is_empty()).then_some(pieces)
}

/// The MTEXT codes for the font, face and width of a text along an arc drawn with `(font, big font)`.
fn font_code((name, big): &(String, String), t: &cadcraft_doc::ArcText) -> String {
    // A name can't hold what ends or divides the code. The folder of a file is not part of its name.
    let clean = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).trim().replace([';', '|', '{', '}'], "");
    let (mut name, mut big) = (clean(name), clean(big));
    // Between two names a comma divides them; alone, a font can have one in its name.
    if !big.is_empty() {
        name = name.replace(',', "");
        big = big.replace(',', "");
    }
    let shapes = !big.is_empty() || name.to_ascii_lowercase().ends_with(".shx");
    let font = if name.is_empty() {
        String::new()
    } else if shapes {
        format!("\\F{name}{}{big};", if big.is_empty() { "" } else { "," })
    } else {
        format!("\\f{name}|b{}|i{};", u8::from(t.bold), u8::from(t.italic))
    };
    format!("{font}\\W{};", t.width_factor)
}

/// The entities of a boundary's lines and arcs, on the object's layer and style and at its height
/// (0 for a region, which holds none).
fn segment_entities(e: &Entity, segs: impl IntoIterator<Item = Segment>) -> Vec<Entity> {
    let (z, _) = crate::cmd::curves::end_heights(e);
    segs.into_iter()
        .map(|s| {
            let k = match s {
                Segment::Line(l) => EntityKind::Line(cadcraft_doc::Line { a: l.a.to3(z), b: l.b.to3(z) }),
                Segment::Arc { arc: a, .. } => arc_at(&a, z),
            };
            Entity { handle: Handle(0), common: e.common.clone(), kind: k }
        })
        .collect()
}

fn explode_dimension(d: &cadcraft_doc::Drawing, e: &Entity, dm: &cadcraft_doc::Dimension) -> Vec<Entity> {
    // The dimension as drawn: its overrides, DIMSCALE (0 = the drawing's) and text font.
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
    let g = cadcraft_render::dimension_in_space(d, dm, d.space_of(e.handle).is_some_and(|s| s.is_paper()));
    // Each piece in the style colour it is drawn in (DIMCLRD, DIMCLRE, DIMCLRT, DIMTFILLCLR),
    // ByBlock being the dimension's own colour.
    let in_color = |color: cadcraft_doc::color::Color| {
        let color = if color == cadcraft_doc::color::Color::ByBlock { e.common.color } else { color };
        cadcraft_doc::Common { color, ..e.common.clone() }
    };
    let (dim_c, ext_c, text_c) = (in_color(style.dim_line_color), in_color(style.ext_line_color), in_color(style.text_color));
    let line_entity = |(i, l): (usize, &Vec<Vec2>)| {
        let mut common = match g.line_roles.get(i) {
            Some(cadcraft_render::LineRole::Ext) => &ext_c,
            _ => &dim_c,
        }
        .clone();
        // And with the lineweight and linetype it is drawn with, ByBlock being the dimension's own.
        (common.lineweight, common.linetype) = g.line_pen(d, &style, i, (e.common.lineweight, &e.common.linetype));
        if l.len() == 2 {
            Some(Entity { handle: Handle(0), common, kind: line(*l.first()?, *l.get(1)?) })
        } else {
            // The linetype runs along the whole of the run, as the dimension drew it.
            let mut kind = lwpoly(l.iter().map(|p| PolyVertex::new(*p)).collect(), false);
            if let EntityKind::LwPolyline(p) = &mut kind {
                p.plinegen = true;
            }
            Some(Entity { handle: Handle(0), common, kind })
        }
    };
    // The text's marks (arc length symbol, DIMINSPECT frame) go after the text background.
    let text_marks = &g.text_marks;
    let marks = |want: bool| g.lines.iter().enumerate().filter(move |(i, _)| text_marks.contains(i) == want);
    let mut v: Vec<Entity> = marks(false).filter_map(&line_entity).collect();
    for t in &g.fills {
        if let [a, b, c] = t.as_slice() {
            v.push(Entity {
                handle: Handle(0),
                common: dim_c.clone(),
                kind: EntityKind::Solid(cadcraft_doc::Solid { corners: [v3(*a), v3(*b), v3(*c), v3(*c)] }),
            });
        }
    }
    // DIMTFILL 2: the text background as a SOLID in DIMTFILLCLR, over the lines and
    // arrowheads, under the text and its marks (SOLID corners go 1, 2, 4, 3).
    if style.text_fill == 2
        && let [p0, p1, p2, p3] = g.text_fill.as_slice()
    {
        v.push(Entity {
            handle: Handle(0),
            common: in_color(style.text_fill_color),
            kind: EntityKind::Solid(cadcraft_doc::Solid { corners: [v3(*p0), v3(*p1), v3(*p3), v3(*p2)] }),
        });
    }
    v.extend(marks(true).filter_map(&line_entity));
    // The text, and the part after `\X` below the dimension line as an MTEXT of its own, as the
    // dimension's `*D` block has them (#4861). Both are the geometry's MTEXT contents, so they
    // follow what those methods give.
    let above = (!g.value.is_empty()).then(|| (g.mtext_contents(), g.text_pos));
    for (contents, at) in above.into_iter().chain(g.below_contents()) {
        v.push(Entity {
            handle: Handle(0),
            common: text_c.clone(),
            kind: EntityKind::MText(cadcraft_doc::MText {
                insert: v3(at),
                height: g.text_height,
                width: 0.0,
                attach: 5,
                rotation: g.text_angle,
                style: style.text_style.clone(),
                contents,
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            }),
        });
    }
    v
}

/// A multileader as drawn: each leader line (a LINE from two points, otherwise an LWPOLYLINE
/// through its points, or through a spline leader's tessellated curve), its closed arrowhead as a
/// SOLID, the landing line, then the MTEXT or block reference. The leader, arrowhead and landing
/// pieces sit at the landing's elevation; the MTEXT and block reference keep their own. `None`
/// (left whole) when a leader point is off that plane, as the pieces are drawn flat, or when there
/// are no pieces to emit.
fn explode_mleader(e: &Entity, m: &cadcraft_doc::MLeader) -> Option<Vec<Entity>> {
    if !mleader_is_flat(m) {
        return None;
    }
    let z = m.landing.z;
    let piece = |kind| Entity { handle: Handle(0), common: e.common.clone(), kind };
    // `draw_mleader` draws leader and landing paths continuously regardless of entity or layer
    // linetype; attached block content keeps the multileader's own properties.
    let path_common = cadcraft_doc::Common { linetype: "Continuous".into(), ..e.common.clone() };
    let path_piece = |kind| Entity { handle: Handle(0), common: path_common.clone(), kind };
    let line_at = |a: Vec2, b: Vec2| EntityKind::Line(cadcraft_doc::Line { a: a.to3(z), b: b.to3(z) });
    let mut v = Vec::new();
    for pts in m.leader_paths() {
        match pts.as_slice() {
            [a, b] => v.push(path_piece(line_at(*a, *b))),
            [_, _, _, ..] => {
                let vertices = pts.iter().map(|p| PolyVertex::new(*p)).collect();
                let pl = cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: z, plinegen: false };
                v.push(path_piece(EntityKind::LwPolyline(pl)));
            }
            _ => {}
        }
        if let (Some(a), Some(n)) = (pts.first(), pts.get(1))
            && m.arrow_size > 0.0
            && !a.near(*n, 1e-12)
            && let [p0, p1, p2] = cadcraft_render::arrow(*a, (*a - *n).normalized(), m.arrow_size).as_slice()
        {
            v.push(piece(EntityKind::Solid(cadcraft_doc::Solid { corners: [p0.to3(z), p1.to3(z), p2.to3(z), p2.to3(z)] })));
        }
    }
    let content_x = m.text.as_ref().map(|t| t.insert.x).or(m.block.as_ref().map(|b| b.insert.x));
    if let Some(cx) = content_x
        && m.dogleg > 0.0
        && (m.text.is_some() || !m.leaders.is_empty())
    {
        let land = m.landing.xy();
        let dir = if cx >= land.x { 1.0 } else { -1.0 };
        v.push(path_piece(line_at(land, land + Vec2::new(m.dogleg * dir, 0.0))));
    }
    if let Some(t) = &m.text {
        v.push(piece(EntityKind::MText(t.clone())));
    }
    if let Some(b) = &m.block {
        v.push(piece(EntityKind::Insert(b.clone())));
    }
    (!v.is_empty()).then_some(v)
}

/// Every leader point lies at the landing's elevation.
fn mleader_is_flat(m: &cadcraft_doc::MLeader) -> bool {
    let z = m.landing.z;
    m.leaders.iter().flatten().all(|p| (p.z - z).abs() <= 1e-9 * (1.0 + z.abs()))
}

pub(crate) fn explode_kind(d: &cadcraft_doc::Drawing, e: &Entity) -> Option<Vec<Entity>> {
    // An annotative object explodes into plain objects as it draws at the current annotation scale.
    if cadcraft_doc::is_annotative(e) {
        let mut se = match d.anno_draw(e) {
            cadcraft_doc::AnnoDraw::Scaled { factor, by } => d.anno_placed(e, factor, by),
            _ => e.clone(),
        };
        se.common.anno_scales.clear();
        se.common.anno_moves.clear();
        return explode_kind(d, &se);
    }
    match &e.kind {
        EntityKind::LwPolyline(p) => {
            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
            Some(segment_entities(e, pl.segments()))
        }
        EntityKind::Insert(ins) => explode_block_ref(d, e, ins),
        // A helix explodes into its spline (seen from above).
        EntityKind::Helix(h) => Some(vec![Entity { handle: Handle(0), common: e.common.clone(), kind: EntityKind::Spline(h.spline()) }]),
        EntityKind::Polyline3d(p) => {
            // A closed one has a side back to its start, unless its points already end there.
            let closing = p.points.last().copied().zip(p.points.first().copied()).filter(|(a, b)| p.closed && a != b);
            Some(
                p.points
                    .windows(2)
                    .filter_map(|w| Some((*w.first()?, *w.get(1)?)))
                    .chain(closing)
                    .map(|(a, b)| Entity { handle: Handle(0), common: e.common.clone(), kind: EntityKind::Line(cadcraft_doc::Line { a, b }) })
                    .collect(),
            )
        }
        // A polyface mesh explodes into its 3D faces; one without any stays as it is.
        EntityKind::PolyfaceMesh(m) => {
            let faces = m.faces3d();
            (!faces.is_empty())
                .then(|| faces.into_iter().map(|f| Entity { handle: Handle(0), common: e.common.clone(), kind: EntityKind::Face3d(f) }).collect())
        }
        EntityKind::MLine(m) => Some(crate::cmd::draw2::mline::explode(e, m)),
        EntityKind::MText(m) => explode_mtext(d, e, m),
        EntityKind::ArcText(t) => explode_arc_text(d, e, t),
        // A region explodes into its boundary's lines and arcs.
        EntityKind::Region(r) => Some(segment_entities(e, r.segments())),
        EntityKind::Dimension(dm) => Some(explode_dimension(d, e, dm)),
        EntityKind::MLeader(m) => explode_mleader(e, m),
        EntityKind::Tolerance(t) => Some(crate::cmd::tolerance::explode(d, e, t)),
        // A proxy explodes into the picture its file carries, as ordinary objects (the link to the
        // application's own object is gone). Layer 0 and ByBlock in that picture are the proxy's.
        // A view shown in a viewport stays whole: as plain objects it would leave that viewport and
        // show in those of other views (#5428).
        EntityKind::Unknown(u) if !u.graphics.is_empty() && !d.view_is_shown(u) => Some(
            u.graphics
                .iter()
                .map(|g| {
                    let mut ne = g.clone();
                    inherit_from_reference(d, e, &mut ne, true);
                    ne
                })
                .collect(),
        ),
        _ => None,
    }
}

pub(super) fn explode(s: &mut Session, hs: &[Handle]) -> Result<Vec<Handle>> {
    // AutoCAD 2024 refuses a MINSERT grid: "The object is minserted." (Locked ones are left
    // without a word, as `explode_with` leaves them.)
    let d = s.doc()?;
    let grids = hs
        .iter()
        .filter(|h| !crate::cmd::curves::is_locked(s, **h) && d.entity(**h).is_some_and(|e| matches!(&e.kind, EntityKind::Insert(i) if minserted(i))))
        .count();
    // A multileader whose leader leaves its landing's plane is left whole, and said so.
    let spatial = hs
        .iter()
        .filter(|h| {
            !crate::cmd::curves::is_locked(s, **h) && d.entity(**h).is_some_and(|e| matches!(&e.kind, EntityKind::MLeader(m) if !mleader_is_flat(m)))
        })
        .count();
    // A curved spline leader (two or more points before the landing) becomes a polyline through
    // its curve, not a SPLINE: said so.
    let splined = hs
        .iter()
        .filter(|h| {
            !crate::cmd::curves::is_locked(s, **h)
                && d.entity(**h).is_some_and(
                    |e| matches!(&e.kind, EntityKind::MLeader(m) if m.spline && mleader_is_flat(m) && m.leaders.iter().any(|l| l.len() >= 2)),
                )
        })
        .count();
    // A reference with nothing in it but objects that it skews is left whole, and said so.
    let whole = hs.iter().filter(|h| !crate::cmd::curves::is_locked(s, **h) && d.entity(**h).is_some_and(|e| only_skewed(d, e))).count();
    let one = |e: &Entity| !matches!(&e.kind, EntityKind::Insert(i) if minserted(i)) && moves_a_view(d, e);
    let with_views = hs.iter().filter(|h| !crate::cmd::curves::is_locked(s, **h) && d.entity(**h).is_some_and(|e| one(e))).count();
    let shown = |e: &Entity| matches!(&e.kind, EntityKind::Unknown(u) if d.view_is_shown(u));
    let shown_views = hs.iter().any(|h| !crate::cmd::curves::is_locked(s, *h) && d.entity(*h).is_some_and(|e| shown(e)));
    for _ in 0..grids {
        s.echo("The object is minserted.");
    }
    if shown_views {
        s.echo("A drawing view shown in a layout viewport can't be exploded.");
    }
    for _ in 0..with_views {
        s.echo("A block reference that would move a drawing view in it can't be exploded.");
    }
    for _ in 0..spatial {
        s.echo("A multileader with leader points off its landing's plane can't be exploded.");
    }
    for _ in 0..whole {
        s.echo("A block reference holding only references or texts along an arc that its uneven scale skews can't be exploded.");
    }
    for _ in 0..splined {
        s.echo("A spline leader was exploded into a polyline that approximates its curve.");
    }
    // Texts that stay whole (see `explode_mtext` and `explode_arc_text`): said so.
    let d = s.doc()?;
    let stays = |e: &Entity| match e.kind {
        EntityKind::MText(_) => Some("An MTEXT with more text than a layout reads can't be exploded."),
        EntityKind::ArcText(_) => Some(
            "A text along an arc that shows nothing, has too many letters, or has a size or width its letters can't be drawn at can't be exploded.",
        ),
        _ => None,
    };
    let texts: Vec<(Handle, &str)> =
        hs.iter().filter(|h| !crate::cmd::curves::is_locked(s, **h)).filter_map(|h| Some((*h, d.entity(*h).and_then(|e| stays(e))?))).collect();
    let exploded = explode_with(s, hs, explode_kind)?;
    let d = s.doc()?;
    let kept: Vec<&str> = texts.iter().filter(|(h, _)| d.entity(*h).is_some()).map(|(_, why)| *why).collect();
    for why in kept {
        s.echo(why);
    }
    Ok(exploded)
}

/// A block reference with more than one row or column (MINSERT).
fn minserted(i: &cadcraft_doc::Insert) -> bool {
    i.rows > 1 || i.cols > 1
}

/// Replace each of `hs` (off locked layers) by the pieces `pieces` gives for it; objects it gives
/// none for are left alone. EXPLODE, and BURST with its own pieces for block references.
pub(crate) fn explode_with(
    s: &mut Session,
    hs: &[Handle],
    pieces: impl Fn(&cadcraft_doc::Drawing, &Entity) -> Option<Vec<Entity>>,
) -> Result<Vec<Handle>> {
    let space = s.space();
    explode_in(s, &space, hs, pieces)
}

/// [`explode_with`] for objects of `space`, which need not be the one being edited.
fn explode_in(
    s: &mut Session,
    space: &cadcraft_doc::Space,
    hs: &[Handle],
    pieces: impl Fn(&cadcraft_doc::Drawing, &Entity) -> Option<Vec<Entity>>,
) -> Result<Vec<Handle>> {
    let mut out = Vec::new();
    let mut made = SkewedBlocks::default();
    let mut kept = 0;
    for h in hs {
        if crate::cmd::curves::is_locked(s, *h) {
            continue;
        }
        let Some(e) = s.doc()?.entity(*h).map(|e| (**e).clone()) else { continue };
        let Some(mut parts) = pieces(s.doc()?, &e) else { continue };
        // The pieces of an object are new objects: its xdata goes with it. A block reference's
        // pieces are copies of the block's objects and keep theirs.
        let own_pieces = !matches!(e.kind, EntityKind::Insert(_));
        let d = s.doc_mut()?;
        let Some(removed) = d.remove_entity(*h) else { continue };
        if own_pieces {
            parts.iter_mut().for_each(|p| p.common.xdata.clear());
        } else if keep_skewed(d, *h, &mut parts, &mut made) {
            kept += 1;
        }
        out.extend(push_pieces(d, space, parts));
        if !own_pieces && let Some(names) = s.record_names() {
            names.erased(&removed);
        }
    }
    for _ in 0..kept {
        s.echo("Nested block references and texts along an arc that the uneven scale skews were kept together in unnamed blocks.");
    }
    s.set_selection(Vec::new());
    Ok(out)
}

/// Put `pieces`, the placed copies of a block's objects that still have those objects' handles, in
/// `space` with new handles. Dimensions, hatches and room labels follow the pieces their own
/// objects became. Returns the new handles.
pub(crate) fn push_pieces(d: &mut cadcraft_doc::Drawing, space: &cadcraft_doc::Space, mut pieces: Vec<Entity>) -> Vec<Handle> {
    let mut items = Vec::new();
    let mut rest = pieces.as_mut_slice();
    while !rest.is_empty() {
        // An associative array gives its source objects once for each item: each item has its own
        // links. A piece without a handle stands for no object of the block.
        let mut seen = HashSet::new();
        let n = rest.iter().take_while(|p| p.handle == Handle(0) || seen.insert(p.handle)).count();
        let (item, others) = rest.split_at_mut(n);
        items.push(crate::cmd::blocks::renumber(d, item));
        crate::assoc::resnap(d, item);
        rest = others;
    }
    let mut out = Vec::new();
    for mut p in pieces {
        crate::cmd::blocks::roomtag::cut(&mut p);
        out.push(p.handle);
        if let Some(st) = d.space_mut(space) {
            st.push(p);
        }
    }
    // Room labels of a file inserted exploded: its block still has their links. Each item of an
    // array follows its own copies of the outlines.
    for copies in &items {
        crate::cmd::blocks::roomtag::relink(d, copies);
    }
    out
}

pub(super) fn run_explode(s: &mut Session, p: &Value) -> Result<Value> {
    // `proxies`: every proxy of the drawing, with no objects to name.
    if p.get("proxies").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(json!({ "exploded": explode_proxies(s, ProxyAs::Objects)? }));
    }
    let hs = targets(s, p)?;
    let r = explode(s, &hs)?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

/// What a proxy (a custom object's picture) becomes in [`explode_proxies`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProxyAs {
    /// The picture's ordinary objects, as EXPLODE makes them.
    Objects,
    /// One block reference to a block of the picture's objects, `PROXY_<handle>`: the symbol moves
    /// and copies as one object, and EXPLODE takes it apart when needed.
    Blocks,
}

/// Every proxy of the drawing that draws something (a custom object's picture), in model space and
/// in each layout, made into `how`. Returns how many there were; those on a locked layer are left
/// as they are.
pub(crate) fn explode_proxies(s: &mut Session, how: ProxyAs) -> Result<usize> {
    let d = s.doc()?;
    let spaces: Vec<cadcraft_doc::Space> =
        std::iter::once(cadcraft_doc::Space::Model).chain(d.layouts.iter().map(|l| cadcraft_doc::Space::Paper(l.name.clone()))).collect();
    let mut done = 0;
    for space in spaces {
        let hs: Vec<Handle> = s
            .doc()?
            .space(&space)
            // A drawing view has a picture too, but is no proxy (#5428).
            .map(|st| {
                let proxy =
                    |e: &&std::sync::Arc<Entity>| matches!(&e.kind, EntityKind::Unknown(u) if !u.graphics.is_empty() && !u.is_view_reference());
                st.iter().filter(proxy).map(|e| e.handle).collect()
            })
            .unwrap_or_default();
        if hs.is_empty() {
            continue;
        }
        match how {
            ProxyAs::Objects => {
                explode_in(s, &space, &hs, explode_kind)?;
            }
            ProxyAs::Blocks => proxies_to_blocks(s, &space, &hs)?,
        }
        // A locked proxy stays: count what went.
        done += hs.iter().filter(|h| s.doc().is_ok_and(|d| d.entity(**h).is_none())).count();
    }
    Ok(done)
}

/// Replace each proxy of `hs` (off locked layers) by a reference to a new block of its picture.
/// Layer 0 and ByBlock in the picture take the reference's layer and properties: this is how this
/// implementation makes the block behave like the proxy it replaces.
fn proxies_to_blocks(s: &mut Session, space: &cadcraft_doc::Space, hs: &[Handle]) -> Result<()> {
    // Block names in lower case, built once: a drawing with many proxies must not scan every block
    // name again for each one.
    let mut taken: std::collections::HashSet<String> = s.doc()?.blocks.keys().map(|k| k.to_ascii_lowercase()).collect();
    for h in hs {
        if crate::cmd::curves::is_locked(s, *h) {
            continue;
        }
        let Some(e) = s.doc()?.entity(*h).map(|e| (**e).clone()) else { continue };
        let EntityKind::Unknown(u) = &e.kind else { continue };
        if u.graphics.is_empty() {
            continue;
        }
        let d = s.doc_mut()?;
        let mut name = format!("PROXY_{}", h.hex());
        let mut n = 1;
        while taken.contains(&name.to_ascii_lowercase()) {
            n += 1;
            name = format!("PROXY_{}_{n}", h.hex());
        }
        taken.insert(name.to_ascii_lowercase());
        let mut block = cadcraft_doc::Block::new(&name);
        block.description = format!("Picture of a {} object", u.dxf_type);
        // The grip of a reference sits on its insertion point: put it (and the block's base
        // point, so the picture does not move) at the middle of the picture, not at 0,0.
        let mut bounds = cadcraft_geom::Bounds2::EMPTY;
        for g in &u.graphics {
            bounds = bounds.union(&cadcraft_doc::entity_bounds(d, g, 0));
        }
        let anchor = bounds.center();
        block.base = v3(anchor);
        for g in &u.graphics {
            let mut ge = g.clone();
            ge.handle = d.new_handle();
            block.entities.push(ge);
        }
        d.blocks.insert(name.clone(), std::sync::Arc::new(block));
        d.remove_entity(*h);
        let mut common = e.common.clone();
        common.xdata.clear();
        let handle = d.new_handle();
        let insert = cadcraft_doc::Insert { block: name, insert: v3(anchor), ..Default::default() };
        if let Some(st) = d.space_mut(space) {
            st.push(Entity { handle, common, kind: EntityKind::Insert(insert) });
        }
    }
    s.set_selection(Vec::new());
    Ok(())
}
