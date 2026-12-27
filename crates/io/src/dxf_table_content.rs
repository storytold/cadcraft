//! The second copy of a table's cells. DXF Reference, ACAD_TABLE and TABLECONTENT: a table can
//! have a TABLECONTENT object with its cells' values and formats, which an XRECORD in the table's
//! extension dictionary names (`ACAD_XREC_ROUNDTRIP`, from `102 ACAD_ROUNDTRIP_2008_TABLE_ENTITY`
//! on). CADCraft keeps it with the other data it does not model and writes it back as read, so a
//! table edited since then must not leave with the cells it had (#5217).
//!
//! Reading remembers each such table ([`read`], [`cadcraft_doc::foreign::Foreign::tables`]).
//! Saving compares the table with that ([`prepare`]). One that is as it was keeps its object. With
//! the same rows and columns, the object gets the new texts, sizes and merged cells, and keeps the
//! rest: the formats of the cells, and the TABLEGEOMETRY object next to it as read. A table with
//! other rows, columns, styles or text heights goes without the objects: nothing says which of its
//! old rows is which now, and the object has its styles in forms of its own. The table itself says
//! it all.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, KeptTable, owner_of};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, RawTag, Table, TableCell};

use crate::dxf_clip::{Index, entry, index, object, raw, remove_entry};

/// The entry of the table's extension dictionary, and the mark its part of the record starts with.
const RECORD_KEY: &str = "ACAD_XREC_ROUNDTRIP";
const MARK: &str = "ACAD_ROUNDTRIP_2008_TABLE_ENTITY";
/// The record of the named object dictionary that lists the objects with such records.
const LIST_KEY: &str = "ACDB_RECOMPOSE_DATA";

/// Every entity of the drawing, those of its blocks too.
fn entities(d: &Drawing) -> impl Iterator<Item = &Entity> {
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    spaces.flat_map(|s| s.iter()).map(|e| e.as_ref())
}

fn is(t: &RawTag, code: i32, value: &str) -> bool {
    t.code == code && t.value.trim() == value
}

/// Where a table's content is kept.
struct Place {
    /// The extension dictionary, the record in it and the content object.
    dictionary: Handle,
    record: Handle,
    content: Handle,
    /// The table's part of the record.
    part: Range<usize>,
}

fn place(f: &Foreign, idx: &Index, table: Handle) -> Option<Place> {
    let dictionary = f.entities.get(&table)?.xdict?;
    let record = entry(&object(f, idx, dictionary)?.tags, RECORD_KEY)?;
    let tags = &object(f, idx, record).filter(|o| o.kind.eq_ignore_ascii_case("XRECORD"))?.tags;
    let start = tags.iter().position(|t| is(t, 102, MARK))?;
    let end = tags.iter().skip(start + 1).position(|t| t.code == 102).map_or(tags.len(), |n| start + 1 + n);
    let content = tags.get(start..end)?.iter().find(|t| t.code == 360).and_then(|t| Handle::parse_hex(t.value.trim()))?;
    object(f, idx, content).filter(|o| o.kind.eq_ignore_ascii_case("TABLECONTENT"))?;
    Some(Place { dictionary, record, content, part: start..end })
}

/// Whether the values of a content object are in the form of DXF 2007 and later. One without a
/// value is taken to have the form of its file's `version` (`$ACADVER`).
fn modern_values(tags: &[RawTag], version: Option<&str>) -> bool {
    let first = tags.windows(2).find_map(|w| match w {
        [a, b] if is(a, 300, "VALUE") => Some(b.code == 93),
        _ => None,
    });
    first.unwrap_or_else(|| version.is_none_or(|v| v.trim() >= "AC1021"))
}

/// Remember the tables that have a content object as they are now, just read.
pub(crate) fn read(d: &mut Drawing) {
    if !d.foreign.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("TABLECONTENT")) {
        return;
    }
    let idx = index(&d.foreign);
    let tables = entities(d).filter_map(|e| {
        let EntityKind::Table(t) = &e.kind else { return None };
        let content = object(&d.foreign, &idx, place(&d.foreign, &idx, e.handle)?.content)?;
        let modern_values = modern_values(&content.tags, d.foreign.version.as_deref());
        Some((e.handle, Arc::new(KeptTable { table: Table { kept: None, ..t.clone() }, modern_values })))
    });
    let tables = tables.collect();
    Arc::make_mut(&mut d.foreign).tables = tables;
}

/// Whether `now` says nothing the content object of `was` does not say. Where the table is, how it
/// is broken into parts and the file its cells come from are not in the object.
fn same_content(was: &Table, now: &Table) -> bool {
    was.col_widths == now.col_widths && was.row_heights == now.row_heights && was.cells == now.cells && same_grid(was, now)
}

