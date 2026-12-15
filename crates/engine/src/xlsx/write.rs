//! Minimal OOXML (`.xlsx`) writer and range-preserving write-back updater.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::{Cursor, Write as _};

use quick_xml::escape::escape;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer};

use super::read::{attr_value, local_name, resolve_sheet_target};
use super::zip::{ZipArchive, ZipWriter};
use super::{CellRange, MAX_SHEET_COLS, MAX_SHEET_ROWS, XlsxCell, format_a1_ref, parse_a1_range, parse_a1_ref};

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

const WORKBOOK_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const STYLES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="11"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><name val="Calibri"/></font>
  </fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
  </cellXfs>
</styleSheet>"#;

/// Escape XML 1.0-forbidden control characters (`_xHHHH_` SpreadsheetML escaping).
fn encode_ooxml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' | '\u{FFFE}' | '\u{FFFF}') {
            let _ = write!(out, "_x{:04X}_", ch as u32);
        } else {
            out.push(ch);
        }
    }
    out
}

/// Sanitize a worksheet name to satisfy Excel's 31-char / forbidden-character rules.
fn sanitize_sheet_name(name: &str) -> String {
    let safe = encode_ooxml_text(name);
    let cleaned: String = safe.chars().filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':')).take(31).collect();
    let trimmed = cleaned.trim().trim_matches('\'');
    if trimmed.is_empty() { "Sheet1".to_string() } else { trimmed.to_string() }
}

fn build_workbook_xml(sheet_name: &str) -> String {
    let escaped = escape(sheet_name);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                   xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n\
           <sheets><sheet name=\"{escaped}\" sheetId=\"1\" r:id=\"rId1\"/></sheets>\n\
         </workbook>"
    )
}

fn build_worksheet_xml(grid: &BTreeMap<(usize, usize), XlsxCell>, bold_header_row: Option<usize>) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\n",
    );

    let mut col_widths: BTreeMap<usize, usize> = BTreeMap::new();
    for (&(_, c), cell) in grid {
        let len = cell.display().chars().count().clamp(4, 60);
        let entry = col_widths.entry(c).or_insert(8);
        if len + 2 > *entry {
            *entry = len + 2;
        }
    }
    if !col_widths.is_empty() {
        xml.push_str("  <cols>\n");
        for (col, w) in col_widths {
            let idx = col + 1;
            let _ = writeln!(xml, "    <col min=\"{idx}\" max=\"{idx}\" width=\"{w}\" customWidth=\"1\"/>");
        }
        xml.push_str("  </cols>\n");
    }

    xml.push_str("  <sheetData>\n");
    let mut rows: BTreeMap<usize, Vec<(usize, &XlsxCell)>> = BTreeMap::new();
    for (&(r, c), cell) in grid {
        if !matches!(cell, XlsxCell::Empty) {
            rows.entry(r).or_default().push((c, cell));
        }
    }
    for (r, cells) in rows {
        let row_num = r + 1;
        let style = (bold_header_row == Some(r)).then_some("1");
        let _ = writeln!(xml, "    <row r=\"{row_num}\">");
        for (c, cell) in cells {
            write_cell_xml(&mut xml, "", r, c, style, cell);
        }
        xml.push_str("    </row>\n");
    }
    xml.push_str("  </sheetData>\n</worksheet>");
    xml
}

fn write_cell_xml(xml: &mut String, ns_prefix: &str, r: usize, c: usize, style: Option<&str>, cell: &XlsxCell) {
    let r_ref = format_a1_ref(r, c);
    let style_attr = style.map(|s| format!(" s=\"{}\"", escape(s))).unwrap_or_default();
    match cell {
        XlsxCell::Empty => {}
        XlsxCell::Number(v) if v.is_finite() => {
            let text = if *v == 0.0 { "0".to_string() } else { format!("{v}") };
            let _ = writeln!(xml, "      <{ns_prefix}c r=\"{r_ref}\"{style_attr} t=\"n\"><{ns_prefix}v>{text}</{ns_prefix}v></{ns_prefix}c>");
        }
        XlsxCell::Number(_) => {}
        XlsxCell::Bool(b) => {
            let bit = if *b { "1" } else { "0" };
            let _ = writeln!(xml, "      <{ns_prefix}c r=\"{r_ref}\"{style_attr} t=\"b\"><{ns_prefix}v>{bit}</{ns_prefix}v></{ns_prefix}c>");
        }
        XlsxCell::Text(s) => {
            let ooxml = encode_ooxml_text(s);
            let esc = escape(&ooxml);
            let _ = writeln!(
                xml,
                "      <{ns_prefix}c r=\"{r_ref}\"{style_attr} t=\"inlineStr\"><{ns_prefix}is><{ns_prefix}t xml:space=\"preserve\">{esc}</{ns_prefix}t></{ns_prefix}is></{ns_prefix}c>"
            );
        }
    }
}

