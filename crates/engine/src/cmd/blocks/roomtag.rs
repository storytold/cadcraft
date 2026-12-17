//! ROOMTAG: a reference of the user's own block whose area attribute follows a closed outline.
//!
//! The link is xdata on the reference. [`refresh`] works every area out again from its outline and
//! keeps no state; an area it cannot vouch for shows `####` with the reason. A link holds only
//! while the handle it names for its own label is the label's: a copy has another, so its link is
//! dead until [`relink`] finds the outline among the objects copied with it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use cadcraft_doc::{Attrib, Block, Drawing, Entity, EntityKind, EntityStore, Handle, Insert, RawTag, Space, set_xdata_app, xdata_of};
use cadcraft_geom::{Bounds2, Polyline, Segment, Vec2, intersect_segments};
use serde_json::{Value, json};

use super::{Grid, attedit, attribs, bedit, new_reference, scale_param};
use crate::cmd::curves::handle_param;
use crate::cmd::inquiry::shapes::first_crossing;
use crate::cmd::{CommandSpec, bad, f64_or, has_doc, point_value, str_param};
use crate::{Result, Session};

const APP: &str = "CADCRAFT_ROOMTAG";
const UNKNOWN: &str = "####";

/// What a label, or why it has none.
type Found<T> = std::result::Result<T, Trouble>;

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("roomtag", "Room Label...", run)
        .params("{block, outline: handle of a closed polyline in the current space, at?: [x,y] (default the middle of the outline), attribs?: {TAG: value}, areaTag? (the attribute that takes the area; default AREA), unit?: \"m2\" | \"ft2\" (for a label that names both), scale?: number | [x, y], rotation? (degrees)} → {handle, area, unknownTags?}")
        .enabled(|s| {
            has_doc(s)?;
            if s.doc().is_ok_and(|d| d.refedit.is_some()) {
                return Err("a block reference is being edited in place; finish with REFCLOSE first".into());
            }
            Ok(())
        })
}

// ---------------- units ----------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Unit {
    M2,
    Ft2,
}

impl Unit {
    fn label(self) -> &'static str {
        match self {
            Unit::M2 => "m²",
            Unit::Ft2 => "ft²",
        }
    }
    /// The area unit that one or two lower-case words spell.
    fn spelled(words: &[String]) -> Option<Unit> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["m²" | "m2" | "m^2" | "sqm"] | ["sq" | "square", "m" | "metre" | "metres" | "meter" | "meters"] => Some(Unit::M2),
            ["ft²" | "ft2" | "ft^2" | "sqft" | "sft" | "sf"] | ["sq" | "square", "ft" | "foot" | "feet"] => Some(Unit::Ft2),
            _ => None,
        }
    }
}

/// Text as it is drawn: control codes decoded.
fn decoded(text: &str) -> String {
    cadcraft_fonts::decode_controls(text).into_iter().map(|(c, ..)| c).collect()
}

/// The lower-case words of `text`, with its dots left out (`sq.ft`, `S.F.`) and with them as
/// spaces (`AREA....SF`).
fn readings(text: &str) -> [Vec<String>; 2] {
    ["", " "].map(|dot| {
        let text = text.to_lowercase().replace('.', dot);
        text.split(|c: char| !c.is_alphanumeric() && c != '^').filter(|w| !w.is_empty()).map(str::to_string).collect()
    })
}

/// The units named anywhere in `text`, also right after a number (`0.00m²`).
fn units_in(text: &str) -> BTreeSet<Unit> {
    let mut out = BTreeSet::new();
    for words in readings(text) {
        let words: Vec<String> = words.iter().map(|w| w.trim_start_matches(|c: char| c.is_ascii_digit()).to_string()).collect();
        out.extend((1..=2).flat_map(|n| words.windows(n)).filter_map(Unit::spelled));
    }
    out
}

/// The unit that is all `text` says.
fn whole_unit(text: &str) -> Option<Unit> {
    readings(text).iter().find_map(|words| Unit::spelled(words))
}

