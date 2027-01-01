//! MTEXT specifics of DXF (DXF Reference, MTEXT): control characters in the contents written
//! as a caret and a letter (`^I` a tab, `^J` a line feed, `^M` a carriage return, `^ ` a caret),
//! and the column groups 75 (type), 76 (count), 78 (flow reversed), 79 (auto height), 48
//! (width), 49 (gutter) and 50 (column heights, after the column type; before it, 50 is the
//! rotation). Before R2018 AutoCAD keeps the columns in the `ACAD` xdata instead
//! ([`columns_xdata`]). TEXT, ATTDEF,
//! ATTRIB and DIMENSION strings use the same encoding ([`encode_line`]): AutoCAD reads a bare
//! `^2` in `10^2` as a control character.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, MText, MTextColumnType, MTextColumns};
use craft_dxf::{SectionRef, Tag};

/// Upper bound on column heights read from a file.
const MAX_COLUMNS: usize = 1_000;

/// The runs of an MTEXT's `ACAD` xdata before R2018, each between a string `<name>_BEGIN` and a
/// string `<name>_END`: the column definition, the MTEXTs holding the second and later columns
/// (their text is not in this one), and the column height. The numbers are pairs: the group code
/// they have in an MTEXT record (1070), then the value. The ezdxf documentation shows such a
/// record and those of its other columns ("Static Columns R2000"):
/// <https://ezdxf.readthedocs.io/en/stable/dxfinternals/entities/mtext.html>
const COLUMN_INFO: &str = "ACAD_MTEXT_COLUMN_INFO";
const LINKED_COLUMNS: &str = "ACAD_MTEXT_COLUMNS";
const DEFINED_HEIGHT: &str = "ACAD_MTEXT_DEFINED_HEIGHT";

/// The string in CADCraft's own xdata of an MTEXT that is a column of another
/// ([`linked_columns`]): its width is its own, not the total width that other programs write.
const OWN_WIDTH: &str = "COLUMN_WIDTH";

/// Decode the contents' `^I` (tab), `^J` (line feed), `^M` (carriage return, as AutoCAD writes
/// the CR of a CR LF line break) and `^ ` (caret). Other carets stay as they are (older files
/// write stacked tolerances `\S+0.1^-0.1;` with a bare caret).
pub(crate) fn decode_contents(s: &str) -> String {
    decode(s, true)
}

/// A single-line string as read: [`decode_contents`] without line breaks (`^J` and `^M` stay as
/// they are).
pub(crate) fn decode_line(s: &str) -> String {
    decode(s, false)
}

fn decode(s: &str, line_breaks: bool) -> String {
    if !s.contains('^') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '^' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some(' ') => out.push('^'),
            Some('I') => out.push('\t'),
            Some('J') if line_breaks => out.push('\n'),
            Some('M') if line_breaks => out.push('\r'),
            _ => {
                out.push('^');
                continue;
            }
        }
        it.next();
    }
    out
}

/// A single-line string (TEXT, ATTDEF/ATTRIB, DIMENSION, ARCALIGNEDTEXT) for a DXF file: a caret as `^ ` and a
/// tab as `^I`, read back by [`decode_line`]. It holds no line break (the writer makes it a
/// space).
pub(crate) fn encode_line(s: &str) -> String {
    s.replace('^', "^ ").replace('\t', "^I")
}

/// Apply `f` ([`encode_line`] or [`decode_line`]) to the groups of a `kind` record that hold
/// an encoded string: the text (1), and an ATTDEF's prompt (3). An embedded MTEXT (from group 101)
/// has its own and is left alone. AutoLISP's entget and entmake/entmod use it.
pub(crate) fn map_text_groups(kind: &str, tags: &mut [Tag], f: fn(&str) -> String) {
    let kind = kind.to_ascii_uppercase();
    if !matches!(kind.as_str(), "TEXT" | "ATTRIB" | "ATTDEF" | "DIMENSION" | crate::dxf_arc_text::KIND) {
        return;
    }
    for t in tags.iter_mut().take_while(|t| t.code != 101) {
        if t.code == 1 || (t.code == 3 && kind == "ATTDEF") {
            *t = Tag::s(t.code, f(&t.str()));
        }
    }
}

