//! The second copy of a table's cells. DXF Reference, ACAD_TABLE and TABLECONTENT: a table can
//! have a TABLECONTENT object with its cells' values and formats, which an XRECORD in the table's
//! extension dictionary names (`ACAD_XREC_ROUNDTRIP`, from `102 ACAD_ROUNDTRIP_2008_TABLE_ENTITY`
//! on). CADCraft keeps it with the other data it does not model and writes it back as read, so a
//! table edited since then must not leave with the cells it had (#5217).
//!
//! Reading remembers each such table ([`read`], [`cadcraft_doc::foreign::Foreign::tables`]).
//! Saving compares the table with that ([`prepare`]). One that is as it was keeps its object. With
//! as many rows and columns, the object gets what changed (texts, sizes, merged cells, styles, text
//! heights) and keeps the rest: fields, blocks and formats of the cells, and the TABLEGEOMETRY
//! object next to it as read. When a row or column was taken out and another put in, the cells that
//! are not where they were are written as new ones, without what the object had in their place
//! ([`Table::row_in_place`]). A table with more or fewer rows or columns goes without the objects.
//!
//! The table's own text height is not in the object, as it is not in the table's groups: it scales
//! the heights of the cells ([`Table::text_height`]), which both have before that. A height given
//! to a row in the object would come back from a DWG as each cell's own, and be scaled once more.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, KeptTable, TABLE_BLOCK, TABLE_FIELD, owner_of};
use cadcraft_doc::{CellStyle, Drawing, Entity, EntityKind, Handle, RawTag, Table, TableCell, positional_cell_style};

use crate::dxf_clip::{Free, Index, entry, index, object, raw, remove_entry};

/// The entry of the table's extension dictionary, and the mark its part of the record starts with.
const RECORD_KEY: &str = "ACAD_XREC_ROUNDTRIP";
const MARK: &str = "ACAD_ROUNDTRIP_2008_TABLE_ENTITY";
/// The record of the named object dictionary that lists the objects with such records.
const LIST_KEY: &str = "ACDB_RECOMPOSE_DATA";
/// What a kept reference to a table style is known by, with the style's name.
const STYLE_ROLE: &str = "NOD/ACAD_TABLESTYLE";
/// The bit of a format's override flags that says it has a text height of its own.
const TEXT_HEIGHT: i64 = 0x80;

/// Every entity of the drawing, those of its blocks too.
fn entities(d: &Drawing) -> impl Iterator<Item = &Entity> {
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    spaces.flat_map(|s| s.iter()).map(|e| e.as_ref())
}

fn is(t: &RawTag, code: i32, value: &str) -> bool {
    t.code == code && t.value.trim() == value
}

/// A cell of a table: the table, and the row and column it had when the table was read.
pub type TablePlace = (Handle, usize, usize);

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

/// Whether two lengths are the same, but for the rounding of the matrix that turned or mirrored the
/// table.
fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

fn same_lengths(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_length(*a, *b))
}

/// Whether `now` says nothing the content object of `was` does not say. Where the table is, how it
/// is broken into parts, the file its cells come from and its own text height are not in the object.
fn same_content(was: &Table, now: &Table) -> bool {
    same_lengths(&was.col_widths, &now.col_widths)
        && same_lengths(&was.row_heights, &now.row_heights)
        && was.cells == now.cells
        && was.style == now.style
        && (was.title, was.header) == (now.title, now.header)
        && was.row_styles == now.row_styles
}

/// Whether `now` has as many rows and columns as `was`.
fn same_grid(was: &Table, now: &Table) -> bool {
    was.col_widths.len() == now.col_widths.len()
        && was.row_heights.len() == now.row_heights.len()
        && was.cells.iter().map(Vec::len).eq(now.cells.iter().map(Vec::len))
}