/// The units a heading gives: alone in brackets (`NET (SF)`), or beside the word AREA.
fn heading_units(text: &str) -> BTreeSet<Unit> {
    let bracketed = text.split(['(', '[']).skip(1).filter_map(|part| part.split_once([')', ']'])).filter_map(|(inside, _)| whole_unit(inside));
    let mut out: BTreeSet<Unit> = bracketed.collect();
    for words in readings(text) {
        let area = |i: Option<usize>| i.and_then(|i| words.get(i)).is_some_and(|w| w == "area");
        for n in 1..=2 {
            let beside = words.windows(n).enumerate().filter(|(i, _)| area(i.checked_sub(1)) || area(i.checked_add(n)));
            out.extend(beside.filter_map(|(_, w)| Unit::spelled(w)));
        }
    }
    out
}

/// The unit another visible attribute of the label prints for the area.
fn units_beside(tag: &str, default: &str, value: &str) -> BTreeSet<Unit> {
    if is_area_sample(default) {
        return BTreeSet::new(); // an area of its own, with its own unit
    }
    // `M2` can be a room, `SF` the second floor and `FT2` a floor finish.
    let code = readings(value).iter().any(|w| matches!(w.as_slice(), [w] if matches!(w.as_str(), "m2" | "sf" | "ft2")));
    let for_units = || ["UNIT", "UNITS", "UOM"].iter().any(|t| tag.eq_ignore_ascii_case(t)) || whole_unit(default).is_some();
    let mut out = heading_units(value);
    out.extend(whole_unit(value).filter(|_| !code || for_units()));
    out
}

// ---------------- the sample ----------------

const SEPARATORS: [char; 2] = ['.', ','];

/// The numbers in `text`: digits with separators between them. Digits after a letter (`A1`, `m2`)
/// or a caret are part of a name.
fn numbers(text: &[char]) -> Vec<Range<usize>> {
    let digit = |i: usize| text.get(i).is_some_and(char::is_ascii_digit);
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let start = i;
        while digit(i) || (text.get(i).is_some_and(|c| SEPARATORS.contains(c)) && digit(i + 1)) {
            i += 1;
        }
        let name = start.checked_sub(1).and_then(|b| text.get(b)).is_some_and(|c| c.is_alphabetic() || *c == '^');
        if !name {
            out.push(start..i);
        }
    }
    out
}

/// Whether `text` has zeros for a number.
fn has_zeros(text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let found = numbers(&text);
    !found.is_empty() && found.into_iter().all(|r| text.get(r).is_some_and(|n| n.iter().all(|c| *c == '0' || SEPARATORS.contains(c))))
}

/// Whether a default shows where an area goes: `XX.XX`, or zeros with decimals or a unit. A bare
/// `0` is as likely a room number's.
fn is_area_sample(text: &str) -> bool {
    let xs = |t: &str| !t.is_empty() && t.chars().all(|c| c.eq_ignore_ascii_case(&'x'));
    let placeholder = |w: &str| w.split_once(SEPARATORS).is_some_and(|(a, b)| xs(a) && b.starts_with(['x', 'X']));
    text.split_whitespace().any(|w| placeholder(w.trim_start_matches(['(', '['])))
        || (has_zeros(text) && (text.contains(SEPARATORS) || !units_in(text).is_empty()))
}

