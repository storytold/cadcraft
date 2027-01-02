use std::cell::RefCell;
use std::collections::BTreeMap;

use super::ctx::{AssocObj, Ctx};
use super::{
    Attrib, Block, Color, Common, DimKind, DimStyle, Dimension, Drawing, Entity, EntityKind, HAlign, Handle, HashMap, Lineweight, MText, Text,
    Transparency, VAlign, Vec3, Version, W, dxf_ext,
};

/// The most ATTDEF tags the definition indexes on one thread hold in all (a block with none
/// counts as one). An index that fits but would pass this total drops the indexes already
/// stored, then takes their place. A definition with more distinct tags than this is not indexed:
/// its state is remembered as too large, and each read of it scans the definition for the first
/// matching ATTDEF and keeps nothing, so one block cannot grow the cache past the budget, and the
/// written file still takes its properties from the right definition.
const MAX_INDEXED_TAGS: usize = 1 << 18;

/// The most block states remembered as too large to index; past it the list starts again.
const MAX_TOO_LARGE: usize = 1 << 10;

/// For each state of a block definition's entities read on this thread, by its content token
/// ([`cadcraft_doc::EntityStore::content_token`]): the handle of the first ATTDEF of each tag
/// (upper case). A token names one state of one store, so an index is never used for another
/// copy or another edit of the block, and blocks read in turn keep their indexes. A definition
/// past [`MAX_INDEXED_TAGS`] has no entry here.
#[derive(Default)]
struct AttdefIndexes {
    /// Order tags from the drawing so lookup cost does not depend on hash collisions.
    by_store: HashMap<u64, BTreeMap<String, Handle>>,
    /// Tags held in all, for [`MAX_INDEXED_TAGS`].
    tags: usize,
    /// States of definitions with more distinct tags than [`MAX_INDEXED_TAGS`], so a read of one
    /// goes straight to [`scan_attdef`] without building and dropping an index again.
    too_large: std::collections::HashSet<u64>,
}

thread_local! {
    static ATTDEF_INDEXES: RefCell<AttdefIndexes> = RefCell::new(AttdefIndexes::default());
    /// Entities of a block definition examined while matching an attribute to its ATTDEF.
    #[cfg(test)]
    static ATTDEF_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The first ATTDEF of each tag in `block`, by upper-case tag, when there are at most `budget`
/// distinct tags. `None` when another distinct tag would pass `budget`: the partial map is
/// dropped, so a prefix is not stored in place of the definition.
fn attdef_index_within(block: &Block, budget: usize) -> Option<BTreeMap<String, Handle>> {
    let mut by_tag = BTreeMap::new();
    for e in block.entities.iter() {
        count_attdef_visit();
        if let EntityKind::AttDef(ad) = &e.kind {
            let key = ad.tag.to_ascii_uppercase();
            if by_tag.contains_key(&key) {
                continue;
            }
            if by_tag.len() >= budget {
                return None;
            }
            by_tag.insert(key, e.handle);
        }
    }
    Some(by_tag)
}

/// The first ATTDEF of `block` whose tag matches `tag`, ignoring ASCII case: one pass over the
/// definition at most, stopping at the match. Nothing from the scan is stored.
fn scan_attdef(block: &Block, tag: &str) -> Option<Handle> {
    for e in block.entities.iter() {
        count_attdef_visit();
        if let EntityKind::AttDef(ad) = &e.kind
            && ad.tag.eq_ignore_ascii_case(tag)
        {
            return Some(e.handle);
        }
    }
    None
}

/// The definition properties of the first ATTDEF in `block` whose tag matches `tag`, ignoring
/// ASCII case. Each state of a block's entities that fits in [`MAX_INDEXED_TAGS`] is read once
/// on a thread: later attributes, of this reference or another, find their definition in its
/// index. A definition with more distinct tags is not stored: the first read of that state builds
/// at most [`MAX_INDEXED_TAGS`] index entries, then gives up and remembers the state; every read
/// of it scans the definition once at most, stopping at the first match.
pub(super) fn attdef_base<'a>(block: &'a Block, tag: &str) -> Option<&'a Common> {
    let token = block.entities.content_token();
    let want = tag.to_ascii_uppercase();
    let found = ATTDEF_INDEXES
        .try_with(|cell| {
            let Ok(mut ix) = cell.try_borrow_mut() else { return scan_attdef(block, tag) };
            if let Some(by_tag) = ix.by_store.get(&token) {
                return by_tag.get(&want).copied();
            }
            if ix.too_large.contains(&token) {
                return scan_attdef(block, tag);
            }
            let Some(by_tag) = attdef_index_within(block, MAX_INDEXED_TAGS) else {
                if ix.too_large.len() >= MAX_TOO_LARGE {
                    ix.too_large.clear();
                }
                ix.too_large.insert(token);
                return scan_attdef(block, tag);
            };
            let found = by_tag.get(&want).copied();
            let cost = by_tag.len().max(1);
            if ix.tags.saturating_add(cost) > MAX_INDEXED_TAGS {
                ix.by_store.clear();
                ix.tags = 0;
            }
            ix.tags = ix.tags.saturating_add(cost);
            ix.by_store.insert(token, by_tag);
            found
        })
        .unwrap_or_else(|_| scan_attdef(block, tag));
    block.entities.get(found?).map(|e| &e.common)
}

