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
use cadcraft_doc::geom::{Vec2, Vec3};
use cadcraft_doc::{AnnoScale, Drawing, Entity, EntityKind, Handle, MText, RawTag, Text};
use craft_dxf::Tag;

use super::{Recs, handle, head, is_default, raw, top_owner, up, written_scale};
use crate::dxf_anno::{by_alignment, mtext_groups, text_groups};

/// How far a text's point may be from where it was read and still be there: the Block Editor
/// takes a block's objects to its base point and back.
const SAME: f64 = 1e-9;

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
        .chain(entities)
        .filter(|(kind, _, t)| matches!(*kind, "TEXT" | "MTEXT" | "ATTDEF") && crate::dxf_read::tables::annotative(t) && faces_up(t))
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
    let factor = |name: &str| d.scales.iter().find(|s| s.is_valid() && up(&s.name) == name).map(AnnoScale::factor);
    for (h, list) in &by_text {
        let default = list.iter().find(|o| is_default(o)).or(list.first()).and_then(|o| written_scale(f, roles, o));
        let edit = f.texts.get(h).zip(now.get(h)).and_then(|(then, now)| Edit::of(then, now));
        let (Some(default), Some(edit)) = (default, edit) else {
            dropped.extend(list.iter().map(|o| o.handle.hex()));
            continue;
        };
        for o in list {
            let Some(scale) = written_scale(f, roles, o) else {
                dropped.insert(o.handle.hex());
                continue;
            };
            let size = factor(&scale).zip(factor(&default)).map_or(1.0, |(to, from)| to / from);
            if let Some(new) = edit.apply(o, size) {
                contexts.insert(o.handle.hex(), new);
            }
        }
    }
    dropped
}

/// What was done to a text since it was read.
enum Edit<'a> {
    None,
    Text(&'a Text, &'a Text),
    MText(&'a MText, &'a MText),
}