/// `area` written as `sample` writes its number; a sample without one gives two decimals and the
/// unit as the sample spells it.
fn written(sample: &str, area: f64, unit: Option<Unit>) -> Found<String> {
    let chars = cadcraft_fonts::decode_controls(sample);
    let text: Vec<char> = chars.iter().map(|(c, ..)| *c).collect();
    let found = numbers(&text);
    let [number] = found.as_slice() else {
        if !found.is_empty() {
            return Err(Trouble::Sample);
        }
        let number = rounded(area, 2);
        let text: String = text.into_iter().collect();
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut phrases = (1..=2).flat_map(|n| words.windows(n)).map(|w| w.join(" "));
        return Ok(match phrases.find(|w| unit.is_some() && whole_unit(w) == unit) {
            Some(w) => format!("{number} {}", w.trim_matches(['(', ')', '[', ']', ':', ',', ';'])),
            None => number,
        });
    };
    let digits = text.get(number.clone()).unwrap_or_default();
    let mut parts = digits.split(|c| SEPARATORS.contains(c));
    let (whole, decimals, more) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
    let thousands = decimals.is_some_and(|d| d.len() == 3) && whole.iter().any(|c| *c != '0');
    // `.00`, but not the dots that lead to a number (`AREA....0.00`).
    let before = |n: usize| number.start.checked_sub(n).and_then(|i| text.get(i));
    let no_whole = before(1).is_some_and(|c| SEPARATORS.contains(c)) && before(2).is_none_or(|c| c.is_whitespace());
    if more.is_some() || thousands || no_whole {
        return Err(Trouble::Sample);
    }
    let mut shown = rounded(area, decimals.map_or(0, <[char]>::len));
    if digits.contains(&',') {
        shown = shown.replace('.', ",");
    }
    let mut out = String::new();
    let (mut under, mut over) = (false, false);
    for (i, (c, u, o)) in chars.into_iter().enumerate() {
        if u != under {
            out.push_str("%%u");
        }
        if o != over {
            out.push_str("%%o");
        }
        (under, over) = (u, o);
        if i == number.start {
            out.push_str(&shown);
        }
        match c {
            _ if number.contains(&i) => {}
            '%' => out.push_str("%%%"),
            c => out.push(c),
        }
    }
    Ok(out)
}

/// `v` with `decimals` places, a half rounded up as on paper, also where binary holds it a hair low.
fn rounded(v: f64, decimals: usize) -> String {
    let places = decimals.min(12);
    let power = 10f64.powi(i32::try_from(places).unwrap_or(0));
    format!("{:.places$}", (v * power * (1.0 + 1e-12)).round() / power)
}

// ---------------- the outline ----------------

/// Why a label shows no area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    Gone,
    NotPolyline,
    Open,
    Crosses,
    Unchecked,
    NoArea,
    Copied,
    InBlock,
    NoField,
    Sample,
    NoUnits,
    BothUnits,
}

impl Trouble {
    fn text(self) -> &'static str {
        match self {
            Trouble::Gone => "the outline is gone; if it was drawn again, run ROOMTAG again",
            Trouble::NotPolyline => "the outline must be a closed polyline",
            Trouble::Open => "the outline is not closed",
            Trouble::Crosses => "the outline crosses itself",
            Trouble::Unchecked => "the outline has more than 4,000 edges, too many to check",
            Trouble::NoArea => "the outline has no area",
            Trouble::Copied => "copied without its outline; run ROOMTAG again",
            Trouble::InBlock => "inside a block, where an area does not follow its outline",
            Trouble::NoField => "the block no longer has the area attribute; run ROOMTAG again",
            Trouble::Sample => "the area attribute's default needs one plain number; use 0 or 0.00",
            Trouble::NoUnits => "the label names a unit but the drawing has none; set the drawing units first (UNITS)",
            Trouble::BothUnits => "the label names both m² and ft²",
        }
    }
    /// Whether the link ends with it. An outline that is only missing may come back (Undo, OOPS).
    fn ends_link(self) -> bool {
        matches!(self, Trouble::Copied | Trouble::InBlock | Trouble::NoField)
    }
}

/// The closed polyline `e` draws, if its area can be trusted. `checked`: it is known not to cross
/// itself, which takes long to find out for thousands of edges.
fn outline(e: &Entity, checked: bool) -> Found<Polyline> {
    let EntityKind::LwPolyline(pl) = &e.kind else { return Err(Trouble::NotPolyline) };
    if pl.vertices.iter().any(|v| !v.p.is_finite() || !v.bulge.is_finite()) {
        return Err(Trouble::NoArea);
    }
    let size = Bounds2::from_points(pl.vertices.iter().map(|v| v.p));
    let same = |a: Vec2, b: Vec2| a.dist(b) <= 1e-9 * size.min.dist(size.max);
    let ends_meet = pl.vertices.len() > 1 && pl.vertices.first().zip(pl.vertices.last()).is_some_and(|(a, z)| same(a.p, z.p));
    if !pl.closed && !ends_meet {
        return Err(Trouble::Open);
    }
    // A corner repeated by the next one (the last by the first) draws nothing.
    let next = pl.vertices.iter().cycle().skip(1);
    let vertices: Vec<_> = pl.vertices.iter().zip(next).filter(|(v, n)| !same(v.p, n.p)).map(|(v, _)| *v).collect();
    let g = Polyline { vertices, closed: true };
    let around = g.len();
    if !checked {
        match first_crossing(&g) {
            (_, true) => return Err(Trouble::Unchecked),
            (Some(_), _) => return Err(Trouble::Crosses),
            _ if neighbours_cross(&g.segments(), 1e-4 * around) => return Err(Trouble::Crosses),
            _ => {}
        }
    }
    if g.area().abs() <= 1e-9 * around * around { Err(Trouble::NoArea) } else { Ok(g) }
}