/// A kept reference to the table style `name`; `None` when the drawing has no such style.
fn style_reference(d: &Drawing, f: &mut Foreign, free: &mut Option<Free>, name: &str) -> Option<Handle> {
    d.table_styles.by_name(name)?;
    let role = (STYLE_ROLE.to_string(), name.trim().to_ascii_uppercase());
    let h = free.get_or_insert_with(|| Free::new(d)).take();
    f.targets.insert(h, role);
    Some(h)
}

/// The record of a table's extension dictionary, whether or not it has a content object.
fn record(f: &Foreign, idx: &Index, table: Handle) -> Option<Handle> {
    entry(&object(f, idx, f.entities.get(&table)?.xdict?)?.tags, RECORD_KEY)
}

/// The TABLEGEOMETRY object a table's record names.
fn geometry(f: &Foreign, idx: &Index, at: &Place) -> Option<Handle> {
    let part = object(f, idx, at.record)?.tags.get(at.part.clone())?;
    part.iter().find(|t| t.code == 361).and_then(|t| Handle::parse_hex(t.value.trim()))
}

/// The geometry objects whose table is no longer there or goes without its objects, while the
/// record of another names them too, which `records` has: a table copied in the Block Editor names
/// the geometry of the one it is a copy of. With the record each belonged to and the one it gets.
/// `used`: the records that stay with their table.
fn heirs(f: &Foreign, idx: &Index, records: &[(Handle, Handle)], used: &HashSet<Handle>) -> Vec<(Handle, Handle, Handle)> {
    let mut found: HashSet<Handle> = HashSet::new();
    let orphan = |h: Handle| {
        // A reference can name any object, and only the record of a table can go with a table.
        let owner = owner_of(&object(f, idx, h).filter(|o| o.kind.eq_ignore_ascii_case("TABLEGEOMETRY"))?.tags)?;
        let of_table = object(f, idx, owner)?.tags.iter().any(|t| is(t, 102, MARK));
        (of_table && !used.contains(&owner)).then_some(owner)
    };
    records.iter().filter_map(|(record, h)| Some((*h, orphan(*h)?, *record))).filter(|(h, _, _)| found.insert(*h)).collect()
}

/// A copy of `d` whose kept data holds the content of the tables as they are now. `None` when no
/// table with a content object was edited or removed.
pub(crate) fn prepare(d: &Drawing) -> Option<Drawing> {
    if d.foreign.tables.is_empty() {
        return None;
    }
    let idx = index(&d.foreign);
    // The records of the tables, with the geometry each names.
    let places = entities(d).filter(|e| matches!(e.kind, EntityKind::Table(_))).filter_map(|e| place(&d.foreign, &idx, e.handle));
    let mut records: Vec<(Handle, Handle)> = places.filter_map(|at| Some((at.record, geometry(&d.foreign, &idx, &at)?))).collect();
    let mut used: HashSet<Handle> = entities(d).filter_map(|e| record(&d.foreign, &idx, e.handle)).collect();
    let edited: Vec<(Handle, &KeptTable, &Table)> = entities(d)
        .filter_map(|e| match (&e.kind, d.foreign.tables.get(&e.handle)) {
            (EntityKind::Table(now), Some(was)) if !now.in_place() || !same_content(&was.table, now) => Some((e.handle, was.as_ref(), now)),
            _ => None,
        })
        .collect();
    if edited.is_empty() && heirs(&d.foreign, &idx, &records, &used).is_empty() {
        return None;
    }
    let mut out = d.clone();
    let f = Arc::make_mut(&mut out.foreign);
    // The objects that go (saving leaves out what they own), and the tables without a record.
    let mut gone: HashSet<Handle> = HashSet::new();
    let mut left_out: HashSet<Handle> = HashSet::new();
    let mut free = None;
    for (table, was, now) in edited {
        let Some(at) = place(f, &idx, table) else { continue };
        let updated = if same_grid(&was.table, now) {
            let style = if was.table.style == now.style { None } else { style_reference(d, f, &mut free, &now.style) };
            object(f, &idx, at.content).and_then(|o| updated(&o.tags, was, now, style))
        } else {
            None
        };
        match updated {
            Some((tags, fields)) => {
                if let Some(o) = idx.get(&at.content).and_then(|i| f.objects.get_mut(*i)) {
                    o.tags = tags;
                }
                gone.extend(fields.into_iter().filter(|h| object(f, &idx, *h).and_then(|o| owner_of(&o.tags)) == Some(at.content)));
            }
            None => {
                records.retain(|(record, _)| *record != at.record);
                used.remove(&at.record);
                if leave_out(f, &idx, table, &at, &mut gone) {
                    left_out.insert(table);
                }
            }
        }
    }
    if !left_out.is_empty() {
        unlist(f, &idx, &left_out, &mut gone);
    }
    for (geometry, was, record) in heirs(&d.foreign, &idx, &records, &used) {
        gone.remove(&geometry);
        let Some(o) = idx.get(&geometry).and_then(|i| f.objects.get_mut(*i)) else { continue };
        for t in o.tags.iter_mut().filter(|t| t.code == 330 && Handle::parse_hex(t.value.trim()) == Some(was)) {
            *t = raw(330, record.hex());
        }
    }
    f.objects.retain(|o| !gone.contains(&o.handle));
    Some(out)
}