/// One more definition entity examined (counted in tests).
fn count_attdef_visit() {
    #[cfg(test)]
    ATTDEF_VISITS.with(|n| n.set(n.get().saturating_add(1)));
}

/// How many definition entities attribute reads have examined on this thread.
#[cfg(test)]
pub(crate) fn attdef_definition_visits() -> u64 {
    ATTDEF_VISITS.with(std::cell::Cell::get)
}

/// Start a definition-visit count from zero.
#[cfg(test)]
pub(crate) fn reset_attdef_definition_visits() {
    ATTDEF_VISITS.with(|n| n.set(0));
}

/// `AcadAnnotative` xdata marking an annotative style or block.
pub(super) fn annotative_xdata(w: &mut W) {
    w.s(1001, "AcadAnnotative");
    w.s(1000, "AnnotativeData");
    w.s(1002, "{");
    w.i(1070, 1);
    w.i(1070, 1);
    w.s(1002, "}");
}

/// The `ACAD` DSTYLE xdata of a dimension's or a leader's style `overrides`: nothing when none
/// of them can be written.
pub(super) fn dstyle_xdata(w: &mut W, overrides: &serde_json::Map<String, serde_json::Value>, cx: &Ctx) {
    let mut ov = W {
        dwg_text: None,
        t: Vec::new(),
        next: 0,
        used: std::collections::HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    let mut sah = false;
    for (k, v) in overrides {
        let Some(field) = DimStyle::field_name(k) else { continue };
        let Some((code, kind)) = dxf_ext::dim_code(field) else { continue };
        let Some(val) = dxf_ext::canonical(field, v) else { continue };
        let Some(enc) = cx.encode(kind, &val) else { continue };
        sah |= matches!(code, 343 | 344);
        ov.i(1070, i64::from(code));
        ov.dimval(code, enc, true);
    }
    if sah {
        ov.i(1070, i64::from(dxf_ext::DIMSAH));
        ov.i(1070, 1);
    }
    if !ov.t.is_empty() {
        w.s(1001, "ACAD");
        w.s(1000, dxf_ext::DSTYLE_LIST);
        w.s(1002, "{");
        w.xdata(ov.t);
        w.s(1002, "}");
    }
}

/// Override (`ACAD` DSTYLE) and associativity (`CADCRAFT` ASSOC) xdata of a dimension.
pub(super) fn dim_xdata(w: &mut W, dm: &Dimension, cx: &Ctx) {
    dstyle_xdata(w, &dm.overrides, cx);
    let mut ours = Vec::new();
    if matches!(dm.kind, DimKind::ArcLength) {
        ours.extend(dxf_ext::arclen_xdata(dm.p15));
    }
    if !dm.assoc.is_empty() {
        ours.extend(dxf_ext::assoc_xdata(&dm.assoc));
    }
    ours.extend(dxf_ext::marks_xdata(&dm.marks));
    ours.extend(dxf_ext::text_inside_before_xdata(&dm.overrides));
    ours.extend(dxf_ext::true_colors_xdata(&dm.overrides));
    if !ours.is_empty() {
        w.s(1001, dxf_ext::APP);
        w.xdata(ours);
    }
}

/// Group 52 of a linear or aligned dimension with oblique extension lines: their angle less the
/// dimension line's (`base`), in degrees.
pub(super) fn oblique_52(w: &mut W, dm: &Dimension, base: f64) {
    if let Some(a) = dm.marks.oblique.filter(|a| a.is_finite()) {
        w.f(52, cadcraft_geom::norm_angle(a - base).to_degrees());
    }
}

/// An entity's group 440 (DXF Reference): ByBlock is `0x01000000`, a fixed transparency its alpha
/// with the "by alpha" flag `0x02000000` (the alpha mapping layers use). ByLayer writes nothing.
fn transparency_440(t: Transparency) -> Option<i64> {
    match t {
        Transparency::ByLayer => None,
        Transparency::ByBlock => Some(0x0100_0000),
        Transparency::Percent(p) => Some(i64::from(0x0200_0000 | ((100 - u32::from(p.min(90))) * 255 / 100))),
    }
}

pub(super) fn common(w: &mut W, e: &Entity, owner: &str, paper: bool, subclass: &str) {
    common_x(w, e, owner, paper, subclass, None);
}

/// Common entity groups; `assoc` adds the reactor and extension dictionary of a DIMASSOC.
pub(super) fn common_x(w: &mut W, e: &Entity, owner: &str, paper: bool, subclass: &str, assoc: Option<&AssocObj>) {
    w.s(5, e.handle.hex());
    let mut reactors: Vec<String> = assoc.map(|a| a.handle.clone()).into_iter().collect();
    reactors.extend(w.reactors.get(&e.handle).into_iter().flatten().cloned());
    if !reactors.is_empty() {
        let rs: Vec<&str> = reactors.iter().map(String::as_str).collect();
        w.group("ACAD_REACTORS", 330, &rs);
    }
    if let Some(xd) = assoc.map(|a| a.xdict.clone()).or_else(|| w.xdicts.get(&e.handle).cloned()) {
        w.group("ACAD_XDICTIONARY", 360, &[&xd]);
    }
    w.s(330, owner);
    w.s(100, "AcDbEntity");
    if paper {
        w.i(67, 1);
    }
    layer_and_props(w, &e.common, None);
    if (e.common.ltscale - 1.0).abs() > 1e-12 {
        w.f(48, e.common.ltscale);
    }
    if !e.common.visible {
        w.i(60, 1);
    }
    if let Some(v) = transparency_440(e.common.transparency) {
        w.i(440, v);
    }
    // ByBlock is the plot style name type 1 (ByLayer, 0, is the default and left out).
    if e.common.plot_style.trim().eq_ignore_ascii_case("byblock") {
        w.i(380, 1);
    }
    // A named plot style (not ByLayer/ByBlock): its placeholder object.
    if let Some(h) = w.pstyles.get(&e.common.plot_style.trim().to_ascii_uppercase()).cloned() {
        w.s(390, h);
    }
    if !subclass.is_empty() {
        w.s(100, subclass);
    }
}

/// Layer, linetype, colour and lineweight groups (8, 6, 62/420, 370). ByLayer is left out, unless
/// it replaces something else in `base` (an attribute's definition).
pub(super) fn layer_and_props(w: &mut W, c: &Common, base: Option<&Common>) {
    let write = |by_layer: bool, base_by_layer: fn(&Common) -> bool| !by_layer || base.is_some_and(|b| !base_by_layer(b));
    w.s(8, &c.layer);
    if write(c.linetype.eq_ignore_ascii_case("bylayer"), |b| b.linetype.eq_ignore_ascii_case("bylayer")) {
        w.s(6, &c.linetype);
    }
    match c.color {
        Color::ByLayer if write(true, |b| b.color == Color::ByLayer) => w.i(62, 256),
        Color::ByLayer => {}
        Color::True(rgb) => {
            w.i(62, i64::from(cadcraft_color::nearest_aci(rgb)));
            w.i(420, i64::from(rgb.to_u32()));
        }
        c => w.i(62, i64::from(c.to_aci())),
    }
    if write(c.lineweight == Lineweight::ByLayer, |b| b.lineweight == Lineweight::ByLayer) {
        w.i(370, i64::from(c.lineweight.to_dxf()));
    }
}

/// Attribute `a` takes its own properties over its definition's. A layer 0 inherited from the
/// definition takes the reference's layer; an explicit layer 0 stays. Return both properties.
pub(super) fn attrib_common(e: &Entity, a: &Attrib, base: Option<&Common>) -> (Common, Common) {
    let base = base.cloned().unwrap_or_default();
    let mut c = a.props.over(&base);
    if a.props.layer.is_none() && c.layer == "0" {
        c.layer.clone_from(&e.common.layer);
    }
    (c, base)
}

/// MTEXT contents as DXF writes them: encoded ([`encode_contents`]), in 250-character group 3
/// chunks with the rest in group 1.
///
/// [`encode_contents`]: crate::dxf_read::mtext_dxf::encode_contents
pub(super) fn contents_tags(w: &mut W, contents: &str) {
    let chunks = contents_chunks(&crate::dxf_read::mtext_dxf::encode_contents(contents));
    let n = chunks.len();
    for (i, c) in chunks.into_iter().enumerate() {
        w.s(if i + 1 == n { 1 } else { 3 }, c);
    }
    if n == 0 {
        w.s(1, "");
    }
}

/// Encoded contents cut into chunks of at most 250 characters. A chunk never ends on a caret:
/// every caret in encoded contents starts a pair (`^ `, `^I`, `^J`), and a reader that decodes
/// each group on its own (the DWG bridge does) would read a pair cut in two as the literal text
/// `^` and `J`.
fn contents_chunks(encoded: &str) -> Vec<String> {
    const MAX: usize = 250;
    let chars: Vec<char> = encoded.chars().collect();
    let mut out = Vec::with_capacity(chars.len() / MAX + 1);
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + MAX).min(chars.len());
        // Step back over carets, but never to an empty chunk.
        while end < chars.len() && end - start > 1 && chars.get(end - 1) == Some(&'^') {
            end -= 1;
        }
        out.push(chars.get(start..end).unwrap_or_default().iter().collect());
        start = end;
    }
    out
}