/// Whether an edge crosses the next one anywhere but at a corner they share, within `tol` (an arc
/// that leaves a wall along its tangent meets it almost there).
fn neighbours_cross(segs: &[Segment], tol: f64) -> bool {
    segs.iter().zip(segs.iter().cycle().skip(1)).any(|(a, b)| {
        // Two arcs that make a round room share both corners.
        let shared = |x: &Vec2| x.dist(a.end()) <= tol || (segs.len() == 2 && x.dist(a.start()) <= tol);
        intersect_segments(a, b).iter().any(|x| !shared(x))
    })
}

// ---------------- the link ----------------

struct Link {
    outline: Handle,
    /// The label the link was made for.
    own: Handle,
    /// How many times it was copied or taken to another drawing without being linked again: a `-`
    /// before the handle for each, so a number that repeats there never brings it to life.
    cuts: usize,
    field: String,
    /// The answer for a label that names both units.
    unit: Option<Unit>,
}

impl Link {
    /// The link of an object, if it has one. One that cannot be read is dead.
    fn of(e: &Entity) -> Option<Link> {
        if e.common.xdata.is_empty() {
            return None;
        }
        let groups = xdata_of(&e.common.xdata, APP)?;
        let mut texts = groups.iter().filter(|t| t.code == 1000).map(|t| t.value.trim());
        let outline = groups.iter().find(|t| t.code == 1005).and_then(|t| Handle::parse_hex(&t.value));
        let own = texts.next().unwrap_or_default();
        let hex = own.trim_start_matches('-');
        let (field, unit) = (texts.next().unwrap_or("AREA").to_string(), texts.next().and_then(whole_unit));
        Some(match outline.zip(Handle::parse_hex(hex)) {
            Some((outline, own_handle)) => Link { outline, own: own_handle, cuts: own.len().saturating_sub(hex.len()), field, unit },
            // Two cuts: nothing revives it.
            None => Link { outline: Handle(0), own: Handle(0), cuts: 2, field, unit },
        })
    }

    fn write(&self, e: &mut Entity) {
        let group = |code: i32, value: String| RawTag { code, value };
        let own = format!("{}{}", "-".repeat(self.cuts), self.own.hex());
        let mut groups = vec![group(1005, self.outline.hex()), group(1000, own), group(1000, self.field.clone())];
        groups.extend(self.unit.map(|u| group(1000, if u == Unit::M2 { "m2" } else { "ft2" }.into())));
        set_xdata_app(&mut e.common.xdata, APP, Some(&groups));
    }
}

/// The link of `e`, a copy or an object taken out of another drawing, is dead until [`relink`]
/// revives it.
pub(crate) fn cut(e: &mut Entity) {
    if let Some(mut link) = Link::of(e) {
        link.cuts += 1;
        link.write(e);
    }
}

/// Link `e`, which was [`cut`] once, to the copy of its outline when that is in `copies` (old
/// handle to new). A link that was dead before stays dead.
fn revive(e: &mut Entity, copies: &HashMap<Handle, Handle>) {
    if let Some(mut link) = Link::of(e).filter(|l| l.cuts == 1)
        && let (Some(own), Some(outline)) = (copies.get(&link.own), copies.get(&link.outline))
    {
        (link.cuts, link.own, link.outline) = (0, *own, *outline);
        link.write(e);
    }
}