impl<'a> Edit<'a> {
    /// `None` when the contexts of the text as read don't fit it now: it is of another type or in
    /// another plane, or a changed multiline attribute definition, whose contexts hold an MText's
    /// as well.
    fn of(then: &'a Entity, now: &'a Entity) -> Option<Edit<'a>> {
        if then.common.extrusion != now.common.extrusion {
            return None;
        }
        match (&then.kind, &now.kind) {
            (EntityKind::Text(a), EntityKind::Text(b)) => Some(Self::text(a, b)),
            (EntityKind::MText(a), EntityKind::MText(b)) => Some(Self::mtext(a, b)),
            (EntityKind::AttDef(a), EntityKind::AttDef(b)) => match (&a.multiline, &b.multiline) {
                (None, None) => Some(Self::text(&a.text, &b.text)),
                (Some(x), Some(y)) => {
                    let same = matches!((Self::text(&a.text, &b.text), Self::mtext(&x.mtext, &y.mtext)), (Edit::None, Edit::None));
                    same.then_some(Edit::None)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn text(a: &'a Text, b: &'a Text) -> Edit<'a> {
        let points = same_point(a.insert, b.insert)
            && match (a.align_pt, b.align_pt) {
                (Some(p), Some(q)) => same_point(p, q),
                (p, q) => p.is_none() && q.is_none(),
            };
        let same = points && a.rotation == b.rotation && a.height == b.height && (a.halign, a.valign) == (b.halign, b.valign);
        if same { Edit::None } else { Edit::Text(a, b) }
    }

    fn mtext(a: &'a MText, b: &'a MText) -> Edit<'a> {
        let same = same_point(a.insert, b.insert) && a.rotation == b.rotation && same_layout(a, b);
        if same { Edit::None } else { Edit::MText(a, b) }
    }

    /// Context `o` after the edit; `None` when it stays as it was read. `size` is its scale's
    /// factor by the default context's, at which the text itself is.
    fn apply(&self, o: &ForeignObject, size: f64) -> Option<ForeignObject> {
        // The text's groups follow the scale's (340), up to the next flag of an attribute
        // definition's context (290).
        let start = o.tags.iter().position(|t| t.code == 340)? + 1;
        let rest = o.tags.get(start..)?;
        let end = start + rest.iter().position(|t| matches!(t.code, 290 | 100 | 101) || t.code >= 1000).unwrap_or(rest.len());
        let old = o.tags.get(start..end)?;
        let new = match self {
            Edit::None => return None,
            Edit::Text(then, now) => text_context(old, then, now, size)?,
            Edit::MText(then, now) => mtext_context(old, then, now, size)?,
        };
        let mut o = o.clone();
        o.tags.splice(start..end, new);
        Some(o)
    }
}

fn same_point(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < SAME
}

/// Whether two MTexts differ in place, rotation and contents only.
fn same_layout(a: &MText, b: &MText) -> bool {
    a.width == b.width && a.height == b.height && a.attach == b.attach && a.columns == b.columns
}

fn num(tags: &[RawTag], code: i32) -> Option<f64> {
    tags.iter().find(|t| t.code == code).and_then(|t| t.value.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn point(tags: &[RawTag], code: i32) -> Option<Vec2> {
    Some(Vec2::new(num(tags, code)?, num(tags, code + 10)?))
}

/// Where a context's text is after the edit: its offset from the text itself (none unless it was
/// moved at its scale alone) turns with the text, and grows with it when the edit scaled the text
/// about a point (a new height alone leaves the text where it is).
fn follow(was: Vec2, (from, to): (Vec2, Vec2), turn: f64, grown: f64) -> Vec2 {
    let grown = if (to - from).len() < SAME || !grown.is_finite() { 1.0 } else { grown };
    to + (was - from).rotate(turn) * grown
}

/// The groups of a text's context after the edit, from the text as it is now: placed by the
/// context's own point, turned as the context was turned and sized for its scale.
fn text_context(old: &[RawTag], then: &Text, now: &Text, size: f64) -> Option<Vec<RawTag>> {
    let anchor = |t: &Text| t.align_pt.filter(|_| by_alignment(t)).unwrap_or(t.insert).xy();
    let (from, to) = (anchor(then), anchor(now));
    let turn = now.rotation - then.rotation;
    let at = follow(point(old, if by_alignment(then) { 11 } else { 10 })?, (from, to), turn, now.height / then.height);
    let mut t = now.clone();
    t.rotation = num(old, 50)?.to_radians() + turn;
    let place = |p: Vec3, size: f64| (at + (p.xy() - to).rotate(t.rotation - now.rotation) * size).to3(0.0);
    if by_alignment(now) {
        // Its start point moves with its size.
        (t.insert, t.align_pt) = (place(now.insert, size), Some(at.to3(0.0)));
    } else {
        // Without a second point some contexts repeat the first one, others have 0,0.
        let repeated = point(old, 11).is_some_and(|p| p != Vec2::ZERO);
        (t.insert, t.align_pt) = (at.to3(0.0), now.align_pt.map(|p| place(p, 1.0)).or(repeated.then(|| at.to3(0.0))));
    }
    groups(|out| text_groups(out, &t))
}

/// The groups of an MText's context after the edit ([`text_context`]). An MText that was only
/// moved or turned keeps the rest of its context: its width at that scale can be its own.
fn mtext_context(old: &[RawTag], then: &MText, now: &MText, size: f64) -> Option<Vec<RawTag>> {
    let turn = now.rotation - then.rotation;
    let dir = point(old, 10)?;
    let at = follow(point(old, 11)?, (then.insert.xy(), now.insert.xy()), turn, now.height / then.height);
    let mut t = now.clone();
    t.height *= size;
    t.width *= size;
    if let Some(c) = &mut t.columns {
        c.scale(size);
    }
    // The width it has at that scale changes as the text's did.
    if let Some(width) = num(old, 40).filter(|_| then.width > 0.0 && now.columns.is_none()) {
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