/// The background mask and text frame of multiline text (groups 90, 63/421 and 45), an MTEXT entity's or a
/// multiline attribute's.
pub(super) fn background_tags(w: &mut W, t: &MText) {
    // Why: Strict DXF parsers (e.g. AutoCAD 2027) reject conditional MTEXT background tags
    // (63/421/45) when group 90 disables the mask or color bit; emit only tags active for
    // the current bitmask. Group 45 sizes a frame too.
    let Some(bg) = &t.background else { return };
    let mask = bg.mask & 0x13;
    if mask == 0 {
        return;
    }
    w.i(90, i64::from(mask));
    let uses_window_bg = (mask & 2) != 0;
    // A frame alone has no fill colour.
    if mask & 3 != 0
        && !uses_window_bg
        && let Some(c) = bg.color
    {
        match c {
            Color::True(rgb) => {
                w.i(63, i64::from(cadcraft_color::nearest_aci(rgb)));
                w.i(421, i64::from(rgb.to_u32()));
            }
            c => w.i(63, i64::from(c.to_aci())),
        }
    }
    let scale = if bg.scale.is_finite() { bg.scale.clamp(1.0, 5.0) } else { 1.5 };
    // Whether every strict parser takes 45 with a frame alone isn't known: leave the default unsaid.
    if mask & 3 != 0 || scale != 1.5 {
        w.f(45, scale);
    }
}