/// The fields and blocks in cells of `d` that the file leaves out, counted as
/// [`TABLE_FIELD`] and [`TABLE_BLOCK`]: those of the cells whose row or column has moved, and of
/// every cell of a table with more or fewer rows or columns ([`prepare`]). What was in a row or
/// column that was taken out is not counted, nor a field that gave a text that was changed: the
/// user removed it. But what the first of merged cells had is, when another one shows its text now
/// ([`taken_over`]).
pub(crate) fn lost(d: &Drawing) -> BTreeMap<String, usize> {
    let mut lost = BTreeMap::new();
    for (fields, blocks) in table_cells_lost(d).into_values() {
        for (kind, n) in [(TABLE_FIELD, fields), (TABLE_BLOCK, blocks)].into_iter().filter(|(_, n)| *n > 0) {
            let total: &mut usize = lost.entry(kind.to_string()).or_default();
            *total = total.saturating_add(n);
        }
    }
    lost
}

/// The cells of tables with a field or block that a save of `d` leaves out, each with the number of
/// its fields and of its blocks. The sum of those says less: another cell can lose as many.
pub fn table_cells_lost(d: &Drawing) -> BTreeMap<TablePlace, (usize, usize)> {
    let mut lost = BTreeMap::new();
    if d.foreign.tables.is_empty() {
        return lost;
    }
    let idx = index(&d.foreign);
    for e in entities(d) {
        let (EntityKind::Table(now), Some(kept)) = (&e.kind, d.foreign.tables.get(&e.handle)) else { continue };
        let was = &kept.table;
        if now.in_place() && same_content(was, now) {
            continue;
        }
        let Some(content) = place(&d.foreign, &idx, e.handle).and_then(|at| object(&d.foreign, &idx, at.content)) else { continue };
        let stays = same_grid(was, now) && updated(&content.tags, kept, now, None).is_some();
        let cells = counted_cells(&content.tags);
        let firsts = taken_over(was, now);
        // The number of cells before each row.
        let before: Vec<usize> = was.cells.iter().scan(0, |n: &mut usize, row| Some(std::mem::replace(n, n.saturating_add(row.len())))).collect();
        for ((r, c), cell) in now.cells.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, cell)| ((r, c), cell))) {
            let Some(at) = now.row_origin(r).zip(now.column_origin(c)) else { continue };
            let own = (!stays || !now.row_in_place(r) || !now.column_in_place(c)).then_some(at);
            for (row, column) in own.into_iter().chain(firsts.get(&at).copied()) {
                let place = before.get(row).and_then(|n| cells.get(n.saturating_add(column)));
                let Some(contents) = place.and_then(|at| content.tags.get(at.clone())) else { continue };
                let same_text = was.cells.get(row).and_then(|cells| cells.get(column)).is_some_and(|old| old.text == cell.text);
                let fields = if same_text { content_fields(contents).len() } else { 0 };
                let blocks = parts(contents).into_iter().filter(|part| is_block(part)).count();
                if fields > 0 || blocks > 0 {
                    let of_cell: &mut (usize, usize) = lost.entry((e.handle, row, column)).or_default();
                    *of_cell = (of_cell.0.saturating_add(fields), of_cell.1.saturating_add(blocks));
                }
            }
        }
    }
    lost
}

