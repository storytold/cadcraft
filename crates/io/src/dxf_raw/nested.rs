//! The annotation scale contexts of annotative text CADCraft's model leaves alone: TEXT and MTEXT
//! inside block definitions, and attribute definitions wherever they are. (Text in model space
//! and layouts is annotative in the model, see [`crate::dxf_anno`].) Without its contexts and its
//! `AcadAnnotative` xdata AutoCAD no longer takes such text as annotative and shows it at every
//! scale.
//!
//! The contexts are kept raw with the text's extension dictionary, like a block reference's, and
//! the text as read beside them ([`Foreign::texts`]). They are written back as read while the text
//! is as it was read, and follow it otherwise ([`refresh`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, ForeignKey, ForeignObject};
use cadcraft_doc::geom::{Vec2, Vec3, norm_angle};
use cadcraft_doc::{AnnoScale, Attrib, Drawing, Entity, EntityKind, HAlign, Handle, MText, MTextColumns, RawTag, Text};
use craft_dxf::Tag;

use super::{Recs, handle, head, is_default, raw, top_owner, up, written_scale};
use crate::dxf_anno::{by_alignment, mtext_groups, text_groups};

/// Whether `a` and `b` are the same length but for rounding: the Block Editor takes a block's
/// objects to its base point and back.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= (1e-12 * a.abs().max(b.abs())).max(1e-9)
}

/// The texts of `d` whose contexts are kept raw when they have any.
fn texts(d: &Drawing) -> impl Iterator<Item = &Arc<Entity>> {
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
    let placed = spaces.flat_map(|s| s.iter()).filter(|e| matches!(e.kind, EntityKind::AttDef(_)));
    let nested = d.blocks.values().flat_map(|b| b.entities.iter());
    nested.filter(|e| matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_))).chain(placed)
}

/// Whether a text's plane faces up. The points of a context are in its text's plane, and the
/// reader turns text in another plane into text seen from above, which they no longer fit.
fn faces_up(t: &[Tag]) -> bool {
    let normal = |code: i32, default: f64| t.iter().find(|t| t.code == code).map_or(default, Tag::f64);
    normal(210, 0.0) == 0.0 && normal(220, 0.0) == 0.0 && normal(230, 1.0) > 0.0
}

/// The handles of those the file marks annotative: their extension dictionaries keep annotation
/// scale contexts.
pub(super) fn annotative(d: &Drawing, blocks: &Recs, entities: &Recs) -> HashSet<String> {
    let marked: HashSet<Handle> = blocks
        .iter()
        .filter(|(kind, ..)| matches!(*kind, "TEXT" | "MTEXT" | "ATTDEF"))
        .chain(entities.iter().filter(|(kind, ..)| *kind == "ATTDEF"))
        .filter(|(_, _, t)| crate::dxf_read::tables::annotative(t) && faces_up(t))
        .filter_map(|(_, _, t)| handle(&head(t).handle?))
        .collect();
    if marked.is_empty() {
        return HashSet::new();
    }
    texts(d).filter(|e| marked.contains(&e.handle)).map(|e| e.handle.hex()).collect()
}

/// Keep each text of `annotative` whose extension dictionary is kept, as read.
pub(super) fn keep(f: &mut Foreign, d: &Drawing, annotative: &HashSet<String>) {
    if annotative.is_empty() {
        return;
    }
    for e in texts(d).filter(|e| annotative.contains(&e.handle.hex())) {
        if let Some(x) = f.entities.get_mut(&e.handle).filter(|x| x.xdict.is_some()) {
            x.annotative = true;
            f.texts.insert(e.handle, Arc::clone(e));
        }
    }
}

pub(super) fn is_context(kind: &str) -> bool {
    up(kind).ends_with("OBJECTCONTEXTDATA_CLASS")
}