/// A multiline attribute's groups after its own (DXF 2007 and later): attribute type 2 (ATTRIB)
/// or 4 (ATTDEF), its alignment point, then its text as embedded MTEXT (`101 Embedded Object`).
/// Only what differs from unrotated text goes in the embedded object, as AutoCAD writes it.
pub(super) fn multiline_tags(w: &mut W, a: &Attrib, attdef: bool) {
    let Some(m) = a.multiline_text() else { return };
    w.i(71, if attdef { 4 } else { 2 });
    w.i(72, if attdef { 0 } else { 1 });
    // The point as read while the attribute is unchanged (#4174).
    let read = a.single_line_as_read().and_then(|s| s.align);
    w.p(11, read.unwrap_or(a.text.align_pt.unwrap_or(a.text.insert)));
    w.s(101, "Embedded Object");
    w.p(10, m.insert);
    w.f(40, m.height);
    w.f(41, m.width);
    w.f(46, 0.0);
    w.i(71, i64::from(m.attach));
    w.i(72, 5);
    contents_tags(w, &m.contents);
    w.s(7, &m.style);
    if m.rotation != 0.0 {
        w.p(11, Vec3::new(m.rotation.cos(), m.rotation.sin(), 0.0));
    }
    w.i(73, if m.line_spacing_exact { 2 } else { 1 });
    w.f(44, m.line_spacing);
    background_tags(w, &m);
}

/// ATTRIB/ATTDEF flags (group 70): 1 invisible, 2 constant, 4 verify, 8 preset.
fn attrib_flags(a: &Attrib) -> i64 {
    i64::from(a.invisible) | if a.constant { 2 } else { 0 } | if a.modes.verify { 4 } else { 0 } | if a.modes.preset { 8 } else { 0 }
}