/// Encode the contents for a DXF string: a tab as `^I`, a line feed as `^J`, a carriage return
/// as `^M`, a caret as `^ `; other control characters (which draw nothing) are dropped.
pub(crate) fn encode_contents(s: &str) -> String {
    if !s.chars().any(|c| c == '^' || c.is_control()) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '^' => out.push_str("^ "),
            '\t' => out.push_str("^I"),
            '\n' => out.push_str("^J"),
            '\r' => out.push_str("^M"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The index of the MTEXT's embedded object (group 101), whose groups reuse MTEXT's codes. A 101
/// inside an application-defined (`102 {...`) group is the application's, not the object's.
fn embedded_at(tags: &[Tag]) -> Option<usize> {
    outside_apps(tags).find(|(_, t)| t.code == 101).map(|(i, _)| i)
}

/// The tags outside application-defined groups, with their positions in `tags`: a group is
/// skipped, whatever it holds, only when the next 102 after its `102 {` is a closing one, and
/// any other `102 {` (never closed, or with another opening inside it) drops only itself.
fn outside_apps(tags: &[Tag]) -> impl Iterator<Item = (usize, &Tag)> {
    let mut in_app = false;
    tags.iter().enumerate().filter(move |(i, t)| {
        if t.code == 102 {
            let next = || tags.get(i + 1..).and_then(|rest| rest.iter().find(|t| t.code == 102));
            in_app = t.str().starts_with('{') && next().is_some_and(|t| !t.str().starts_with('{'));
        }
        !in_app && t.code != 102
    })
}

/// The MTEXT's own tags: up to an embedded object (group 101), whose groups reuse MTEXT's codes,
/// and without the application-defined (`102 {...`) groups, which may hold any code. Borrowed when
/// the record has no group 102. Applied to its own output it gives the same tags.
pub(crate) fn own(tags: &[Tag]) -> Cow<'_, [Tag]> {
    if !tags.iter().any(|t| t.code == 102) {
        return Cow::Borrowed(tags.split(|t| t.code == 101).next().unwrap_or_default());
    }
    Cow::Owned(outside_apps(tags).take_while(|(_, t)| t.code != 101).map(|(_, t)| t.clone()).collect())
}

/// The tags of `own` (the MTEXT's own tags, already cut) before the column groups, where group 50
/// is the rotation angle.
pub(crate) fn before_columns(own: &[Tag]) -> &[Tag] {
    own.split(|t| t.code == 75).next().unwrap_or_default()
}

/// The MTEXT's own groups before its columns, without the ones inside application-defined
/// (`102 {...`) groups: the same boundary as `read_columns` and `before_columns` find.
pub(crate) fn own_values(tags: &[Tag]) -> Vec<&Tag> {
    outside_apps(tags).map(|(_, t)| t).take_while(|t| t.code != 101 && t.code != 75).collect()
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// Whether xdata group `t` is the string that begins or ends (`end`) the run `name`.
fn is_marker(t: &Tag, name: &str, end: &str) -> bool {
    t.code == 1000 && t.str_ref().and_then(|s| s.trim().strip_prefix(name)) == Some(end)
}

/// Where the first run `name` stands in xdata `x`, its two strings included. One left open before
/// it is no part of it.
fn run(x: &[Tag], name: &str) -> Option<std::ops::Range<usize>> {
    let mut start = None;
    for (i, t) in x.iter().enumerate() {
        if is_marker(t, name, "_BEGIN") {
            start = Some(i);
        } else if is_marker(t, name, "_END")
            && let Some(start) = start
        {
            return Some(start..i + 1);
        }
    }
    None
}

/// The value after group code `code` in the run `name` of xdata `x`: its place in `x`.
fn run_value(x: &[Tag], name: &str, code: i64) -> Option<usize> {
    let run = run(x, name)?;
    let mut at = run.start + 1;
    // The last string of the run is no value.
    while at + 2 < run.end {
        match x.get(at) {
            Some(t) if t.code == 1070 && t.i64() == code => return Some(at + 1),
            // The values of a list (heights, handles) are no group codes.
            Some(t) if t.code != 1070 => at += 1,
            _ => at += 2,
        }
    }
    None
}

/// Whether xdata `x` holds a column definition, or the start of one.
pub(crate) fn defines_columns(x: &[Tag]) -> bool {
    x.iter().any(|t| is_marker(t, COLUMN_INFO, "_BEGIN"))
}

/// Remove an MTEXT's column runs ([`run`]) from its `ACAD` xdata, each as often as it is there: the
/// model writes them. A definition left open is none any more without its first string.
pub(crate) fn remove_columns(x: &mut Vec<Tag>) {
    for name in [COLUMN_INFO, LINKED_COLUMNS, DEFINED_HEIGHT] {
        let (mut rest, mut start) = (Vec::with_capacity(x.len()), None);
        for t in x.drain(..) {
            if is_marker(&t, name, "_BEGIN") {
                start = Some(rest.len());
            }
            let end = is_marker(&t, name, "_END");
            rest.push(t);
            if let Some(start) = start.take_if(|_| end) {
                rest.truncate(start);
            }
        }
        *x = rest;
    }
    x.retain(|t| !is_marker(t, COLUMN_INFO, "_BEGIN"));
}

/// The columns of an MTEXT whose second and later columns are MTEXTs of their own, as AutoCAD
/// writes them before R2018: the column width, the total width, which those MTEXTs give as
/// theirs, and their handles. None when the record has column groups: then all the text is in it.
pub(crate) fn linked_columns(tags: &[Tag]) -> Option<(f64, f64, Vec<Handle>)> {
    let x = crate::dxf_ext::xdata(tags, "ACAD");
    let handles: Vec<Handle> =
        x.get(run(x, LINKED_COLUMNS)?)?.iter().filter(|t| t.code == 1005).filter_map(|t| Handle::parse_hex(&t.str())).collect();
    if handles.is_empty() || read_group_columns(tags).is_some() {
        return None;
    }
    let value = |code: i64| run_value(x, COLUMN_INFO, code).and_then(|i| x.get(i)).map_or(0.0, |t| finite(t.f64()).max(0.0));
    let (width, count) = (value(48), (handles.len() + 1) as f64);
    Some((width, count * width + (count - 1.0) * value(49), handles))
}

/// The MTEXTs that others of `entities` have as their second and later columns.
pub(crate) fn linked_texts<'a>(entities: impl Iterator<Item = &'a Entity>) -> HashSet<Handle> {
    entities
        .filter(|e| matches!(&e.kind, EntityKind::MText(t) if t.columns.is_none()))
        .map(|e| &e.common.xdata)
        .filter(|x| x.iter().any(|t| t.value.trim_start().starts_with(LINKED_COLUMNS)))
        .filter_map(|x| linked_columns(&x.iter().map(crate::dxf_raw::tag).collect::<Vec<_>>()))
        .flat_map(|(_, _, handles)| handles)
        .collect()
}

/// The xdata that says the width of one of the [`linked_texts`] is its own ([`OWN_WIDTH`]).
pub(crate) fn own_width_xdata() -> Vec<Tag> {
    vec![Tag::s(1001, crate::dxf_ext::APP), Tag::s(1000, OWN_WIDTH)]
}

fn has_own_width(tags: &[Tag]) -> bool {
    crate::dxf_ext::xdata(tags, crate::dxf_ext::APP).iter().any(|t| t.code == 1000 && t.str_ref().is_some_and(|s| s.trim() == OWN_WIDTH))
}

/// Give the MTEXTs that are the second and later columns of another ([`linked_columns`]) their
/// column's width: AutoCAD gives them the total width of all columns, and wrapped at that they
/// would be drawn over each other. One whose width is another keeps it, and so does one CADCraft
/// wrote ([`own_width_xdata`]): there the total may be the width the user gave it.
pub(crate) fn narrow_linked_columns(secs: &[SectionRef<'_>], d: &mut Drawing) {
    let mut widths: HashMap<Handle, (f64, f64)> = HashMap::new();
    let mut own_width: HashSet<Handle> = HashSet::new();
    for s in secs.iter().filter(|s| matches!(s.name, "ENTITIES" | "BLOCKS")) {
        for record in s.tags.chunk_by(|_, next| next.code != 0) {
            let Some((kind, tags)) = record.split_first() else { continue };
            if kind.str_ref().is_none_or(|k| k.trim() != "MTEXT") {
                continue;
            }
            if has_own_width(tags) {
                own_width.extend(tags.iter().find(|t| t.code == 5).and_then(|t| Handle::parse_hex(&t.str())));
            }
            if let Some((width, total, handles)) = linked_columns(tags)
                && width > 0.0
                && total.is_finite()
            {
                widths.extend(handles.into_iter().map(|h| (h, (width, total))));
            }
        }
    }
    widths.retain(|h, _| !own_width.contains(h));
    if widths.is_empty() {
        return;
    }
    let narrower = |e: &Entity| match &e.kind {
        EntityKind::MText(t) => widths.get(&e.handle).filter(|(_, total)| (t.width - total).abs() <= 1e-6 * total).map(|(w, _)| *w),
        _ => None,
    };
    let narrow = |e: &mut Entity, w: f64| {
        if let EntityKind::MText(t) = &mut e.kind {
            t.width = w;
        }
    };
    d.model.modify_each(narrower, narrow);
    for l in &mut d.layouts {
        l.entities.modify_each(narrower, narrow);
    }
    for b in d.blocks.values_mut() {
        Arc::make_mut(b).entities.modify_each(narrower, narrow);
    }
}

/// Give the column definition kept in `ACAD` xdata `x` the column width `width`, when the other
/// columns are MTEXTs of their own.
pub(crate) fn set_linked_width(x: &mut [Tag], width: f64) {
    if run(x, LINKED_COLUMNS).is_some()
        && let Some(t) = run_value(x, COLUMN_INFO, 48).and_then(|i| x.get_mut(i))
    {
        *t = Tag::f(1040, width);
    }
}

/// The columns and the column width in an MTEXT's `ACAD` xdata.
fn read_xdata_columns(tags: &[Tag]) -> Option<(MTextColumns, f64)> {
    let x = crate::dxf_ext::xdata(tags, "ACAD");
    let value = |code: i64| run_value(x, COLUMN_INFO, code).and_then(|i| x.get(i));
    let kind = column_kind(value(75)?.i64())?;
    let heights: Vec<f64> = run_value(x, COLUMN_INFO, 50)
        .and_then(|i| x.get(i + 1..))
        .into_iter()
        .flatten()
        .take_while(|t| t.code == 1040)
        .take(MAX_COLUMNS)
        .map(|t| finite(t.f64()).max(0.0))
        .collect();
    let positive = |t: Option<&Tag>| t.map_or(0.0, |t| finite(t.f64()).max(0.0));
    let auto_height = value(79).is_some_and(|t| t.i64() != 0);
    let manual = kind == MTextColumnType::Dynamic && !auto_height;
    let count = value(76).filter(|_| !manual || heights.is_empty()).map_or(heights.len() as i64, Tag::i64);
    let owned = own(tags);
    let own_46 = owned.iter().find(|t| t.code == 46 && finite(t.f64()) > 0.0);
    let defined = positive(own_46.or_else(|| run_value(x, DEFINED_HEIGHT, 46).and_then(|i| x.get(i))));
    let c = MTextColumns {
        kind,
        count: u16::try_from(count.clamp(1, MAX_COLUMNS as i64)).unwrap_or(1),
        gutter: positive(value(49)),
        height: if manual { heights.iter().copied().fold(0.0, f64::max) } else { defined },
        auto_height,
        heights: if manual { heights } else { Vec::new() },
        flow_reversed: value(78).is_some_and(|t| t.i64() != 0),
    };
    Some((c, positive(value(48))))
}

/// The `ACAD` xdata of an MTEXT with columns before R2018, as AutoCAD writes it, but with all the
/// text in the one MTEXT.
pub(crate) fn columns_xdata(t: &MText) -> Vec<Tag> {
    let Some(c) = &t.columns else { return Vec::new() };
    let manual = c.kind == MTextColumnType::Dynamic && !c.auto_height;
    let count = if manual { c.heights.len() } else { usize::from(c.count) }.clamp(1, MAX_COLUMNS);
    let int = |code: i64, v: i64| [Tag::i(1070, code), Tag::i(1070, v)];
    let real = |code: i64, v: f64| [Tag::i(1070, code), Tag::f(1040, v)];
    let marker = |name: &str, end: &str| Tag::s(1000, format!("{name}{end}"));
    let mut x = vec![Tag::s(1001, "ACAD"), marker(COLUMN_INFO, "_BEGIN")];
    x.extend(int(75, if c.kind == MTextColumnType::Dynamic { 2 } else { 1 }));
    x.extend(int(79, i64::from(c.auto_height)));
    x.extend(int(76, count as i64));
    x.extend(int(78, i64::from(c.flow_reversed)));
    x.extend(real(48, t.width));
    x.extend(real(49, c.gutter));
    if manual {
        x.extend(int(50, c.heights.len().min(MAX_COLUMNS) as i64));
        x.extend(c.heights.iter().take(MAX_COLUMNS).map(|h| Tag::f(1040, *h)));
    }
    x.push(marker(COLUMN_INFO, "_END"));
    if !manual {
        x.push(marker(DEFINED_HEIGHT, "_BEGIN"));
        x.extend(real(46, c.height));
        x.push(marker(DEFINED_HEIGHT, "_END"));
    }
    x
}

fn column_kind(group_75: i64) -> Option<MTextColumnType> {
    match group_75 {
        1 => Some(MTextColumnType::Static),
        2 => Some(MTextColumnType::Dynamic),
        _ => None,
    }
}

/// The columns of an MTEXT, and the column width (group 48) when there are columns. None for one
/// whose other columns are MTEXTs of their own: it holds the text of the first only.
pub(crate) fn read_columns(tags: &[Tag]) -> Option<(MTextColumns, f64)> {
    if linked_columns(tags).is_some() {
        return None;
    }
    read_group_columns(tags).or_else(|| read_xdata_columns(tags))
}

/// The position in `tags` of the group 48 that [`read_columns`] takes as the column width: the
/// first one after the first column type (75), when that type is a column type. None for an
/// MTEXT without columns of this kind, whose 48 is the linetype scale.
pub(crate) fn column_width_index(tags: &[Tag]) -> Option<usize> {
    // An application's group 101 does not begin the embedded object.
    let mut own_tags = super::common::outside_app(tags).take_while(|(_, t)| t.code != 101);
    let (_, kind) = own_tags.find(|(_, t)| t.code == 75)?;
    column_kind(kind.i64())?;
    own_tags.find(|(_, t)| t.code == 48).map(|(i, _)| i)
}

fn read_group_columns(tags: &[Tag]) -> Option<(MTextColumns, f64)> {
    let owned = own(tags);
    let own_tags: Vec<&Tag> = owned.iter().collect();
    let Some(start) = own_tags.iter().position(|t| t.code == 75) else { return read_embedded_columns(tags) };
    let tags = own_tags;
    let kind = column_kind(tags.get(start)?.i64())?;
    let cols = tags.get(start..).unwrap_or_default();
    let first = |code: i32| cols.iter().find(|t| t.code == code).copied();
    // The first 50 is the number of heights that follow, unless the file predates the count
    // (CADCraft up to f536bf4 wrote the n heights of group 76 alone).
    let fifties = cols.iter().filter(|t| t.code == 50);
    let counted = first(76).is_some_and(|t| fifties.clone().count() as i64 - 1 == t.i64());
    let heights: Vec<f64> = fifties.skip(usize::from(counted)).take(MAX_COLUMNS).map(|t| finite(t.f64()).max(0.0)).collect();
    let count = first(76).map(Tag::i64).unwrap_or(heights.len() as i64).clamp(1, MAX_COLUMNS as i64);
    let auto_height = first(79).map(Tag::i64).unwrap_or(0) != 0;
    let defined = tags.iter().find(|t| t.code == 46).map(|t| finite(t.f64()).max(0.0)).unwrap_or(0.0);
    let manual = kind == MTextColumnType::Dynamic && !auto_height;
    let height = if manual { heights.iter().copied().fold(0.0, f64::max) } else { heights.first().copied().filter(|h| *h > 0.0).unwrap_or(defined) };
    let c = MTextColumns {
        kind,
        count: u16::try_from(count).unwrap_or(1),
        gutter: first(49).map(|t| finite(t.f64()).max(0.0)).unwrap_or(0.0),
        height,
        auto_height,
        heights: if manual { heights } else { Vec::new() },
        flow_reversed: first(78).map(Tag::i64).unwrap_or(0) != 0,
    };
    Some((c, first(48).map(|t| finite(t.f64()).max(0.0)).unwrap_or(0.0)))
}

/// The columns of an R2018 MTEXT, from its embedded object (group 101), whose groups reuse
/// MTEXT's codes: 71 type, 72 count, 44 column width, 45 gutter, 73 auto height, 74 flow
/// reversed, 46 heights. The column width is also the MTEXT's width.
fn read_embedded_columns(tags: &[Tag]) -> Option<(MTextColumns, f64)> {
    // The object's own groups: an application-defined group in it may hold any code.
    let obj: Vec<&Tag> = outside_apps(tags.get(embedded_at(tags)? + 1..)?).map(|(_, t)| t).collect();
    let first = |code: i32| obj.iter().find(|t| t.code == code).copied();
    let kind = column_kind(first(71)?.i64())?;
    let heights: Vec<f64> = obj.iter().filter(|t| t.code == 46).take(MAX_COLUMNS).map(|t| finite(t.f64()).max(0.0)).collect();
    let auto_height = first(73).map(Tag::i64).unwrap_or(0) != 0;
    let manual = kind == MTextColumnType::Dynamic && !auto_height;
    // The column height: the entity's own 46 (defined height), else the object's 41 or first 46.
    let own_46 = own(tags).iter().find(|t| t.code == 46).map(|t| finite(t.f64()).max(0.0));
    let defined = [own_46, first(41).map(|t| finite(t.f64())), heights.first().copied()].into_iter().flatten().find(|h| *h > 0.0).unwrap_or(0.0);
    // A dynamic auto-height object stores 0 columns in 72: the count follows from the total width
    // (42 = n * 44 + (n - 1) * 45).
    let [width, gutter, total] = [44, 45, 42].map(|g| first(g).map_or(0.0, |t| finite(t.f64())));
    let count = match first(72).map(Tag::i64) {
        Some(n) if n > 0 => n,
        Some(_) if width + gutter > 0.0 && total > 0.0 => ((total + gutter) / (width + gutter)).round() as i64,
        _ => 1,
    };
    let c = MTextColumns {
        kind,
        count: u16::try_from(count.clamp(1, MAX_COLUMNS as i64)).unwrap_or(1),
        gutter: first(45).map(|t| finite(t.f64()).max(0.0)).unwrap_or(0.0),
        height: if manual { heights.iter().copied().fold(0.0, f64::max) } else { defined },
        auto_height,
        heights: if manual { heights } else { Vec::new() },
        flow_reversed: first(74).map(Tag::i64).unwrap_or(0) != 0,
    };
    Some((c, first(44).map(|t| finite(t.f64()).max(0.0)).unwrap_or(0.0)))
}

/// The column groups of an MTEXT with columns: the legacy groups 75/76/78/79/48/49/50 before
/// R2018, an embedded object (group 101) from R2018 on, which reads those as the entity's own.
pub(crate) fn column_tags(t: &MText, embedded: bool) -> Vec<Tag> {
    let Some(c) = &t.columns else { return Vec::new() };
    let manual = c.kind == MTextColumnType::Dynamic && !c.auto_height;
    let heights: Vec<f64> = if manual { c.heights.clone() } else { vec![c.height; usize::from(c.count.max(1))] };
    let count = if manual { heights.len().max(1) } else { usize::from(c.count.max(1)) };
    if embedded {
        let (sin, cos) = t.rotation.sin_cos();
        let total_width = t.width * count as f64 + c.gutter * (count as f64 - 1.0);
        // The column height (static, and dynamic with auto height) is the entity's group 46.
        let height = if manual { heights.iter().copied().fold(0.0, f64::max) } else { c.height };
        let mut v = vec![
            Tag::f(46, height),
            Tag::s(101, "Embedded Object"),
            Tag::i(70, 1),
            Tag::f(10, cos),
            Tag::f(20, sin),
            Tag::f(30, 0.0),
            Tag::f(11, t.insert.x),
            Tag::f(21, t.insert.y),
            Tag::f(31, t.insert.z),
            Tag::f(40, t.width),
            Tag::f(41, height),
            Tag::f(42, total_width),
            Tag::f(43, height),
            Tag::i(71, if c.kind == MTextColumnType::Dynamic { 2 } else { 1 }),
            Tag::i(72, count as i64),
            Tag::f(44, t.width),
            Tag::f(45, c.gutter),
            Tag::i(73, i64::from(c.auto_height)),
            Tag::i(74, i64::from(c.flow_reversed)),
        ];
        if manual {
            v.extend(heights.into_iter().map(|h| Tag::f(46, h)));
        }
        return v;
    }
    let mut v = vec![
        Tag::i(75, if c.kind == MTextColumnType::Dynamic { 2 } else { 1 }),
        Tag::i(76, count as i64),
        Tag::i(78, i64::from(c.flow_reversed)),
        Tag::i(79, i64::from(c.auto_height)),
        Tag::f(48, t.width),
        Tag::f(49, c.gutter),
    ];
    // No count for an empty list: a lone 50 = 0 would read back as one height of 0.
    if !heights.is_empty() {
        v.push(Tag::i(50, heights.len() as i64));
    }
    v.extend(heights.into_iter().map(|h| Tag::f(50, h)));
    v
}