/// Labels among the copies (old and new handle of each object) follow the copies of their
/// outlines. Every copy was [`cut`].
pub(crate) fn relink(d: &mut Drawing, copies: &[(Handle, Handle)]) {
    let labels: Vec<Handle> = copies.iter().map(|(_, new)| *new).filter(|h| d.entity(*h).is_some_and(|e| Link::of(e).is_some())).collect();
    if labels.is_empty() {
        return;
    }
    let map: HashMap<Handle, Handle> = copies.iter().copied().collect();
    for h in labels {
        let _ = d.modify_entity(h, |e| revive(e, &map));
    }
}

/// [`relink`] for copies that are not in a space of the drawing.
pub(super) fn relink_objects(ents: &mut [Entity], copies: &[(Handle, Handle)]) {
    let map: HashMap<Handle, Handle> = copies.iter().copied().collect();
    ents.iter_mut().for_each(|e| revive(e, &map));
}

/// The attribute `old` of reference `e` was renamed `new`: a link to it follows.
pub(super) fn rename_field(e: &mut Entity, old: &str, new: &str) {
    if let Some(mut link) = Link::of(e).filter(|l| l.field.eq_ignore_ascii_case(old)) {
        link.field = new.to_string();
        link.write(e);
    }
}

// ---------------- reading a label ----------------

/// The block that defines the attributes of references to `block`: a dynamic reference shows a
/// block of its own, made from the one it came from.
fn definition<'a>(d: &'a Drawing, block: &str) -> Option<&'a Arc<Block>> {
    d.block(bedit::dynamic_definition(d, block).as_deref().unwrap_or(block))
}

/// What a block says about the labels made of it.
struct Look {
    /// The attributes its references carry: tag, and default as drawn and as stored.
    fields: Vec<(String, String, String)>,
    /// The units its fixed text names.
    printed: BTreeSet<Unit>,
}

impl Look {
    fn of(d: &Drawing, block: &str) -> Look {
        let defs = definition(d, block).map(|b| attribs::attdefs(b)).unwrap_or_default();
        let mut printed = BTreeSet::new();
        for e in d.block(block).iter().flat_map(|b| b.entities.iter()).filter(|e| e.common.visible) {
            match &e.kind {
                EntityKind::Text(t) => printed.extend(units_in(&decoded(&t.value))),
                EntityKind::MText(t) => printed.extend(units_in(&decoded(&cadcraft_fonts::plain_mtext(&t.contents)))),
                EntityKind::AttDef(a) if a.constant && !a.invisible => printed.extend(units_in(&decoded(&a.text.value))),
                _ => {}
            }
        }
        Look { fields: defs.into_iter().map(|a| (a.tag.clone(), decoded(&a.text.value), a.text.value.clone())).collect(), printed }
    }

    /// The default of attribute `tag`, as drawn and as stored.
    fn default(&self, tag: &str) -> Option<(&str, &str)> {
        self.fields.iter().find(|(t, ..)| t.eq_ignore_ascii_case(tag)).map(|(_, drawn, stored)| (drawn.as_str(), stored.as_str()))
    }
}

/// An area as a label shows it, in its unit (`None`: square drawing units), and whether the label
/// names both units.
struct Reading {
    text: String,
    unit: Option<Unit>,
    both: bool,
}

/// `area` (in square drawing units) as the label `ins` shows it in its attribute `field`.
fn reading(d: &Drawing, look: &Look, ins: &Insert, field: &str, asked: Option<Unit>, area: f64) -> Found<Reading> {
    let (drawn, sample) = look.default(field).ok_or(Trouble::NoField)?;
    let mut named = units_in(drawn);
    if named.is_empty() {
        named.extend(&look.printed);
        for a in ins.attribs.iter().filter(|a| a.shown() && !a.tag.eq_ignore_ascii_case(field)) {
            named.extend(units_beside(&a.tag, look.default(&a.tag).unwrap_or_default().0, &decoded(&a.text.value)));
        }
    }
    let both = named.len() > 1;
    let insunits = Some(d.header.i64("INSUNITS", 0)).filter(|u| (1..=24).contains(u));
    let own = insunits.map(|u| if matches!(u, 1 | 2 | 3 | 8 | 9 | 10 | 21..=24) { Unit::Ft2 } else { Unit::M2 });
    let unit = if both { Some(asked.ok_or(Trouble::BothUnits)?) } else { named.first().copied().or(own) };
    let shown = match unit {
        None => area,
        Some(_) if insunits.is_none() => return Err(Trouble::NoUnits),
        Some(unit) => {
            let mm = 1.0 / crate::cmd::exchange::units_per_mm(d);
            area * mm * mm / if unit == Unit::M2 { 1e6 } else { 304.8 * 304.8 }
        }
    };
    if !shown.is_finite() {
        return Err(Trouble::NoArea);
    }
    Ok(Reading { text: written(sample, shown, unit)?, unit, both })
}