/// A TEXT's groups, or an attribute's (`attrib`, in a file of version `target`) with its
/// subclass: the subclass version (`280 0`, 2010 and later), prompt, tag, flags and alignment,
/// then Lock position (`280`, 2007 and later; readers take the 280 after the tag as it).
/// The insertion point (group 10) to write for `t`. A justified text is placed by its alignment
/// point (group 11), and its insertion point is the start of its baseline, which AutoCAD reads
/// from DWG as is (it recomputes it only for DXF): writing the alignment point there drew centred
/// and right-aligned text from the wrong end in AutoCAD (#1050).
///
/// The stored point is kept when it is close to where CADCraft's font puts the baseline start:
/// then it is AutoCAD's own (exact for its fonts). It is replaced when it is clearly stale: the
/// alignment point itself (text made here) or a text whose length changed since. Close means
/// along the baseline within a tenth of the text's width plus half its height (AutoCAD's fonts,
/// or the ones CADCraft substitutes for them, differ most in width, and most on short texts) and
/// across it within a fifth of its height: Left Middle and Left Bottom text made here, whose
/// alignment point is only half or a third of a height from the baseline start, must not pass
/// for AutoCAD's.
///
/// That distance is a guess at whether the text changed, for a text nothing else is known about.
/// For a text read from a file, `since_read` says it ([`changed_since_read`]): one that has
/// changed in anything that places it gets the computed point whatever the distance, as a string
/// a letter longer moves the baseline start by less than the tolerance (#3729); one that has not
/// keeps its stored point whatever the distance, as an empty attribute, or a text in a font
/// CADCraft lacks, is measured far from where its own program put it.
fn text_insert(d: &Drawing, t: &Text, since_read: Option<bool>, rotation: f64) -> Vec3 {
    let computed = computed_text_insert(d, t, rotation);
    // At the alignment point no text that draws something starts its baseline, and so close a
    // point says nothing of a change of height either.
    if since_read == Some(true) || at_alignment(t) {
        return computed;
    }
    if since_read == Some(false) && t.insert.x.is_finite() && t.insert.y.is_finite() {
        return t.insert;
    }
    let h = t.height.abs();
    let off = (t.insert.xy() - computed.xy()).rotate(-rotation);
    let close = if t.value.contains('\n') {
        // A multiline attribute's lines are placed by its embedded MTEXT: a one-line baseline
        // start says little about them, so only the distance counts.
        let width = t.align_pt.map_or(0.0, |a| 2.0 * a.xy().dist(computed.xy()));
        off.len() <= 0.1 * width + 0.5 * h
    } else {
        let width = cadcraft_fonts::line_width(&t.value, h, t.width_factor.abs());
        off.x.abs() <= 0.1 * width + 0.5 * h && off.y.abs() <= 0.2 * h
    };
    if close { t.insert } else { computed }
}

/// Whether `t` is stored at its alignment point, to within a millionth of its height.
fn at_alignment(t: &Text) -> bool {
    t.align_pt.is_some_and(|a| a.xy().dist(t.insert.xy()) <= 1e-6 * t.height.abs().max(0.0))
}

fn computed_text_insert(d: &Drawing, t: &Text, rotation: f64) -> Vec3 {
    let justified = !matches!((t.halign, t.valign), (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _));
    let Some(a) = t.align_pt.filter(|_| justified) else { return t.insert };
    let ts = d.text_style(&t.style).cloned().unwrap_or_default();
    let (h, v) = cadcraft_render::text_align(t.halign, t.valign);
    let p = cadcraft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: Some(a.xy()),
        height: d.text_height(t),
        rotation,
        width_factor: t.width_factor,
        oblique: t.oblique,
        h,
        v,
        // The text's own flags, as it's drawn and as group 71 says.
        backwards: t.backwards,
        upside_down: t.upside_down,
    };
    let q = cadcraft_fonts::baseline_start(&cadcraft_render::style_font(&ts), &t.value, &p);
    // Justification recalculates the baseline in XY; group 10 keeps its own elevation.
    if q.is_finite() { Vec3::new(q.x, q.y, t.insert.z) } else { t.insert }
}

/// Whether justified text `t` (attribute `source.1` of entity `source.0`, or its only text) was
/// read from a file and has changed since in what places its baseline start relative to its
/// alignment point: its string, style, justification, size, width factor, obliquing or flags.
/// Moving, rotating or scaling it as a whole moves the stored point with it and is no change.
/// `None` for a text of an entity with no read-time record: one made here, or a copy that was
/// not given its original's (COPY, the other copying transforms and the clipboard give it).
/// Nothing is known of it.
///
/// An attribute is looked for among the records [`records_near`] gives: it is unchanged when it
/// is as one of them was read. That is sound whichever record it is: a record that agrees in all
/// of this describes a text whose stored start is right for this one.
fn changed_since_read(d: &Drawing, t: &Text, source: (cadcraft_doc::Handle, usize)) -> Option<bool> {
    Some(!records_near(d, source)?.any(|(original, style)| as_read(d, t, original, style)))
}

/// The read-time records that may be the one of text `source.1` of entity `source.0`; `None`
/// for an entity with no record. The records of an INSERT are in the order its attributes were
/// read in, and removing an attribute moves the later ones up. So the record at the text's own
/// position comes first and then those around it, nearest first.
fn records_near(
    d: &Drawing,
    source: (cadcraft_doc::Handle, usize),
) -> Option<impl Iterator<Item = &(Text, std::sync::Arc<cadcraft_doc::TextStyle>)>> {
    let texts = d.foreign.text_fits.get(&source.0)?;
    let around = (1..=MAX_MOVED_ATTRIBS).flat_map(move |k| [source.1.checked_sub(k), source.1.checked_add(k)]).flatten();
    Some(std::iter::once(source.1).chain(around).filter_map(|i| texts.get(i)))
}

/// How far from its position an attribute's read-time record is looked for: the attributes
/// removed before it, or added. Further off it counts as changed, and its start is computed.
const MAX_MOVED_ATTRIBS: usize = 64;

