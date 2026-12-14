//! Minimal OOXML (`.xlsx`) writer and range-preserving write-back updater.

use std::collections::BTreeMap;
use std::fmt::Write;

use quick_xml::escape::escape;

use super::read::{parse_shared_strings, parse_worksheet_grid, resolve_sheet_target};
use super::zip::{ZipArchive, ZipWriter};
use super::{XlsxCell, format_a1_ref, parse_a1_range};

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

/// Sanitize a worksheet name to satisfy Excel's 31-char / forbidden-character rules.
fn sanitize_sheet_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':')).take(31).collect();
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
        let style_attr = if bold_header_row == Some(r) { " s=\"1\"" } else { "" };
        let _ = writeln!(xml, "    <row r=\"{row_num}\">");
        for (c, cell) in cells {
            write_cell_xml(&mut xml, r, c, style_attr, cell);
        }
        xml.push_str("    </row>\n");
    }
    xml.push_str("  </sheetData>\n</worksheet>");
    xml
}

fn write_cell_xml(xml: &mut String, r: usize, c: usize, style_attr: &str, cell: &XlsxCell) {
    let r_ref = format_a1_ref(r, c);
    match cell {
        XlsxCell::Empty => {}
        XlsxCell::Number(v) if v.is_finite() => {
            let text = if *v == 0.0 { "0".to_string() } else { format!("{v}") };
            let _ = writeln!(xml, "      <c r=\"{r_ref}\"{style_attr} t=\"n\"><v>{text}</v></c>");
        }
        XlsxCell::Number(_) => {}
        XlsxCell::Bool(b) => {
            let bit = if *b { "1" } else { "0" };
            let _ = writeln!(xml, "      <c r=\"{r_ref}\"{style_attr} t=\"b\"><v>{bit}</v></c>");
        }
        XlsxCell::Text(s) => {
            let esc = escape(s);
            let _ = writeln!(xml, "      <c r=\"{r_ref}\"{style_attr} t=\"inlineStr\"><is><t xml:space=\"preserve\">{esc}</t></is></c>");
        }
    }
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
    if let Some(rng) = parsed_range {
        let cap_rows = rng.end_row.saturating_sub(rng.start_row).saturating_add(1);
        let cap_cols = rng.end_col.saturating_sub(rng.start_col).saturating_add(1);
        let max_row_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        if rows.len() > cap_rows || max_row_cols > cap_cols {
            return Err(format!("table data ({}x{max_row_cols}) exceeds linked range ({cap_rows}x{cap_cols})", rows.len()));
        }
    }
    let origin = parsed_range.map(|r| (r.start_row, r.start_col)).unwrap_or((0, 0));
    let Some(bytes) = existing_bytes else {
        let mut grid = BTreeMap::new();
        apply_rows_to_grid(&mut grid, origin, parsed_range, rows);
        return package_single_sheet(sheet.unwrap_or("Sheet1"), &grid, None);
    };

    let archive = ZipArchive::open(bytes)?;
    let mut budget = 0usize;
    let (_sheet_name, target_path) = resolve_sheet_target(&archive, sheet, &mut budget)?;
    let shared = parse_shared_strings(&archive, &mut budget)?;
    let sheet_xml = archive.read_entry_str(&target_path, &mut budget)?;
    let mut grid = parse_worksheet_grid(&sheet_xml, &shared)?;

    if let Some(rng) = parsed_range {
        grid.retain(|&(r, c), _| !(r >= rng.start_row && r <= rng.end_row && c >= rng.start_col && c <= rng.end_col));
    } else {
        grid.clear();
    }
    apply_rows_to_grid(&mut grid, origin, parsed_range, rows);
    let updated_xml = build_worksheet_xml(&grid, None);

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

fn apply_rows_to_grid(grid: &mut BTreeMap<(usize, usize), XlsxCell>, origin: (usize, usize), clip: Option<super::CellRange>, rows: &[Vec<XlsxCell>]) {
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