/// Whether each cell of `now` is the cell of `was` in the same row and column, in the same style.
fn same_grid(was: &Table, now: &Table) -> bool {
    was.col_widths.len() == now.col_widths.len()
        && was.row_heights.len() == now.row_heights.len()
        && was.cells.iter().map(Vec::len).eq(now.cells.iter().map(Vec::len))
        && was.style == now.style
        && was.text_height == now.text_height
        && (was.title, was.header) == (now.title, now.header)
        && was.row_styles == now.row_styles
        && was.cells.iter().flatten().map(|c| (&c.style, c.text_height)).eq(now.cells.iter().flatten().map(|c| (&c.style, c.text_height)))
}

/// A copy of `d` whose kept data holds the content of the tables as they are now. `None` when no
/// table with a content object was edited.
pub(crate) fn prepare(d: &Drawing) -> Option<Drawing> {
    if d.foreign.tables.is_empty() {
        return None;
    }
    let edited: Vec<(Handle, &KeptTable, &Table)> = entities(d)
        .filter_map(|e| match (&e.kind, d.foreign.tables.get(&e.handle)) {
            (EntityKind::Table(now), Some(was)) if !same_content(&was.table, now) => Some((e.handle, was.as_ref(), now)),
            _ => None,
        })
        .collect();
    if edited.is_empty() {
        return None;
    }
    let mut out = d.clone();
    let f = Arc::make_mut(&mut out.foreign);
    let idx = index(f);
    // The objects that go (saving leaves out what they own), and the tables without a record.
    let mut gone: HashSet<Handle> = HashSet::new();
    let mut left_out: HashSet<Handle> = HashSet::new();
    for (table, was, now) in edited {
        let Some(at) = place(f, &idx, table) else { continue };
        let updated = if same_grid(&was.table, now) { object(f, &idx, at.content).and_then(|o| updated(&o.tags, was, now)) } else { None };
        match updated {
            Some((tags, fields)) => {
                if let Some(o) = idx.get(&at.content).and_then(|i| f.objects.get_mut(*i)) {
                    o.tags = tags;
                }
                gone.extend(fields);
            }
            None => {
                if leave_out(f, &idx, table, &at, &mut gone) {
                    left_out.insert(table);
                }
            }
        }
    }
    if !left_out.is_empty() {
        unlist(f, &idx, &left_out, &mut gone);
    }
    f.objects.retain(|o| !gone.contains(&o.handle));
    Some(out)
}

/// Take the table's part out of the record, with the objects of the record it names (a table
/// copied in the Block Editor names the geometry of the one it is a copy of); the record goes when
/// it holds nothing else, and so does the extension dictionary. Whether the record goes.
fn leave_out(f: &mut Foreign, idx: &Index, table: Handle, at: &Place, gone: &mut HashSet<Handle>) -> bool {
    let Some(record) = idx.get(&at.record).and_then(|i| f.objects.get_mut(*i)) else { return false };
    let part: Vec<RawTag> = record.tags.drain(at.part.clone()).collect();
    let empty = !record.tags.iter().any(|t| t.code == 102 && !t.value.trim().starts_with(['{', '}']));
    let named = part.iter().filter(|t| t.code == 360 || t.code == 361).filter_map(|t| Handle::parse_hex(t.value.trim()));
    gone.extend(named.filter(|h| object(f, idx, *h).and_then(|o| owner_of(&o.tags)) == Some(at.record)));
    if !empty {
        return false;
    }
    gone.insert(at.record);
    let Some(dictionary) = idx.get(&at.dictionary).and_then(|i| f.objects.get_mut(*i)) else { return true };
    remove_entry(&mut dictionary.tags, RECORD_KEY);
    if !dictionary.tags.iter().any(|t| t.code == 3) {
        gone.insert(at.dictionary);
        if let Some(x) = f.entities.get_mut(&table) {
            x.xdict = None;
        }
        if f.entities.get(&table).is_some_and(|x| x.is_empty()) {
            f.entities.remove(&table);
        }
    }
    true
}