/// Whether the text style `name` still draws its texts as `read`, the style it was then, does. The
/// height last used with the style is no part of that: it is only offered for the next text.
fn draws_as_read(d: &Drawing, name: &str, read: &cadcraft_doc::TextStyle) -> bool {
    let default = cadcraft_doc::TextStyle::default();
    let now = d.text_style(name).unwrap_or(&default);
    now == read || *now == cadcraft_doc::TextStyle { last_height: now.last_height, ..read.clone() }
}

/// Whether `t` is as `original` was read, with the text style `style` it had then, in what
/// places its baseline start relative to its alignment point ([`changed_since_read`]).
fn as_read(d: &Drawing, t: &Text, original: &Text, style: &cadcraft_doc::TextStyle) -> bool {
    // The stored start relative to the alignment point, along and across the baseline, in heights.
    let local = |t: &Text| {
        let a = t.align_pt?;
        let h = t.height.abs();
        let off = (t.insert.xy() - a.xy()).rotate(-t.rotation) / h;
        (h > 0.0 && off.x.is_finite() && off.y.is_finite()).then_some(off)
    };
    let same_offset = match (local(original), local(t)) {
        (Some(a), Some(b)) => (a - b).len() <= 1e-6 * a.len().max(b.len()),
        _ => false,
    };
    same_offset
        && original.value == t.value
        && original.style == t.style
        && draws_as_read(d, &t.style, style)
        && original.halign == t.halign
        && original.valign == t.valign
        && relative_match(original.width_factor, t.width_factor)
        && original.oblique == t.oblique
        && original.backwards == t.backwards
        && original.upside_down == t.upside_down
}

fn relative_match(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

// A fitted dimension depends on the point distance, independently of position and direction.
fn imported_fit_scale(original: &Text, current: &Text) -> Option<f64> {
    let (Some(first), Some(second)) = (original.align_pt, current.align_pt) else {
        return None;
    };
    let before = original.insert.xy().dist(first.xy());
    let after = current.insert.xy().dist(second.xy());
    if !before.is_finite() || !after.is_finite() || before <= 0.0 || after <= 0.0 {
        return None;
    }
    if relative_match(before, after) {
        return Some(1.0);
    }
    let scale = after / before;
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// The height Aligned or Fit text `t` has by the measurements of the file it was read from, if
/// it is as `original` was read, with the text style `style` it had then, in what the fitting
/// depends on: its string, style, justification, obliquing and width factor, and for Fit its
/// height. The distance between its two points may differ; the height goes with it.
fn imported_fit_height(d: &Drawing, t: &Text, original: &Text, style: &cadcraft_doc::TextStyle) -> Option<f64> {
    let scale = imported_fit_scale(original, t)?;
    let same = original.value == t.value
        && original.style == t.style
        && draws_as_read(d, &t.style, style)
        && original.halign == t.halign
        && original.valign == t.valign
        && original.oblique == t.oblique
        && original.width_factor == t.width_factor
        && (t.halign != HAlign::Fit || relative_match(t.height, original.height * scale));
    same.then_some(original.height * scale)
}

/// Resolve only an emitted record's DWG anchor; do not mutate the drawing or DXF's optional
/// point. Aligned/Fit need an authored endpoint: inventing one changes subsequent value edits.
/// An error names `handle`, the object to correct: for an attribute, its block reference.
fn dwg_alignment_point(t: &Text, handle: cadcraft_doc::Handle) -> crate::Result<Option<Vec3>> {
    if t.align_pt.is_some() || (t.halign == HAlign::Left && t.valign == VAlign::Baseline) {
        return Ok(t.align_pt);
    }
    if matches!(t.halign, HAlign::Aligned | HAlign::Fit) {
        return Err(crate::IoError::Format(format!("DWG export: {:?} text requires a second alignment point (handle {})", t.halign, handle.hex())));
    }
    if !t.insert.x.is_finite() || !t.insert.y.is_finite() || !t.insert.z.is_finite() {
        return Err(crate::IoError::Format(format!("DWG export: implicit text alignment point must be finite (handle {})", handle.hex())));
    }
    Ok(Some(t.insert))
}

/// `t` as this output writes it: for a DWG, with its implicit anchor made explicit before anything
/// is measured from it, so that its baseline start, and whether it is as it was read, are judged
/// by the point the DWG holds. `None` once a DWG can't hold a text: the first error is kept in
/// [`W::dwg_text`] and nothing more is written of any text.
fn anchored<'t>(w: &mut W, t: &'t Text, handle: cadcraft_doc::Handle) -> Option<std::borrow::Cow<'t, Text>> {
    use std::borrow::Cow;
    let Some(result) = w.dwg_text.as_deref_mut() else { return Some(Cow::Borrowed(t)) };
    if result.is_err() {
        return None;
    }
    match dwg_alignment_point(t, handle) {
        Ok(align_pt) if t.align_pt.is_none() && align_pt.is_some() => Some(Cow::Owned(Text { align_pt, ..t.clone() })),
        Ok(_) => Some(Cow::Borrowed(t)),
        Err(error) => {
            *result = Err(error);
            None
        }
    }
}