fn validate_dimensions(origin: (usize, usize), rows: &[Vec<XlsxCell>]) -> Result<(), String> {
    if origin.0.checked_add(rows.len()).is_none_or(|end_r| end_r > MAX_SHEET_ROWS) {
        return Err(format!("worksheet row count exceeds Excel limit of {MAX_SHEET_ROWS} rows"));
    }
    for row in rows {
        if origin.1.checked_add(row.len()).is_none_or(|end_c| end_c > MAX_SHEET_COLS) {
            return Err(format!("worksheet column count exceeds Excel limit of {MAX_SHEET_COLS} columns"));
        }
    }
    Ok(())
}

fn package_single_sheet(sheet_name: &str, grid: &BTreeMap<(usize, usize), XlsxCell>, bold_header_row: Option<usize>) -> Result<Vec<u8>, String> {
    let name = sanitize_sheet_name(sheet_name);
    let sheet_xml = build_worksheet_xml(grid, bold_header_row);
    let wb_xml = build_workbook_xml(&name);

    let mut zw = ZipWriter::new();
    zw.add_entry("[Content_Types].xml", CONTENT_TYPES_XML.as_bytes())?;
    zw.add_entry("_rels/.rels", ROOT_RELS_XML.as_bytes())?;
    zw.add_entry("xl/workbook.xml", wb_xml.as_bytes())?;
    zw.add_entry("xl/_rels/workbook.xml.rels", WORKBOOK_RELS_XML.as_bytes())?;
    zw.add_entry("xl/styles.xml", STYLES_XML.as_bytes())?;
    zw.add_entry("xl/worksheets/sheet1.xml", sheet_xml.as_bytes())?;
    zw.finish()
}

/// Write a standalone `.xlsx` workbook with one sheet named `sheet_name`.
pub fn write_xlsx(sheet_name: &str, rows: &[Vec<XlsxCell>], bold_header: bool) -> Result<Vec<u8>, String> {
    validate_dimensions((0, 0), rows)?;
    let mut grid = BTreeMap::new();
    apply_rows_to_grid(&mut grid, (0, 0), None, rows);
    package_single_sheet(sheet_name, &grid, bold_header.then_some(0))
}

/// Update `sheet`/`range` in an existing `.xlsx` workbook (preserving untouched cells outside
/// `range` and all other worksheets/entries verbatim), or create a fresh `.xlsx` when
/// `existing_bytes` is `None`.
pub fn write_back_xlsx(existing_bytes: Option<&[u8]>, sheet: Option<&str>, range: Option<&str>, rows: &[Vec<XlsxCell>]) -> Result<Vec<u8>, String> {
    let parsed_range = match range.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => Some(parse_a1_range(r)?),
        None => None,
    };
    let origin = parsed_range.map(|r| (r.start_row, r.start_col)).unwrap_or((0, 0));
    validate_dimensions(origin, rows)?;
    if let Some(rng) = parsed_range {
        let cap_rows = rng.end_row.saturating_sub(rng.start_row).saturating_add(1);
        let cap_cols = rng.end_col.saturating_sub(rng.start_col).saturating_add(1);
        let max_row_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        if rows.len() > cap_rows || max_row_cols > cap_cols {
            return Err(format!("table data ({}x{max_row_cols}) exceeds linked range ({cap_rows}x{cap_cols})", rows.len()));
        }
    }
    let Some(bytes) = existing_bytes else {
        let mut grid = BTreeMap::new();
        apply_rows_to_grid(&mut grid, origin, parsed_range, rows);
        return package_single_sheet(sheet.unwrap_or("Sheet1"), &grid, None);
    };

    let archive = ZipArchive::open(bytes)?;
    let mut budget = 0usize;
    let (_sheet_name, target_path) = resolve_sheet_target(&archive, sheet, &mut budget)?;
    let sheet_xml = archive.read_entry_str(&target_path, &mut budget)?;
    let updated_xml = patch_worksheet_xml(&sheet_xml, parsed_range, rows)?;

    let mut zw = ZipWriter::new();
    let mut replaced = false;
    for entry in archive.entries() {
        if entry.name.eq_ignore_ascii_case(&target_path) {
            zw.add_entry(&entry.name, updated_xml.as_bytes())?;
            replaced = true;
        } else {
            let raw = archive.raw_slice(entry)?;
            zw.add_raw(&entry.name, raw, entry.method, entry.crc32, entry.uncompressed_size)?;
        }
    }
    if !replaced {
        zw.add_entry(&target_path, updated_xml.as_bytes())?;
    }
    zw.finish()
}