/// Take `tables` off the list of the objects with such records; an empty list goes.
fn unlist(f: &mut Foreign, idx: &Index, tables: &HashSet<Handle>, gone: &mut HashSet<Handle>) {
    let Some(list) = f.dictionary.iter().find(|(k, _)| k.eq_ignore_ascii_case(LIST_KEY)).map(|(_, h)| *h) else { return };
    let Some(record) = idx.get(&list).and_then(|i| f.objects.get_mut(*i)) else { return };
    // Its owner and reactors are handles of group 330 too, before its own subclass.
    let Some(start) = record.tags.iter().position(|t| is(t, 100, "AcDbXrecord")) else { return };
    let mut n = 0;
    record.tags.retain(|t| {
        n += 1;
        n <= start || t.code != 330 || !Handle::parse_hex(t.value.trim()).is_some_and(|h| tables.contains(&h))
    });
    if !record.tags.iter().skip(start).any(|t| t.code == 330) {
        gone.insert(list);
        f.dictionary.retain(|(_, h)| *h != list);
    }
}

/// The groups of a content object with what changed from `was` to `now`, tables of the same rows
/// and columns, and the fields only the cells with another text now showed. `None` when the object
/// has another number of cells, rows or columns.
fn updated(tags: &[RawTag], was: &KeptTable, now: &Table) -> Option<(Vec<RawTag>, Vec<Handle>)> {
    let KeptTable { table: was, modern_values } = was;
    let cells = cells(tags);
    let texts: Vec<(&TableCell, &TableCell)> = was.cells.iter().flatten().zip(now.cells.iter().flatten()).collect();
    let sizes = |end: &str| -> Vec<usize> {
        // A size (40) is the last group of its column or row.
        let ends = tags.iter().enumerate().filter(|(_, t)| is(t, 309, end)).filter_map(|(i, _)| i.checked_sub(1));
        ends.filter(|i| tags.get(*i).is_some_and(|t| t.code == 40)).collect()
    };
    let (columns, rows) = (sizes("TABLECOLUMN_END"), sizes("TABLEROW_END"));
    if cells.len() != texts.len() || columns.len() != was.col_widths.len() || rows.len() != was.row_heights.len() {
        return None;
    }
    // What takes the place of which groups, by where those start.
    let mut changes: HashMap<usize, (usize, Vec<RawTag>)> = HashMap::new();
    let (mut fields, mut shown) = (BTreeSet::new(), BTreeSet::new());
    for (at, (old, new)) in cells.iter().zip(&texts) {
        let contents = tags.get(at.clone())?;
        if old.text == new.text {
            shown.extend(content_fields(contents));
        } else {
            fields.extend(content_fields(contents));
            changes.insert(at.start, (at.end, content(&new.text, format(contents), *modern_values)));
        }
    }
    fields.retain(|h| !shown.contains(h));
    let widths = columns.iter().zip(was.col_widths.iter().zip(&now.col_widths));
    for (i, (old, new)) in widths.chain(rows.iter().zip(was.row_heights.iter().zip(&now.row_heights))) {
        if old != new {
            changes.insert(*i, (*i + 1, vec![raw(40, new)]));
        }
    }
    if was.cells.iter().flatten().map(|c| c.merged).ne(now.cells.iter().flatten().map(|c| c.merged)) {
        let at = merges(tags)?;
        changes.insert(at.start, (at.end, merged_cells(now)));
    }
    if !fields.is_empty() {
        // Only the table's own: a field it does not list is another object's.
        let (at, rest, listed) = field_list(tags, &fields)?;
        changes.insert(at.start, (at.end, rest));
        fields = listed;
    }
    let mut out = Vec::with_capacity(tags.len());
    let mut i = 0;
    while let Some(t) = tags.get(i) {
        match changes.remove(&i) {
            Some((end, new)) => {
                out.extend(new);
                i = end.max(i + 1);
            }
            None => {
                out.push(t.clone());
                i += 1;
            }
        }
    }
    Some((out, fields.into_iter().collect()))
}

/// The groups of each cell that hold its contents: their count (95) and up to the cell's end. A
/// cell's own text can read like any of the marks but not in their group: `309` holds only marks.
fn cells(tags: &[RawTag]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tags.len() {
        let starts = matches!(tags.get(i..i + 2), Some([a, b]) if is(a, 300, "CELL") && is(b, 1, "LINKEDTABLEDATACELL_BEGIN"));
        if !starts {
            i += 1;
            continue;
        }
        let Some(end) = tags.iter().skip(i).position(|t| is(t, 309, "LINKEDTABLEDATACELL_END")).map(|n| i + n) else { break };
        if let Some(count) = (i..end).find(|n| tags.get(*n).is_some_and(|t| t.code == 95)) {
            out.push(count..end);
        }
        i = end;
    }
    out
}