/// Show `text` in attribute `field` of label `e`.
fn show(e: &mut Entity, field: &str, text: &str) {
    if let EntityKind::Insert(ins) = &mut e.kind {
        for a in ins.attribs.iter_mut().filter(|a| a.tag.eq_ignore_ascii_case(field)) {
            attedit::set_value(&mut a.text, text.to_string());
        }
    }
}

// ---------------- keeping the areas current ----------------

/// What [`refresh`] changed.
#[derive(Default)]
pub(crate) struct Refreshed {
    /// Labels that show another area now.
    corrected: usize,
    /// Labels that lost their area or their link, by the reason.
    troubles: BTreeMap<Trouble, usize>,
}

impl Refreshed {
    /// What to tell the user after a command: the labels that lost their area, and why.
    pub(crate) fn notes(&self) -> Vec<String> {
        let line = |(t, n): (&Trouble, &usize)| {
            let labels = if *n == 1 { "room label shows" } else { "room labels show" };
            format!("{n} {labels} {UNKNOWN}: {}.", t.text())
        };
        self.troubles.iter().map(line).collect()
    }
    /// [`Refreshed::notes`] for a drawing just opened: the areas that were out of date too.
    pub(crate) fn opening_notes(&self) -> Vec<String> {
        let corrected = (self.corrected > 0).then(|| format!("Areas out of date in the file, now corrected: {} room label(s).", self.corrected));
        corrected.into_iter().chain(self.notes()).collect()
    }
}

/// Where labels are.
#[derive(Clone)]
enum Place {
    Space(Space),
    Block(String),
}

struct Edit {
    place: Place,
    label: Handle,
    field: String,
    text: String,
    unlink: bool,
}

/// Bring the area of every room label up to date with its outline. The drawing is copied only when
/// something changes.
pub(crate) fn refresh(doc: &mut Arc<Drawing>) -> Refreshed {
    refresh_since(doc, None)
}

/// [`refresh`] after a command that started from `before`, which was up to date.
fn refresh_since(doc: &mut Arc<Drawing>, before: Option<&Drawing>) -> Refreshed {
    // The working copies of an edit in place were passed over.
    let (edits, done) = out_of_date(doc, before.filter(|b| b.refedit.is_none()));
    if edits.is_empty() {
        return done;
    }
    let d = Arc::make_mut(doc);
    for edit in edits {
        let store = match &edit.place {
            Place::Space(space) => d.space_mut(space),
            Place::Block(name) => d.blocks.get_mut(name).map(|b| &mut Arc::make_mut(b).entities),
        };
        let Some(store) = store else { continue };
        store.modify(edit.label, |e| {
            show(e, &edit.field, &edit.text);
            if edit.unlink {
                set_xdata_app(&mut e.common.xdata, APP, None);
            }
        });
    }
    done
}