fn apply_rows_to_grid(grid: &mut BTreeMap<(usize, usize), XlsxCell>, origin: (usize, usize), clip: Option<CellRange>, rows: &[Vec<XlsxCell>]) {
    for (dr, row) in rows.iter().enumerate() {
        let r = origin.0.saturating_add(dr);
        if clip.is_some_and(|rng| r > rng.end_row) {
            break;
        }
        for (dc, cell) in row.iter().enumerate() {
            let c = origin.1.saturating_add(dc);
            if clip.is_some_and(|rng| c > rng.end_col) {
                break;
            }
            if matches!(cell, XlsxCell::Empty) {
                grid.remove(&(r, c));
            } else {
                grid.insert((r, c), cell.clone());
            }
        }
    }
}

fn collect_pending_rows(parsed_range: Option<CellRange>, rows: &[Vec<XlsxCell>]) -> BTreeMap<usize, BTreeMap<usize, &XlsxCell>> {
    let origin = parsed_range.map(|r| (r.start_row, r.start_col)).unwrap_or((0, 0));
    let mut pending: BTreeMap<usize, BTreeMap<usize, &XlsxCell>> = BTreeMap::new();
    for (dr, row) in rows.iter().enumerate() {
        let r0 = origin.0.saturating_add(dr);
        if parsed_range.is_some_and(|rng| r0 > rng.end_row) {
            break;
        }
        for (dc, cell) in row.iter().enumerate() {
            let c0 = origin.1.saturating_add(dc);
            if parsed_range.is_some_and(|rng| c0 > rng.end_col) {
                break;
            }
            if !matches!(cell, XlsxCell::Empty) {
                pending.entry(r0).or_default().insert(c0, cell);
            }
        }
    }
    pending
}

fn row_in_target(parsed_range: Option<CellRange>, r0: usize) -> bool {
    parsed_range.is_none_or(|rng| r0 >= rng.start_row && r0 <= rng.end_row)
}

fn cell_in_target(parsed_range: Option<CellRange>, r0: usize, c0: usize) -> bool {
    parsed_range.is_none_or(|rng| r0 >= rng.start_row && r0 <= rng.end_row && c0 >= rng.start_col && c0 <= rng.end_col)
}

fn write_xml_raw(writer: &mut Writer<Cursor<Vec<u8>>>, raw: &str) -> Result<(), String> {
    writer.get_mut().write_all(raw.as_bytes()).map_err(|e| format!("failed to write worksheet XML: {e}"))
}

fn emit_event(writer: &mut Writer<Cursor<Vec<u8>>>, ev: Event<'_>) -> Result<(), String> {
    writer.write_event(ev).map_err(|e| format!("failed to write worksheet XML: {e}"))
}

fn row_index_from_tag(tag: &BytesStart<'_>, next_auto_row: &mut usize) -> usize {
    let r_1based = attr_value(tag, "r").and_then(|s| s.parse::<usize>().ok()).filter(|&r| r >= 1).unwrap_or(*next_auto_row);
    *next_auto_row = r_1based.saturating_add(1);
    r_1based - 1
}

fn col_index_from_tag(tag: &BytesStart<'_>, next_auto_col: &mut usize) -> usize {
    let c0 = attr_value(tag, "r").and_then(|r| parse_a1_ref(&r)).map_or(*next_auto_col, |(_, c)| c);
    *next_auto_col = c0.saturating_add(1);
    c0
}