/// Bring the kept contexts of text up to date: those of a text that was moved, turned or resized
/// since it was read go into `contexts` (by handle). Returns the contexts not to write: those
/// whose scale isn't written, and all of a text's when that is its default scale (the text has its
/// size there, and a text context doesn't say its own) or when they don't fit the text any more
/// ([`Edit::of`]).
pub(super) fn refresh(
    f: &Foreign,
    d: &Drawing,
    owners: &HashMap<String, String>,
    roles: &HashMap<ForeignKey, String>,
    contexts: &mut HashMap<String, ForeignObject>,
) -> HashSet<String> {
    let mut dropped = HashSet::new();
    if f.texts.is_empty() {
        return dropped;
    }
    let mut by_text: BTreeMap<Handle, Vec<&ForeignObject>> = BTreeMap::new();
    for o in f.objects.iter().filter(|o| is_context(&o.kind)) {
        let text = top_owner(owners, &o.handle.hex()).and_then(|(_, owner)| handle(&owner));
        if let Some(h) = text.filter(|h| f.texts.contains_key(h)) {
            by_text.entry(h).or_default().push(o);
        }
    }
    let now: HashMap<Handle, &Arc<Entity>> = texts(d).filter(|e| f.texts.contains_key(&e.handle)).map(|e| (e.handle, e)).collect();
    let mut factors: HashMap<String, f64> = HashMap::new();
    for s in d.scales.iter().filter(|s| s.is_valid()) {
        factors.entry(up(&s.name)).or_insert_with(|| AnnoScale::factor(s));
    }
    for (h, list) in &by_text {
        let main = list.iter().find(|o| is_default(o)).or(list.first()).map(|o| o.handle);
        let default = list.iter().find(|o| Some(o.handle) == main).and_then(|o| written_scale(f, roles, o));
        let edit = f.texts.get(h).zip(now.get(h)).and_then(|(then, now)| Edit::of(f, d, then, now));
        let (Some(default), Some(edit)) = (default, edit) else {
            dropped.extend(list.iter().map(|o| o.handle.hex()));
            continue;
        };
        for o in list {
            let Some(scale) = written_scale(f, roles, o) else {
                dropped.insert(o.handle.hex());
                continue;
            };
            if matches!(edit, Edit::None) {
                continue;
            }
            let size = factors.get(&scale).zip(factors.get(&default)).map_or(1.0, |(to, from)| to / from);
            match edit.apply(d, o, size) {
                Some(new) => {
                    contexts.insert(o.handle.hex(), new);
                }
                None if Some(o.handle) == main => {
                    dropped.extend(list.iter().map(|o| o.handle.hex()));
                    break;
                }
                None => {
                    dropped.insert(o.handle.hex());
                }
            }
        }
    }
    dropped
}

/// What was done to a text since it was read.
enum Edit<'a> {
    None,
    /// With the string it draws now, and whether that keeps its start point at the same place from
    /// its alignment point, in text heights.
    Text(&'a Text, (&'a Text, &'a str), bool),
    MText(&'a MText, &'a MText),
}