/// `attdef_prompt` is `Some` for an ATTDEF (its prompt, which may be empty) and `None` for an ATTRIB.
pub(super) fn text_tags(
    w: &mut W,
    d: &Drawing,
    t: &Text,
    attrib: Option<(&Attrib, Version)>,
    attdef_prompt: Option<&str>,
    source: (cadcraft_doc::Handle, usize),
    layout_orientation: bool,
) {
    let Some(t) = anchored(w, t, source.0) else { return };
    let t = t.as_ref();
    // Standalone TEXT the layout orientation turns is drawn unrotated, so its
    // computed baseline follows that rotation; attributes and definitions keep
    // their stored rotation, as the renderer draws them. Group 50 below still
    // writes the stored rotation.
    let rotation = if attrib.is_none() && attdef_prompt.is_none() && layout_orientation { 0.0 } else { t.rotation };
    let fitted;
    let t = if matches!(t.halign, HAlign::Aligned | HAlign::Fit) {
        let mut resolved = t.clone();
        // Imported dimensions use the originating font's measurements. A substituted font
        // must not replace them while the fitting inputs still match the read-time snapshot.
        // The record at the text's own position is its own while no attribute before it was
        // removed or added, so one that fits it gives the height, scaled where the two points
        // were moved. Only when that record is another text's are those around it looked at
        // ([`records_near`]): first for one this text is exactly as, with its two points as far
        // apart and at the same height, then for one that fits it at another distance.
        type Record = (Text, std::sync::Arc<cadcraft_doc::TextStyle>);
        let height_from = |(original, style): &Record| imported_fit_height(d, t, original, style);
        let as_now = |(original, _): &&Record| {
            relative_match(original.height, t.height) && imported_fit_scale(original, t).is_some_and(|scale| relative_match(scale, 1.0))
        };
        let own = d.foreign.text_fits.get(&source.0).and_then(|texts| texts.get(source.1)).and_then(height_from);
        let around = |unchanged: bool| records_near(d, source)?.filter(|record| !unchanged || as_now(record)).find_map(height_from);
        let read_height = own.or_else(|| around(true)).or_else(|| around(false));
        if let Some(height) = read_height {
            if t.halign == HAlign::Aligned && !t.value.is_empty() {
                resolved.height = height;
            }
            if let Some(second) = t.align_pt {
                let distance = t.insert.xy().dist(second.xy());
                if distance.is_finite() && distance > 1e-12 {
                    resolved.rotation = t.insert.xy().angle_to(second.xy());
                }
            }
        } else {
            resolved = cadcraft_render::fitted_text_entity(d, t, &t.value);
        }
        fitted = resolved;
        &fitted
    } else {
        t
    };
    let attdef = attdef_prompt.is_some();
    // An attribute definition with no default value is drawn as its tag, whatever its prompt: the
    // baseline start AutoCAD stored is judged against the tag's width too. A stored point that is
    // close to the empty text's own start is kept as it is, so the font's width of the tag never
    // moves it.
    // Its tag is then part of what was read: a new tag is a change, like a new string.
    let drawn_tag = attrib.filter(|_| attdef && t.value.is_empty()).map(|(a, _)| a.tag.as_str());
    let new_tag = drawn_tag.is_some() && drawn_tag != d.foreign.text_fit_tags.get(&source.0).map(String::as_str);
    // Stored at its alignment point, it is no further from it at another height or angle, so the
    // two are compared themselves: there a new one is a change as well. Turning or scaling the
    // whole definition can't be told from that at this point, and the tag's start is right for both.
    let reshaped = drawn_tag.is_some()
        && at_alignment(t)
        && d.foreign
            .text_fits
            .get(&source.0)
            .and_then(|texts| texts.get(source.1))
            .is_some_and(|(original, _)| !relative_match(original.height, t.height) || !relative_match(original.rotation, t.rotation));
    let since_read = changed_since_read(d, t, source).map(|changed| changed || new_tag || reshaped);
    // An attribute or text with no string draws nothing, so nothing of it is drawn from the wrong
    // end: untouched, it keeps its stored point even where that is its alignment point.
    let draws_nothing = t.value.is_empty() && !attdef;
    let own = if draws_nothing && since_read == Some(false) && t.insert.x.is_finite() && t.insert.y.is_finite() {
        t.insert
    } else {
        text_insert(d, t, since_read, rotation)
    };
    // A definition with no default value is drawn as its tag, so its baseline is
    // judged from the tag wherever its point was stored — also at the empty
    // text's own start, which for centred or right-justified text is the
    // alignment point. An unchanged read definition keeps its stored point
    // through `text_insert`'s since-read path, as for any text.
    let insert = match attrib {
        // An unchanged read definition keeps its stored point even at the
        // alignment point (the at-alignment shortcut in text_insert would
        // otherwise shift it by half the tag's width).
        Some((a, _)) if attdef && t.value.is_empty() => {
            if since_read == Some(false) && t.insert.x.is_finite() && t.insert.y.is_finite() {
                t.insert
            } else {
                text_insert(d, &Text { value: a.tag.clone(), ..t.clone() }, since_read, rotation)
            }
        }
        _ => own,
    };
    w.p(10, insert);
    w.f(40, t.height);
    // A multiline attribute (2007 and later) keeps the string it was read with while unchanged:
    // AutoCAD's first line, not the whole value (#4174).
    let read_line = attrib.filter(|(_, v)| *v >= Version::R2007).and_then(|(a, _)| a.single_line_as_read());
    w.s(1, crate::dxf_read::mtext_dxf::encode_line(read_line.map_or(&t.value, |s| &s.line)));
    if t.rotation != 0.0 {
        w.f(50, t.rotation.to_degrees());
    }
    if (t.width_factor - 1.0).abs() > 1e-12 {
        w.f(41, t.width_factor);
    }
    if t.oblique != 0.0 {
        w.f(51, t.oblique.to_degrees());
    }
    w.s(7, &t.style);
    // Text generation flags: 2 backwards, 4 upside down.
    let generation = if t.backwards { 2 } else { 0 } | if t.upside_down { 4 } else { 0 };
    if generation != 0 {
        w.i(71, generation);
    }
    let h = match t.halign {
        HAlign::Left => 0,
        HAlign::Center => 1,
        HAlign::Right => 2,
        HAlign::Aligned => 3,
        HAlign::Middle => 4,
        HAlign::Fit => 5,
    };
    let v = match t.valign {
        VAlign::Baseline => 0,
        VAlign::Bottom => 1,
        VAlign::Middle => 2,
        VAlign::Top => 3,
    };
    if h != 0 {
        w.i(72, h);
    }
    if let Some(a) = t.align_pt {
        w.p(11, a);
    }
    match attrib {
        Some((a, target)) => {
            w.s(100, if attdef { "AcDbAttributeDefinition" } else { "AcDbAttribute" });
            if target >= Version::R2010 {
                w.i(280, 0);
            }
            if let Some(prompt) = attdef_prompt {
                w.s(3, crate::dxf_read::mtext_dxf::encode_line(prompt));
            }
            w.s(2, &a.tag);
            w.i(70, attrib_flags(a));
            if a.modes.field_length != 0 {
                w.i(73, i64::from(a.modes.field_length));
            }
            if v != 0 {
                w.i(74, v);
            }
            if target >= Version::R2007 {
                w.i(280, i64::from(a.modes.lock_position));
            }
        }
        None => {
            w.s(100, "AcDbText");
            if v != 0 {
                w.i(73, v);
            }
        }
    }
}