fn copy_subtree(reader: &mut Reader<&[u8]>, writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<(), String> {
    let mut depth = 1usize;
    while depth > 0 {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                emit_event(writer, Event::Start(e))?;
            }
            Ok(Event::End(e)) => {
                depth -= 1;
                emit_event(writer, Event::End(e))?;
            }
            Ok(Event::Eof) => return Err("unexpected EOF while reading worksheet XML element".to_string()),
            Ok(ev) => emit_event(writer, ev)?,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
    Ok(())
}

/// Copy an untouched `<c>` element's subtree, stripping any direct `<v>` child when `<f>` is present
/// so spreadsheet applications recalculate formulas instead of displaying stale cached values.
fn copy_cell_invalidating_formula(start_tag: BytesStart<'_>, reader: &mut Reader<&[u8]>, writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<(), String> {
    let mut buffered: Vec<(usize, Event<'static>)> = Vec::new();
    let mut depth = 1usize;
    let mut has_formula = false;
    while depth > 0 {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth == 1 && local_name(e.name().as_ref()) == "f" {
                    has_formula = true;
                }
                let child_depth = depth;
                depth += 1;
                buffered.push((child_depth, Event::Start(e.into_owned())));
            }
            Ok(Event::Empty(e)) => {
                if depth == 1 && local_name(e.name().as_ref()) == "f" {
                    has_formula = true;
                }
                buffered.push((depth, Event::Empty(e.into_owned())));
            }
            Ok(Event::End(e)) => {
                depth -= 1;
                buffered.push((depth, Event::End(e.into_owned())));
            }
            Ok(Event::Eof) => return Err("unexpected EOF while reading cell XML element".to_string()),
            Ok(ev) => buffered.push((depth, ev.into_owned())),
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
    emit_event(writer, Event::Start(start_tag))?;
    let mut skip_v_depth: Option<usize> = None;
    for (ev_depth, ev) in buffered {
        if has_formula {
            if let Some(target_d) = skip_v_depth {
                if matches!(&ev, Event::End(e) if ev_depth == target_d && local_name(e.name().as_ref()) == "v") {
                    skip_v_depth = None;
                }
                continue;
            }
            match &ev {
                Event::Start(e) if ev_depth == 1 && local_name(e.name().as_ref()) == "v" => {
                    skip_v_depth = Some(1);
                    continue;
                }
                Event::Empty(e) if ev_depth == 1 && local_name(e.name().as_ref()) == "v" => {
                    continue;
                }
                _ => {}
            }
        }
        emit_event(writer, ev)?;
    }
    Ok(())
}

/// Copy an untouched `<row>` subtree while invalidating stale `<v>` caches inside formula cells.
fn copy_row_invalidating_formulas(reader: &mut Reader<&[u8]>, writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<(), String> {
    loop {
        match reader.read_event() {
            Ok(Event::End(e)) => {
                emit_event(writer, Event::End(e))?;
                return Ok(());
            }
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == "c" => {
                copy_cell_invalidating_formula(e, reader, writer)?;
            }
            Ok(Event::Start(e)) => {
                emit_event(writer, Event::Start(e))?;
                copy_subtree(reader, writer)?;
            }
            Ok(Event::Eof) => return Err("unexpected EOF while reading worksheet <row>".to_string()),
            Ok(ev) => emit_event(writer, ev)?,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
}

fn with_explicit_cell_ref(e: BytesStart<'_>, r0: usize, c0: usize) -> BytesStart<'static> {
    let mut owned = e.into_owned();
    if attr_value(&owned, "r").is_none() {
        let r_ref = format_a1_ref(r0, c0);
        owned.push_attribute(("r", r_ref.as_str()));
    }
    owned
}

fn skip_subtree(reader: &mut Reader<&[u8]>) -> Result<(), String> {
    let mut depth = 1usize;
    while depth > 0 {
        match reader.read_event() {
            Ok(Event::Start(_)) => depth += 1,
            Ok(Event::End(_)) => depth -= 1,
            Ok(Event::Eof) => return Err("unexpected EOF while skipping replaced cell XML".to_string()),
            Ok(_) => {}
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
    Ok(())
}

fn emit_cells_before(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    ns_prefix: &str,
    r0: usize,
    row_updates: &mut BTreeMap<usize, &XlsxCell>,
    before_col: Option<usize>,
) -> Result<(), String> {
    let keys: Vec<usize> = match before_col {
        Some(limit) => row_updates.range(..limit).map(|(&c, _)| c).collect(),
        None => row_updates.keys().copied().collect(),
    };
    let mut buf = String::new();
    for c0 in keys {
        if let Some(cell) = row_updates.remove(&c0) {
            write_cell_xml(&mut buf, ns_prefix, r0, c0, None, cell);
        }
    }
    if !buf.is_empty() {
        write_xml_raw(writer, &buf)?;
    }
    Ok(())
}

fn emit_replaced_cell(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    ns_prefix: &str,
    r0: usize,
    c0: usize,
    new_cell: Option<&XlsxCell>,
    existing_style: Option<&str>,
) -> Result<(), String> {
    let mut buf = String::new();
    if let Some(cell) = new_cell.filter(|c| !matches!(c, XlsxCell::Empty)) {
        write_cell_xml(&mut buf, ns_prefix, r0, c0, existing_style, cell);
    } else if let Some(style) = existing_style {
        let r_ref = format_a1_ref(r0, c0);
        let _ = writeln!(buf, "      <{ns_prefix}c r=\"{r_ref}\" s=\"{}\"/>", escape(style));
    }
    if !buf.is_empty() {
        write_xml_raw(writer, &buf)?;
    }
    Ok(())
}

fn emit_rows_before(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    ns_prefix: &str,
    pending: &mut BTreeMap<usize, BTreeMap<usize, &XlsxCell>>,
    before_row: Option<usize>,
) -> Result<(), String> {
    let keys: Vec<usize> = match before_row {
        Some(limit) => pending.range(..limit).map(|(&r, _)| r).collect(),
        None => pending.keys().copied().collect(),
    };
    let mut buf = String::new();
    for r0 in keys {
        if let Some(cells) = pending.remove(&r0) {
            let row_num = r0 + 1;
            let _ = writeln!(buf, "    <{ns_prefix}row r=\"{row_num}\">");
            for (c0, cell) in cells {
                write_cell_xml(&mut buf, ns_prefix, r0, c0, None, cell);
            }
            let _ = writeln!(buf, "    </{ns_prefix}row>");
        }
    }
    if !buf.is_empty() {
        write_xml_raw(writer, &buf)?;
    }
    Ok(())
}

fn patch_row(
    reader: &mut Reader<&[u8]>,
    writer: &mut Writer<Cursor<Vec<u8>>>,
    ns_prefix: &str,
    parsed_range: Option<CellRange>,
    r0: usize,
    row_updates: &mut BTreeMap<usize, &XlsxCell>,
) -> Result<(), String> {
    let mut next_auto_col = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::End(e)) => {
                emit_cells_before(writer, ns_prefix, r0, row_updates, None)?;
                emit_event(writer, Event::End(e))?;
                return Ok(());
            }
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == "c" => {
                let c0 = col_index_from_tag(&e, &mut next_auto_col);
                emit_cells_before(writer, ns_prefix, r0, row_updates, Some(c0))?;
                if !cell_in_target(parsed_range, r0, c0) {
                    let start = with_explicit_cell_ref(e, r0, c0);
                    copy_cell_invalidating_formula(start, reader, writer)?;
                } else {
                    let existing_style = attr_value(&e, "s");
                    skip_subtree(reader)?;
                    emit_replaced_cell(writer, ns_prefix, r0, c0, row_updates.remove(&c0), existing_style.as_deref())?;
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "c" => {
                let c0 = col_index_from_tag(&e, &mut next_auto_col);
                emit_cells_before(writer, ns_prefix, r0, row_updates, Some(c0))?;
                if !cell_in_target(parsed_range, r0, c0) {
                    emit_event(writer, Event::Empty(with_explicit_cell_ref(e, r0, c0)))?;
                } else {
                    let existing_style = attr_value(&e, "s");
                    emit_replaced_cell(writer, ns_prefix, r0, c0, row_updates.remove(&c0), existing_style.as_deref())?;
                }
            }
            Ok(Event::Start(e)) => {
                emit_cells_before(writer, ns_prefix, r0, row_updates, None)?;
                emit_event(writer, Event::Start(e))?;
                copy_subtree(reader, writer)?;
            }
            Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == "extLst" {
                    emit_cells_before(writer, ns_prefix, r0, row_updates, None)?;
                }
                emit_event(writer, Event::Empty(e))?;
            }
            Ok(Event::Eof) => return Err("unexpected EOF inside <row>".to_string()),
            Ok(ev) => emit_event(writer, ev)?,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
}

fn patch_sheet_data(
    reader: &mut Reader<&[u8]>,
    writer: &mut Writer<Cursor<Vec<u8>>>,
    ns_prefix: &str,
    parsed_range: Option<CellRange>,
    pending: &mut BTreeMap<usize, BTreeMap<usize, &XlsxCell>>,
) -> Result<(), String> {
    let mut next_auto_row = 1usize;
    loop {
        match reader.read_event() {
            Ok(Event::End(e)) => {
                emit_rows_before(writer, ns_prefix, pending, None)?;
                emit_event(writer, Event::End(e))?;
                return Ok(());
            }
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == "row" => {
                let r0 = row_index_from_tag(&e, &mut next_auto_row);
                emit_rows_before(writer, ns_prefix, pending, Some(r0))?;
                if !row_in_target(parsed_range, r0) {
                    emit_event(writer, Event::Start(e))?;
                    copy_row_invalidating_formulas(reader, writer)?;
                } else {
                    let mut row_updates = pending.remove(&r0).unwrap_or_default();
                    emit_event(writer, Event::Start(e))?;
                    patch_row(reader, writer, ns_prefix, parsed_range, r0, &mut row_updates)?;
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "row" => {
                let r0 = row_index_from_tag(&e, &mut next_auto_row);
                emit_rows_before(writer, ns_prefix, pending, Some(r0))?;
                if !row_in_target(parsed_range, r0) {
                    emit_event(writer, Event::Empty(e))?;
                } else {
                    let mut row_updates = pending.remove(&r0).unwrap_or_default();
                    if row_updates.is_empty() {
                        emit_event(writer, Event::Empty(e))?;
                    } else {
                        let tag_name = e.name().as_ref().to_owned();
                        emit_event(writer, Event::Start(e))?;
                        emit_cells_before(writer, ns_prefix, r0, &mut row_updates, None)?;
                        emit_event(writer, Event::End(BytesEnd::new(&tag_name)))?;
                    }
                }
            }
            Ok(Event::Start(e)) => {
                emit_event(writer, Event::Start(e))?;
                copy_subtree(reader, writer)?;
            }
            Ok(Event::Eof) => return Err("unexpected EOF inside <sheetData>".to_string()),
            Ok(ev) => emit_event(writer, ev)?,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }
}

/// Patch only `<sheetData>` cells within `parsed_range` (or all `<sheetData>` cells when `None`),
/// leaving all worksheet elements outside `<sheetData>` and untouched cells' formulas/styles verbatim
/// while invalidating cached formula `<v>` elements.
fn patch_worksheet_xml(sheet_xml: &str, parsed_range: Option<CellRange>, rows: &[Vec<XlsxCell>]) -> Result<String, String> {
    let mut pending = collect_pending_rows(parsed_range, rows);
    let mut reader = Reader::from_str(sheet_xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut saw_sheet_data = false;
    let mut ns_prefix = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == "worksheet" => {
                if let Some((prefix, _)) = e.name().as_ref().split_once(':') {
                    ns_prefix = format!("{prefix}:");
                }
                emit_event(&mut writer, Event::Start(e))?;
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "worksheet" => {
                if let Some((prefix, _)) = e.name().as_ref().split_once(':') {
                    ns_prefix = format!("{prefix}:");
                }
                emit_event(&mut writer, Event::Empty(e))?;
            }
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == "sheetData" => {
                saw_sheet_data = true;
                emit_event(&mut writer, Event::Start(e))?;
                patch_sheet_data(&mut reader, &mut writer, &ns_prefix, parsed_range, &mut pending)?;
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "sheetData" => {
                saw_sheet_data = true;
                if pending.is_empty() {
                    emit_event(&mut writer, Event::Empty(e))?;
                } else {
                    let tag_name = e.name().as_ref().to_owned();
                    emit_event(&mut writer, Event::Start(e))?;
                    emit_rows_before(&mut writer, &ns_prefix, &mut pending, None)?;
                    emit_event(&mut writer, Event::End(BytesEnd::new(&tag_name)))?;
                }
            }
            Ok(Event::Eof) => break,
            Ok(ev) => emit_event(&mut writer, ev)?,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
        }
    }

    if !saw_sheet_data {
        return Err("worksheet XML missing <sheetData>".to_string());
    }
    String::from_utf8(writer.into_inner().into_inner()).map_err(|e| format!("invalid UTF-8 in patched worksheet XML: {e}"))
}