/// The labels of `d` to change.
fn out_of_date(d: &Drawing, before: Option<&Drawing>) -> (Vec<Edit>, Refreshed) {
    let mut done = Refreshed::default();
    let mut edits = Vec::new();
    let mut looks: HashMap<&str, Look> = HashMap::new();
    let model = std::iter::once((Place::Space(Space::Model), &d.model));
    let layouts = d.layouts.iter().map(|l| (Place::Space(Space::Paper(l.name.clone())), &l.entities));
    // An attached drawing shows what its own file says.
    let blocks = d.blocks.iter().filter(|(name, b)| b.xref_path.is_none() && !name.contains('|'));
    let blocks = blocks.map(|(name, b)| (Place::Block(name.clone()), &b.entities));
    for (place, store) in model.chain(layouts).chain(blocks) {
        let was = if let Place::Space(space) = &place { before.and_then(|b| b.space(space)) } else { None };
        for e in store.iter() {
            let EntityKind::Insert(ins) = &e.kind else { continue };
            let Some(link) = Link::of(e) else { continue };
            // The working copies of an edit in place are sorted out when it ends.
            if d.refedit.as_ref().is_some_and(|r| r.owns(e.handle)) {
                continue;
            }
            let shown = if matches!(place, Place::Block(_)) {
                Err(Trouble::InBlock)
            } else if (link.cuts, link.own) != (0, e.handle) {
                Err(Trouble::Copied)
            } else {
                let look = looks.entry(&ins.block).or_insert_with(|| Look::of(d, &ins.block));
                // An attribute that is gone ends the link, whatever the outline is like.
                let area = if look.default(&link.field).is_none() { Err(Trouble::NoField) } else { area_of(store, was, e, &link) };
                area.and_then(|a| reading(d, look, ins, &link.field, link.unit, a)).map(|r| r.text)
            };
            let trouble = shown.as_ref().err().copied();
            let text = shown.unwrap_or_else(|_| UNKNOWN.to_string());
            let unlink = trouble.is_some_and(Trouble::ends_link);
            let stale = ins.attribs.iter().any(|a| a.tag.eq_ignore_ascii_case(&link.field) && a.text.value != text);
            if !stale && !unlink {
                continue;
            }
            match trouble {
                Some(t) => *done.troubles.entry(t).or_default() += 1,
                None => done.corrected += 1,
            }
            edits.push(Edit { place: place.clone(), label: e.handle, field: link.field, text, unlink });
        }
    }
    (edits, done)
}

/// The area of the outline of `label`, in square drawing units. `was` is the store before the
/// command: an outline whose area the same label showed there, and that is the same still, was
/// checked then.
fn area_of(store: &EntityStore, was: Option<&EntityStore>, label: &Arc<Entity>, link: &Link) -> Found<f64> {
    let e = store.get(link.outline).ok_or(Trouble::Gone)?;
    let same = |now: &Arc<Entity>| was.and_then(|w| w.get(now.handle)).is_some_and(|then| Arc::ptr_eq(then, now));
    let unknown = |a: &Attrib| a.tag.eq_ignore_ascii_case(&link.field) && a.text.value == UNKNOWN;
    let shown = matches!(&label.kind, EntityKind::Insert(ins) if !ins.attribs.iter().any(unknown));
    outline(e, shown && same(e) && same(label)).map(|g| g.area().abs())
}

/// The post-command pass ([`Session::after_command`]).
pub(crate) fn after_command(s: &mut Session, before: Option<&Arc<Drawing>>, uid: Option<u64>) {
    let Some(before) = before else { return };
    let mut notes = Vec::new();
    if let Ok(st) = s.state_mut()
        && uid.is_none_or(|u| u == st.uid)
        && !Arc::ptr_eq(before, &st.doc)
    {
        notes = refresh_since(&mut st.doc, Some(before)).notes();
    }
    notes.into_iter().for_each(|n| s.echo(n));
}

// ---------------- the command ----------------