#[cfg(test)]
mod contents_chunk_tests {
    use super::contents_chunks;

    fn check(encoded: &str) -> Vec<String> {
        let chunks = contents_chunks(encoded);
        assert_eq!(chunks.concat(), encoded, "the chunks join back to the contents");
        for c in &chunks {
            assert!(c.chars().count() <= 250, "a chunk holds at most 250 characters");
            assert!(!c.is_empty());
        }
        for c in chunks.iter().take(chunks.len().saturating_sub(1)) {
            assert!(!c.ends_with('^'), "a caret pair is never cut: {c:?}");
        }
        chunks
    }

    #[test]
    fn a_caret_pair_at_the_cut_moves_to_the_next_chunk() {
        for pair in ["^J", "^I", "^ "] {
            let encoded = format!("{}{pair}B", "A".repeat(249));
            let chunks = check(&encoded);
            assert_eq!(chunks.len(), 2);
            assert_eq!(chunks.get(1).map(String::as_str), Some(format!("{pair}B").as_str()));
        }
    }

    #[test]
    fn chunks_without_a_caret_at_the_cut_are_unchanged() {
        let encoded = "A".repeat(600);
        let lens: Vec<usize> = check(&encoded).iter().map(|c| c.chars().count()).collect();
        assert_eq!(lens, [250, 250, 100]);
        assert!(check("").is_empty());
        assert_eq!(check("A^JB"), ["A^JB"]);
    }

    #[test]
    fn runs_of_caret_pairs_are_never_cut() {
        for lead in 0..4 {
            let encoded = format!("{}{}", "A".repeat(lead), "^J".repeat(400));
            check(&encoded);
        }
        // Multi-byte characters count as one each.
        check(&format!("{}^J", "é".repeat(249)));
    }
}