/// The fields among a cell's contents: a content of type 2 is a field, named in group 340.
fn content_fields(contents: &[RawTag]) -> Vec<Handle> {
    let field = |w: &[RawTag]| match w {
        [a, b, c] if is(a, 1, "CELLCONTENT_BEGIN") && is(b, 90, "2") && c.code == 340 => Handle::parse_hex(c.value.trim()),
        _ => None,
    };
    contents.windows(3).filter_map(field).filter(|h| h.0 != 0).collect()
}

/// The format of a cell's first content.
fn format(contents: &[RawTag]) -> Option<&[RawTag]> {
    let start = contents.iter().position(|t| is(t, 309, "CELLCONTENT_END"))? + 1;
    let end = contents.iter().position(|t| is(t, 309, "FORMATTEDCELLCONTENT_END"))? + 1;
    contents.get(start..end)
}

/// The contents of a cell that shows `text`; `format`: how, when the cell had a format. `modern`:
/// in the form of DXF 2007 and later. A cell without text has no contents, unless its content had
/// a format of its own: that is for the next text, and goes with an empty one.
fn content(text: &str, format: Option<&[RawTag]>, modern: bool) -> Vec<RawTag> {
    // Its first group is the mark, the second its flags (170).
    let own_format = format.and_then(|f| f.get(1)).is_some_and(|t| t.code == 170 && t.value.trim() != "0");
    if text.is_empty() && !own_format {
        return vec![raw(95, 0)];
    }
    let mut out = vec![raw(95, 1), raw(302, "CONTENT"), raw(1, "CELLCONTENT_BEGIN"), raw(90, 1), raw(300, "VALUE")];
    if modern {
        out.push(raw(93, 0));
    }
    out.push(raw(90, 4));
    // In pieces as in the table's own groups: the last one is group 1.
    let chars: Vec<char> = text.chars().collect();
    let mut pieces: Vec<String> = chars.chunks(250).map(|piece| piece.iter().collect()).collect();
    let last = pieces.pop().unwrap_or_default();
    out.extend(pieces.into_iter().map(|piece| raw(2, piece)));
    out.push(raw(1, last));
    if modern {
        out.extend([raw(94, 0), raw(300, ""), raw(302, "")]);
    }
    out.extend([raw(304, "ACVALUE_END"), raw(91, 0), raw(309, "CELLCONTENT_END")]);
    match format {
        Some(format) => out.extend_from_slice(format),
        None => out.extend([raw(1, "FORMATTEDCELLCONTENT_BEGIN"), raw(170, 0), raw(309, "FORMATTEDCELLCONTENT_END")]),
    }
    out
}

/// The groups of the merged cells: their count (90) and the ranges, up to the last subclass.
fn merges(tags: &[RawTag]) -> Option<Range<usize>> {
    let end = tags.iter().rposition(|t| is(t, 100, "AcDbTableContent"))?;
    let start = tags.get(..end)?.iter().rposition(|t| is(t, 309, "TABLEFORMAT_END"))? + 1;
    tags.get(start).filter(|t| t.code == 90).map(|_| start..end)
}

/// Those groups for the merged cells of `t`: first row, first column, last row, last column.
fn merged_cells(t: &Table) -> Vec<RawTag> {
    let mut ranges = Vec::new();
    for (r, row) in t.cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let Some((rows, columns)) = cell.merged.filter(|m| *m != (1, 1)) else { continue };
            let last = |first: usize, n: u32, all: usize| (first + (n as usize).max(1) - 1).min(all.saturating_sub(1));
            ranges.push([r, c, last(r, rows, t.cells.len()), last(c, columns, row.len())]);
        }
    }
    let mut out = vec![raw(90, ranges.len())];
    out.extend(ranges.iter().flat_map(|range| range.iter().zip(91..).map(|(v, code)| raw(code, v))));
    out
}

/// The groups that list the table's fields (their count, 92, and handles), those without `fields`,
/// and which of `fields` were among them.
fn field_list(tags: &[RawTag], fields: &BTreeSet<Handle>) -> Option<(Range<usize>, Vec<RawTag>, BTreeSet<Handle>)> {
    let end = tags.iter().position(|t| is(t, 100, "AcDbFormattedTableData"))?;
    let start = tags.get(..end)?.iter().rposition(|t| t.code == 92)?;
    let (mut kept, mut listed) = (Vec::new(), BTreeSet::new());
    for t in tags.get(start + 1..end)? {
        match Handle::parse_hex(t.value.trim()).filter(|h| t.code == 360 && fields.contains(h)) {
            Some(h) => _ = listed.insert(h),
            None => kept.push(t.clone()),
        }
    }
    let count = kept.iter().filter(|t| t.code == 360).count();
    Some((start..end, std::iter::once(raw(92, count)).chain(kept).collect(), listed))
}