/// The attribute of `block` that takes the area: `asked`, or AREA when nothing speaks against it.
fn area_field(d: &Drawing, look: &Look, block: &str, asked: Option<&str>) -> std::result::Result<String, String> {
    let objects = definition(d, block).into_iter().flat_map(|b| b.entities.iter());
    let defs: Vec<&Attrib> = objects.filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None }).collect();
    if defs.is_empty() {
        return Err(format!("block \"{block}\" has no attribute to show the area in"));
    }
    let tag = asked.unwrap_or("AREA");
    let mut tagged = defs.iter().filter(|a| a.tag.eq_ignore_ascii_case(tag));
    let (found, again) = (tagged.next(), tagged.next());
    if asked.is_none() {
        // A default that only repeats the tag says as little as none.
        let plain =
            |v: &str| v.trim().is_empty() || v.trim().eq_ignore_ascii_case(tag) || is_area_sample(v) || has_zeros(v) || whole_unit(v).is_some();
        let another = look.fields.iter().any(|(t, v, _)| !t.eq_ignore_ascii_case(tag) && is_area_sample(v));
        if another || !found.is_some_and(|a| plain(&decoded(&a.text.value))) {
            let tags: Vec<&str> = defs.iter().filter(|a| !a.constant && !a.invisible).map(|a| a.tag.as_str()).collect();
            return Err(format!(
                "name the attribute that takes the area with `areaTag` ({}); AREA takes it unasked only when its default is a sample like 0.00 and no other attribute has one",
                tags.join(", ")
            ));
        }
    }
    let found = found.ok_or_else(|| format!("block \"{block}\" has no attribute {tag}"))?;
    if again.is_some() {
        return Err(format!("{tag} must be the only attribute of block \"{block}\" with that tag"));
    }
    if found.constant || found.invisible {
        return Err(format!("attribute {tag} must be visible and not constant to show the area"));
    }
    Ok(found.tag.clone())
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let refuse = |why: &str| bad("roomtag", why);
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let block = str_param(p, "block").ok_or_else(|| refuse("`block` is required"))?;
    let h = handle_param(p, "outline").ok_or_else(|| refuse("`outline` (the handle of a closed polyline) is required"))?;
    let scale = scale_param("roomtag", p)?;
    let at = given("at").map(|v| point_value(v).ok_or_else(|| refuse("`at` must be [x, y]"))).transpose()?;
    let asked = given("unit").map(|v| v.as_str().and_then(whole_unit).ok_or_else(|| refuse("`unit` must be \"m2\" or \"ft2\""))).transpose()?;
    let values = p.get("attribs").and_then(Value::as_object).cloned().unwrap_or_default();

    let space = s.space();
    let d = s.doc()?;
    let block = d.block(block).cloned().ok_or_else(|| refuse(&format!("block \"{block}\" not found")))?;
    let look = Look::of(d, &block.name);
    let field = area_field(d, &look, &block.name, str_param(p, "areaTag")).map_err(|e| refuse(&e))?;
    let room = match d.space(&space).and_then(|st| st.get(h)) {
        Some(e) => outline(e, false).map_err(|t| refuse(t.text()))?,
        None if d.entity(h).is_some() => return Err(refuse("the outline must be in the current space")),
        None => return Err(refuse(&format!("there is no outline {}", h.hex()))),
    };
    let at = at.or_else(|| room.centroid()).unwrap_or(Vec2::ZERO);
    let ins = new_reference(&block, at, scale, f64_or(p, "rotation", 0.0).to_radians(), None, &values, Grid::ONE);
    // The values of its other attributes can name the unit.
    let read = reading(d, &look, &ins, &field, asked, room.area().abs()).map_err(|t| match t {
        Trouble::BothUnits => refuse(&format!("{}; say which with `unit`", t.text())),
        t => refuse(t.text()),
    })?;
    let in_unit = read.unit.map_or("square drawing units", Unit::label);
    if let Some(u) = asked.filter(|u| Some(*u) != read.unit) {
        return Err(refuse(&format!("the area of this label is in {in_unit}, not {}", u.label())));
    }

    let label = s.add_entity(EntityKind::Insert(ins))?;
    s.doc_mut()?.modify_entity(label, |e| {
        show(e, &field, &read.text);
        Link { outline: h, own: label, cuts: 0, field: field.clone(), unit: asked.filter(|_| read.both) }.write(e);
    })?;
    s.echo(format!("{field} reads {}, in {in_unit}.", decoded(&read.text)));
    let others =
        look.fields.iter().filter(|(t, v, _)| !t.eq_ignore_ascii_case(&field) && (t.to_ascii_uppercase().contains("AREA") || is_area_sample(v)));
    let others: Vec<&str> = others.map(|(t, ..)| t.as_str()).collect();
    if !others.is_empty() {
        s.echo(format!("Not following the outline: {}.", others.join(", ")));
    }
    Ok(attedit::with_unknown_tags(s, label, &values, json!({ "handle": label.hex(), "area": read.text })))
}