/// The first cells of merged ones whose row or column was taken out, by the cell that is the first
/// one now and shows the text they had. Both by where they were. Of cells merged, taken apart or put
/// in since the table was read it doesn't know.
fn taken_over(was: &Table, now: &Table) -> HashMap<(usize, usize), (usize, usize)> {
    let rows: BTreeSet<usize> = (0..now.row_heights.len()).filter_map(|r| now.row_origin(r)).collect();
    let columns: BTreeSet<usize> = (0..now.col_widths.len()).filter_map(|c| now.column_origin(c)).collect();
    // A file can give every cell any size: only what is left is looked at.
    let left = |first: usize, n: u32, of: &BTreeSet<usize>| of.range(first..first.saturating_add(n as usize)).next().copied();
    let mut out = HashMap::new();
    for (r, row) in was.cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let Some((height, width)) = cell.merged else { continue };
            let first = left(r, height, &rows).zip(left(c, width, &columns));
            if let Some(first) = first.filter(|first| *first != (r, c)) {
                out.insert(first, (r, c));
            }
        }
    }
    out
}

/// Take the table's part out of the record, with the objects of the record it names; the record goes
/// when it holds nothing else, and so does the extension dictionary. Whether the record goes.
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

/// The groups of a content object with what changed from `was` to `now`, tables with as many rows
/// and columns, and the fields only the cells with another text now or in another place showed;
/// `style`: the kept reference to the table style, when that is another one. `None` when the object
/// has another number of rows or columns, or of cells in a row, or lacks a mark of what changed: a
/// complete one has them all, and the next one is that of another cell.
fn updated(tags: &[RawTag], was: &KeptTable, now: &Table, style: Option<Handle>) -> Option<(Vec<RawTag>, Vec<Handle>)> {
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
    // The number of cells up to the end of each row.
    let ends: Vec<usize> = was
        .cells
        .iter()
        .scan(0, |n: &mut usize, row| {
            *n = n.saturating_add(row.len());
            Some(*n)
        })
        .collect();
    let up_to = |r: usize| ends.get(r).or(ends.last()).copied().unwrap_or(0);
    if rows.iter().enumerate().any(|(r, end)| cells.partition_point(|at| at.start < *end) != up_to(r)) {
        return None;
    }
    // What a cell has after its contents, up to its end: before the next cell, or the end of its row.
    let rest_of_cell = |n: usize, r: usize| {
        let at = cells.get(n)?;
        let next = cells.get(n + 1).map_or(tags.len(), |next| next.start).min(*rows.get(r)?);
        // The next cell starts two groups before its count, or more.
        let rest = tags.get(at.end..next)?;
        let rest = rest.get(..rest.windows(2).position(starts_cell).unwrap_or(rest.len()))?;
        let end = at.end + rest.iter().position(|t| is(t, 309, "TABLECELL_END"))?;
        Some(at.end..end + 1)
    };
    // What a row has after the contents of its last cell, up to its size.
    let rest_of_row = |r: usize, end: usize| {
        let last = up_to(r).checked_sub(1).and_then(|n| cells.get(n)).map_or(0, |at| at.end);
        let before = r.checked_sub(1).and_then(|r| rows.get(r)).copied().unwrap_or(0);
        last.max(before)..end
    };
    // What takes the place of which groups, by where those start.
    let mut changes: HashMap<usize, (usize, Vec<RawTag>)> = HashMap::new();
    let (mut fields, mut shown) = (BTreeSet::new(), BTreeSet::new());
    let places = now.cells.iter().enumerate().flat_map(|(r, row)| (0..row.len()).map(move |c| (r, c)));
    for (n, ((at, (old, new)), (r, c))) in cells.iter().zip(&texts).zip(places).enumerate() {
        let contents = tags.get(at.clone())?;
        if !now.row_in_place(r) || !now.column_in_place(c) {
            fields.extend(content_fields(contents));
            let begin = last_mark(tags, 0..at.start, 1, "LINKEDTABLEDATACELL_BEGIN")?;
            changes.insert(begin, (rest_of_cell(n, r)?.end, new_cell(new, *modern_values)));
            continue;
        }
        let mut new_contents = None;
        if old.text == new.text {
            shown.extend(content_fields(contents));
        } else {
            fields.extend(content_fields(contents));
            new_contents = Some(with_text(contents, &new.text, *modern_values));
        }
        if old.text_height != new.text_height {
            new_contents = Some(contents_with_height(new_contents.as_deref().unwrap_or(contents), new.text_height));
            let format = format_in(tags, rest_of_cell(n, r)?)?;
            let own = with_height(tags.get(format.clone())?, new.text_height);
            changes.insert(format.start, (format.end, own));
        }
        if let Some(new_contents) = new_contents {
            changes.insert(at.start, (at.end, new_contents));
        }
        if old.style != new.style {
            let i = number_in(tags, rest_of_cell(n, r)?, "TABLECELL_BEGIN")?;
            changes.insert(i, (i + 1, vec![raw(90, style_number(&new.style).unwrap_or(0))]));
        }
    }
    // The cell style of each row. One in a style of the user has the number of its place, or the one
    // the file has for that style.
    let number = |t: &Table, r: usize| {
        let of_place = || style_number(positional_cell_style(r, t.title, t.header));
        style_number(t.row_style(r)).or_else(of_place).unwrap_or(0)
    };
    for (r, end) in rows.iter().enumerate() {
        if !now.row_in_place(r) {
            // What is after its cells is its own.
            let begin = last_mark(tags, rest_of_row(r, *end), 309, "TABLECELL_END")? + 1;
            changes.insert(begin, (end + 2, new_row(number(now, r), now.row_heights.get(r)?)));
            continue;
        }
        // Its mark comes after its cells, whose texts can read like it.
        let i = number_in(tags, rest_of_row(r, *end), "TABLEROW_BEGIN");
        let of_file = i.and_then(|i| tags.get(i)?.value.trim().parse::<i64>().ok()).is_some_and(|n| n > 3);
        if was.row_style(r) != now.row_style(r) || !of_file && number(was, r) != number(now, r) {
            let i = i?;
            changes.insert(i, (i + 1, vec![raw(90, number(now, r))]));
        }
    }
    if let Some(style) = style
        && let Some(i) = tags
            .iter()
            .rposition(|t| t.code == 340)
            .filter(|i| tags.get(..*i).and_then(<[RawTag]>::last).is_some_and(|t| is(t, 100, "AcDbTableContent")))
    {
        changes.insert(i, (i + 1, vec![raw(340, style.hex())]));
    }
    for (c, end) in columns.iter().enumerate().filter(|(c, _)| !now.column_in_place(*c)) {
        let begin = last_mark(tags, c.checked_sub(1).and_then(|c| columns.get(c)).copied().unwrap_or(0)..*end, 1, "LINKEDTABLEDATACOLUMN_BEGIN")?;
        changes.insert(begin, (end + 2, new_column(now.col_widths.get(c)?)));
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
        if !tags.get(i..i + 2).is_some_and(starts_cell) {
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

/// Whether the two groups `w` start a cell. The format of a cell's value is a 300 too, and can read
/// `CELL`.
fn starts_cell(w: &[RawTag]) -> bool {
    matches!(w, [a, b] if is(a, 300, "CELL") && is(b, 1, "LINKEDTABLEDATACELL_BEGIN"))
}

/// As [`cells`], to count what the cells have: a cell without all its marks is in its place too. An
/// object with such a cell can't be changed ([`updated`]), but what it had is lost with it.
fn counted_cells(tags: &[RawTag]) -> Vec<Range<usize>> {
    // Without its mark a cell starts with its state (90), which comes after no format.
    let starts = |w: &[RawTag]| starts_cell(w) || matches!(w, [a, b] if is(a, 300, "CELL") && b.code == 90);
    let starts: Vec<usize> = tags.windows(2).enumerate().filter(|(_, w)| starts(w)).map(|(i, _)| i).collect();
    let nexts = starts.iter().skip(1).copied().chain([tags.len()]);
    let contents = starts.iter().zip(nexts).map(|(start, next)| {
        let cell = tags.get(*start..next).unwrap_or_default();
        let end = cell.iter().position(|t| is(t, 309, "LINKEDTABLEDATACELL_END")).unwrap_or(cell.len());
        let count = cell.iter().take(end).position(|t| t.code == 95).unwrap_or(end);
        start + count..start + end
    });
    contents.collect()
}

/// The groups for the data of applications, here none.
fn no_custom_data() -> [RawTag; 5] {
    [raw(91, 0), raw(301, "CUSTOMDATA"), raw(1, "DATAMAP_BEGIN"), raw(90, 0), raw(309, "DATAMAP_END")]
}

/// A format of the `kind` of a cell (1), row (2) or column (3) without anything of its own.
fn no_format(kind: i32) -> [RawTag; 4] {
    [raw(1, "TABLEFORMAT_BEGIN"), raw(90, kind), raw(170, 0), raw(309, "TABLEFORMAT_END")]
}

/// The groups of a cell that has only what the table says, from its first mark on.
fn new_cell(cell: &TableCell, modern: bool) -> Vec<RawTag> {
    let mut out = vec![raw(1, "LINKEDTABLEDATACELL_BEGIN"), raw(90, 0), raw(300, "")];
    out.extend(no_custom_data());
    out.push(raw(92, 0));
    out.extend(contents_with_height(&with_text(&[], &cell.text, modern), cell.text_height));
    out.extend([raw(309, "LINKEDTABLEDATACELL_END"), raw(1, "FORMATTEDTABLEDATACELL_BEGIN"), raw(300, "CELLTABLEFORMAT")]);
    out.extend(with_height(&no_format(1), cell.text_height));
    out.extend([raw(309, "FORMATTEDTABLEDATACELL_END"), raw(1, "TABLECELL_BEGIN")]);
    out.extend([raw(90, style_number(&cell.style).unwrap_or(0)), raw(91, 0), raw(309, "TABLECELL_END")]);
    out
}

/// The groups of a row in the cell style `style` after its cells.
fn new_row(style: i64, height: &f64) -> Vec<RawTag> {
    let mut out = no_custom_data().to_vec();
    out.extend([raw(309, "LINKEDTABLEDATAROW_END"), raw(1, "FORMATTEDTABLEDATAROW_BEGIN"), raw(300, "ROWTABLEFORMAT")]);
    out.extend(no_format(2));
    out.extend([raw(309, "FORMATTEDTABLEDATAROW_END"), raw(1, "TABLEROW_BEGIN"), raw(90, style), raw(40, height), raw(309, "TABLEROW_END")]);
    out
}

/// The groups of a column from its first mark on.
fn new_column(width: &f64) -> Vec<RawTag> {
    let mut out = vec![raw(1, "LINKEDTABLEDATACOLUMN_BEGIN"), raw(300, "")];
    out.extend(no_custom_data());
    out.extend([raw(309, "LINKEDTABLEDATACOLUMN_END"), raw(1, "FORMATTEDTABLEDATACOLUMN_BEGIN"), raw(300, "COLUMNTABLEFORMAT")]);
    out.extend(no_format(3));
    out.extend([raw(309, "FORMATTEDTABLEDATACOLUMN_END"), raw(1, "TABLECOLUMN_BEGIN"), raw(90, 0), raw(40, width), raw(309, "TABLECOLUMN_END")]);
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

/// The number of a cell style in the object; `None` for a cell style of the user, which other
/// programs know by a number of the file it came from.
fn style_number(name: &str) -> Option<i64> {
    [CellStyle::TITLE, CellStyle::HEADER, CellStyle::DATA].iter().position(|n| n.eq_ignore_ascii_case(name.trim())).map(|i| i as i64 + 1)
}

/// The last `mark` of group `code` in `part` of the groups.
fn last_mark(tags: &[RawTag], part: Range<usize>, code: i32, mark: &str) -> Option<usize> {
    tags.get(part.clone())?.iter().rposition(|t| is(t, code, mark)).map(|n| part.start + n)
}

/// The number (90) that comes right after the last `mark` in `part` of the groups.
fn number_in(tags: &[RawTag], part: Range<usize>, mark: &str) -> Option<usize> {
    let i = last_mark(tags, part.clone(), 1, mark)? + 1;
    tags.get(i).filter(|t| i < part.end && t.code == 90).map(|_| i)
}

/// The first format in `part` of the groups: that of a cell, after its contents.
fn format_in(tags: &[RawTag], part: Range<usize>) -> Option<Range<usize>> {
    let start = part.start + tags.get(part.clone())?.iter().position(|t| is(t, 1, "TABLEFORMAT_BEGIN"))?;
    let end = start + tags.get(start..part.end)?.iter().position(|t| is(t, 309, "TABLEFORMAT_END"))?;
    Some(start..end + 1)
}

/// The groups of a format (a TABLEFORMAT or a FORMATTEDCELLCONTENT, from its mark on) with the text
/// height `height`; `None`: with none of its own. The DXF Reference does not list these groups: they
/// are those the DWG library writes (acadrust, `write_table_cell_style_override_dxf` and
/// `write_table_content_format_dxf`).
fn with_height(format: &[RawTag], height: Option<f64>) -> Vec<RawTag> {
    let mut out = format.to_vec();
    let Some(data) = out.iter().position(|t| t.code == 170) else { return out };
    let whole = out.first().is_some_and(|t| is(t, 1, "TABLEFORMAT_BEGIN"));
    let begin = out.iter().position(|t| is(t, 1, "CONTENTFORMAT_BEGIN"));
    let Some(begin) = begin else {
        // One without anything of its own (170 is 0).
        let Some(height) = height else { return out };
        let mut groups = vec![raw(170, 1)];
        if whole {
            groups.extend([raw(91, 0), raw(92, 0), raw(62, 0), raw(93, 1)]);
        }
        groups.extend([raw(300, "CONTENTFORMAT"), raw(1, "CONTENTFORMAT_BEGIN"), raw(90, TEXT_HEIGHT), raw(91, 0), raw(92, 0), raw(93, 0)]);
        groups.extend([raw(300, ""), raw(40, "0.0"), raw(140, "1.0"), raw(94, 0), raw(62, 0), raw(340, 0), raw(144, height)]);
        groups.push(raw(309, "CONTENTFORMAT_END"));
        if whole {
            groups.extend([raw(171, 0), raw(94, 0)]);
        }
        out.splice(data..=data, groups);
        return with_flag(out, whole, true);
    };
    if let Some(t) = out.iter_mut().skip(begin).find(|t| t.code == 144) {
        // Without the flag the number says nothing: that of the formats without one.
        *t = raw(144, height.unwrap_or(0.18));
    }
    with_flag(out, whole, height.is_some())
}

/// A format with the flag of a text height of its own set or not: in its content format and, when it
/// is a TABLEFORMAT, for the whole. Each has two words, the overrides (91 and 90) and the properties
/// after those (92 and 91): the height counts when either has the flag.
fn with_flag(mut format: Vec<RawTag>, whole: bool, on: bool) -> Vec<RawTag> {
    let format_begin = format.iter().position(|t| is(t, 1, "CONTENTFORMAT_BEGIN"));
    let mut set = |from: usize, overrides: i32| {
        for (code, on) in [(overrides, on), (overrides + 1, false)] {
            if let Some(t) = format.iter_mut().skip(from).find(|t| t.code == code)
                && let Ok(flags) = t.value.trim().parse::<i64>()
            {
                *t = raw(code, if on { flags | TEXT_HEIGHT } else { flags & !TEXT_HEIGHT });
            }
        }
    };
    if whole {
        set(0, 91);
    }
    if let Some(begin) = format_begin {
        set(begin, 90);
    }
    format
}

/// A cell's contents, all with the text height `height`.
fn contents_with_height(contents: &[RawTag], height: Option<f64>) -> Vec<RawTag> {
    let mut out = Vec::with_capacity(contents.len());
    let mut rest = contents;
    // A text can read like the mark, but right before it is the end of the content itself.
    let mark = |w: &[RawTag]| matches!(w, [a, b] if is(a, 309, "CELLCONTENT_END") && is(b, 1, "FORMATTEDCELLCONTENT_BEGIN"));
    while let Some(at) = rest.windows(2).position(mark) {
        let (before, format) = rest.split_at(at + 1);
        let end = format.iter().position(|t| is(t, 309, "FORMATTEDCELLCONTENT_END")).map_or(format.len(), |n| n + 1);
        let (format, after) = format.split_at(end);
        out.extend_from_slice(before);
        out.extend(with_height(format, height));
        rest = after;
    }
    out.extend_from_slice(rest);
    out
}

/// The parts of a cell's `contents`, each a value, a field or a block with its format.
fn parts(contents: &[RawTag]) -> Vec<&[RawTag]> {
    let mut out = Vec::new();
    let mut rest = contents;
    let begins = |w: &[RawTag]| matches!(w, [a, b] if is(a, 302, "CONTENT") && is(b, 1, "CELLCONTENT_BEGIN"));
    while let Some(start) = rest.windows(2).position(begins) {
        let from = rest.get(start..).unwrap_or_default();
        let end = from.iter().position(|t| is(t, 309, "FORMATTEDCELLCONTENT_END")).map_or(from.len(), |n| n + 1);
        let (part, after) = from.split_at(end);
        out.push(part);
        rest = after;
    }
    out
}

/// Whether a part of a cell's contents is a block.
fn is_block(part: &[RawTag]) -> bool {
    part.get(2).is_some_and(|t| is(t, 90, "4"))
}

/// A cell's `contents` with `text` in place of the values and fields that gave its text before.
/// Blocks stay: the table does not know of them, so the cell does not show that it has one.
fn with_text(contents: &[RawTag], text: &str, modern: bool) -> Vec<RawTag> {
    let parts = parts(contents);
    let old = parts.iter().position(|part| !is_block(part));
    let mut new = Some(content(text, old.and_then(|i| parts.get(i)).and_then(|part| format(part)), modern));
    let mut kept: Vec<Vec<RawTag>> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if is_block(part) {
            kept.push(part.to_vec());
        } else if Some(i) == old {
            kept.extend(new.take());
        }
    }
    kept.extend(new);
    kept.retain(|part| !part.is_empty());
    std::iter::once(raw(95, kept.len())).chain(kept.into_iter().flatten()).collect()
}

/// The content of a cell that shows `text`; `format`: how, when the cell had a format. `modern`:
/// in the form of DXF 2007 and later. A cell without text has none, unless its content had a format
/// of its own: that is for the next text, and goes with an empty one.
fn content(text: &str, format: Option<&[RawTag]>, modern: bool) -> Vec<RawTag> {
    // Its first group is the mark, the second its flags (170).
    let own_format = format.and_then(|f| f.get(1)).is_some_and(|t| t.code == 170 && t.value.trim() != "0");
    if text.is_empty() && !own_format {
        return Vec::new();
    }
    let mut out = vec![raw(302, "CONTENT"), raw(1, "CELLCONTENT_BEGIN"), raw(90, 1), raw(300, "VALUE")];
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
            // A file can give any size, and an index has 32 bits on the web.
            let last = |first: usize, n: u32, all: usize| first.saturating_add((n as usize).max(1) - 1).min(all.saturating_sub(1));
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