impl<'a> Edit<'a> {
    /// `None` when the contexts of the text as read don't fit it now: it is of another type or in
    /// another plane, or a changed multiline attribute definition, whose contexts hold an MText's
    /// as well.
    fn of(f: &Foreign, d: &Drawing, then: &'a Entity, now: &'a Entity) -> Option<Edit<'a>> {
        if then.common.extrusion != now.common.extrusion {
            return None;
        }
        // The style can draw another way by now under the same name (STYLE).
        let read = f.text_fits.get(&then.handle).and_then(|texts| texts.first()).map(|(_, style)| style);
        let same_style = |t: &Text| read.is_none_or(|style| crate::dxf_write::draws_as_read(d, &t.style, style));
        match (&then.kind, &now.kind) {
            (EntityKind::Text(a), EntityKind::Text(b)) => Some(Self::text((a, &a.value), (b, &b.value), same_style(b))),
            (EntityKind::MText(a), EntityKind::MText(b)) => Some(Self::mtext(a, b)),
            (EntityKind::AttDef(a), EntityKind::AttDef(b)) => match (&a.multiline, &b.multiline) {
                (None, None) => Some(Self::text((&a.text, drawn(a)), (&b.text, drawn(b)), same_style(&b.text))),
                (Some(x), Some(y)) => {
                    // Its MText places the string: a changed font is no reason to drop them.
                    let text = Self::text((&a.text, ""), (&b.text, ""), true);
                    matches!((text, Self::mtext(&x.mtext, &y.mtext)), (Edit::None, Edit::None)).then_some(Edit::None)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn text((a, was): (&'a Text, &'a str), (b, drawn): (&'a Text, &'a str), same_style: bool) -> Edit<'a> {
        let points = same_point(a.insert, b.insert)
            && match (a.align_pt, b.align_pt) {
                (Some(p), Some(q)) => same_point(p, q),
                (p, q) => p.is_none() && q.is_none(),
            };
        let same = points && turned(a.rotation, b.rotation) == 0.0 && near(a.height, b.height) && (a.halign, a.valign) == (b.halign, b.valign);
        // What a text draws moves its start only where its alignment point places it.
        let same_start = same_style && was == drawn && same_shape(a, b);
        if same && (!by_alignment(b) || same_start) { Edit::None } else { Edit::Text(a, (b, drawn), same_start) }
    }

    fn mtext(a: &'a MText, b: &'a MText) -> Edit<'a> {
        let same = same_point(a.insert, b.insert) && turned(a.rotation, b.rotation) == 0.0 && same_layout(a, b);
        if same { Edit::None } else { Edit::MText(a, b) }
    }

    /// Context `o` after the edit; `None` when it can't follow (it misses a group, or one is no
    /// finite number). `size` is its scale's factor by the default context's, at which the text
    /// itself is.
    fn apply(&self, d: &Drawing, o: &ForeignObject, size: f64) -> Option<ForeignObject> {
        // The text's groups follow the scale's (340), up to the next flag of an attribute
        // definition's context (290).
        let start = o.tags.iter().position(|t| t.code == 340)? + 1;
        let rest = o.tags.get(start..)?;
        let end = start + rest.iter().position(|t| matches!(t.code, 290 | 100 | 101) || t.code >= 1000).unwrap_or(rest.len());
        let old = o.tags.get(start..end)?;
        let new = match self {
            Edit::None => old.to_vec(),
            Edit::Text(then, now, same_start) => text_context(d, old, then, *now, *same_start, size)?,
            Edit::MText(then, now) => mtext_context(d, old, then, now, size)?,
        };
        let mut o = o.clone();
        o.tags.splice(start..end, new);
        Some(o)
    }
}

/// The string an attribute definition draws.
fn drawn(a: &Attrib) -> &str {
    if a.text.value.is_empty() { &a.tag } else { &a.text.value }
}

fn same_point(a: Vec3, b: Vec3) -> bool {
    near(a.x, b.x) && near(a.y, b.y) && near(a.z, b.z)
}

/// The turn from rotation `from` to `to`; 0 when they are the same but for rounding.
fn turned(from: f64, to: f64) -> f64 {
    let turn = to - from;
    if near(turn.sin(), 0.0) && turn.cos() > 0.0 { 0.0 } else { turn }
}

/// Whether two texts of the same string have their start point at the same place from their
/// alignment point, in text heights.
fn same_shape(a: &Text, b: &Text) -> bool {
    let flags = |t: &Text| (t.halign, t.valign, t.backwards, t.upside_down);
    a.style == b.style && flags(a) == flags(b) && near(a.width_factor, b.width_factor) && near(a.oblique, b.oblique)
}

/// Whether two MTexts differ in place, rotation and contents only.
fn same_layout(a: &MText, b: &MText) -> bool {
    let columns = match (&a.columns, &b.columns) {
        (Some(a), Some(b)) => same_columns(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    columns && near(a.width, b.width) && near(a.height, b.height) && a.attach == b.attach
}

fn same_columns(a: &MTextColumns, b: &MTextColumns) -> bool {
    let kind = |c: &MTextColumns| (c.kind, c.count, c.auto_height, c.flow_reversed, c.heights.len());
    let heights = a.heights.iter().zip(&b.heights).all(|(a, b)| near(*a, *b));
    kind(a) == kind(b) && near(a.gutter, b.gutter) && near(a.height, b.height) && heights
}

fn num(tags: &[RawTag], code: i32) -> Option<f64> {
    tags.iter().find(|t| t.code == code).and_then(|t| t.value.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn point(tags: &[RawTag], code: i32) -> Option<Vec2> {
    Some(Vec2::new(num(tags, code)?, num(tags, code + 10)?))
}

/// The factor a text was scaled by about a point; 1 when only its height changed, which leaves it
/// where it is. `other` is the ratio of a length of the text (now by then) that scaling changes and
/// a new height doesn't, when it has one. Without one a text that wasn't moved wasn't scaled.
fn scaled(height: f64, other: Option<f64>, moved: bool) -> f64 {
    let whole = other.map_or(moved, |o| (o - height).abs() <= 1e-6 * height.abs());
    if whole && height.is_finite() { height } else { 1.0 }
}

/// `now` by `then`, two lengths, when there was one.
fn ratio(then: f64, now: f64) -> Option<f64> {
    (then > 1e-9).then_some(now / then)
}

/// The groups of a text's context after the edit, from the text as it is now. Its offset from the
/// text itself (none unless it was moved at its scale alone) turns and grows with the text. It is
/// turned as the context was turned and sized for its scale. `same_start`: see [`Edit::Text`].
fn text_context(d: &Drawing, old: &[RawTag], then: &Text, (now, drawn): (&Text, &str), same_start: bool, size: f64) -> Option<Vec<RawTag>> {
    let anchor = |t: &Text| t.align_pt.filter(|_| by_alignment(t)).unwrap_or(t.insert).xy();
    let (from, to) = (anchor(then), anchor(now));
    let turn = turned(then.rotation, now.rotation);
    // A text without a height of its own draws at its style's.
    let height = d.text_height(now) / d.text_height(then);
    // Aligned and fit text is placed by its start: its length is that of its baseline.
    let length = |t: &Text| match t.align_pt.filter(|_| matches!(t.halign, HAlign::Aligned | HAlign::Fit)) {
        Some(end) => (end - t.insert).xy().len(),
        None => (t.insert.xy() - anchor(t)).len(),
    };
    let offset = ratio(length(then), length(now));
    let grown = scaled(height, offset, !near(from.x, to.x) || !near(from.y, to.y));
    let was = point(old, if by_alignment(then) { 11 } else { 10 })?;
    let at = to + (was - from).rotate(turn) * grown;
    let mut t = now.clone();
    let rotation = if old.iter().any(|t| t.code == 50) { num(old, 50)? } else { 0.0 };
    t.rotation = norm_angle(rotation.to_radians() + turn);
    if by_alignment(now) {
        t.align_pt = Some(at.to3(0.0));
        // Its own start point, by the font AutoCAD placed it with, moves with its size. One at the
        // alignment point is no start point.
        let own = point(old, 10).filter(|p| *p != was && by_alignment(then) && same_start);
        t.insert = if let Some(start) = own {
            (at + (start - was).rotate(turn) * height).to3(0.0)
        } else {
            t.height = d.text_height(now) * size;
            t.insert = at.to3(0.0);
            t.value = drawn.to_string();
            crate::dxf_write::computed_text_insert(d, &t, t.rotation)
        };
    } else {
        // Without a second point some contexts repeat the first one, others have 0,0.
        let repeated = point(old, 11).is_some_and(|p| p != Vec2::ZERO);
        // The baseline of aligned and fit text can be longer at that scale: it changes as the
        // text's own did.
        // Such text always has a second point, so 0,0 is one like any other.
        let two_points = matches!(then.halign, HAlign::Aligned | HAlign::Fit);
        let read = then.align_pt.zip(point(old, 11)).filter(|(_, q)| two_points || !by_alignment(then) && *q != Vec2::ZERO);
        let read = read.map(|(p, q)| (p.xy() - from, q - was));
        let second = now.align_pt.map(|p| {
            let line = p.xy() - to;
            let line = match read.filter(|(a, b)| a.len() > 1e-9 && b.len() > 1e-9) {
                Some((a, b)) => b.rotate(line.angle() - a.angle()) * (line.len() / a.len()),
                None => line.rotate(t.rotation - now.rotation),
            };
            (at + line).to3(0.0)
        });
        (t.insert, t.align_pt) = (at.to3(0.0), second.or(repeated.then(|| at.to3(0.0))));
    }
    groups(|out| text_groups(out, &t))
}

/// The groups of an MText's context after the edit ([`text_context`]). An MText that was only
/// moved or turned keeps the rest of its context: its width at that scale can be its own.
fn mtext_context(d: &Drawing, old: &[RawTag], then: &MText, now: &MText, size: f64) -> Option<Vec<RawTag>> {
    let turn = turned(then.rotation, now.rotation);
    let dir = point(old, 10)?;
    let grown = scaled(d.mtext_height(now) / d.mtext_height(then), ratio(then.width, now.width), !same_point(then.insert, now.insert));
    let at = now.insert.xy() + (point(old, 11)? - then.insert.xy()).rotate(turn) * grown;
    let mut t = now.clone();
    t.height = d.mtext_height(now) * size;
    t.width *= size;
    if let Some(c) = &mut t.columns {
        c.scale(size);
    }
    // The width it has at that scale changes as the text's did.
    if let Some(width) = num(old, 40).filter(|_| then.width > 0.0 && then.columns.is_none() && now.columns.is_none()) {
        t.width = width * (now.width / then.width);
    }
    t.rotation = dir.y.atan2(dir.x) + turn;
    t.insert = at.to3(num(old, 31).unwrap_or(then.insert.z) + now.insert.z - then.insert.z);
    let new = groups(|out| mtext_groups(out, &t))?;
    if !same_layout(then, now) {
        return Some(new);
    }
    let placed = |code: i32| matches!(code, 10 | 20 | 30 | 11 | 21 | 31);
    let value = |code: i32| new.iter().find(|n| n.code == code && placed(code));
    Some(old.iter().map(|t| value(t.code).unwrap_or(t).clone()).collect())
}

/// The raw groups `write` writes; `None` when one of them is no finite number.
fn groups(write: impl FnOnce(&mut Vec<Tag>)) -> Option<Vec<RawTag>> {
    let mut out = Vec::new();
    write(&mut out);
    let out: Vec<RawTag> = out.iter().map(raw).collect();
    out.iter().all(|t| t.value.trim().parse::<f64>().is_ok_and(f64::is_finite)).then_some(out)
}
