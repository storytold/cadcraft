//! Streaming OOXML (`.xlsx`/`.xlsm`) reader built on `quick-xml` and [`super::zip`].

use std::collections::{BTreeMap, HashMap};

use quick_xml::Reader;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};

use super::zip::ZipArchive;
use super::{XlsxCell, XlsxSheetData, parse_a1_range, parse_a1_ref};

/// Most shared string items accepted in `xl/sharedStrings.xml`.
const MAX_SHARED_STRINGS: usize = 200_000;
/// Most populated cells accepted in one worksheet.
const MAX_PARSED_CELLS: usize = 400_000;

/// Local XML tag name (stripping any namespace prefix like `x:` or `r:`).
fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Read an XML attribute by local name (ignoring namespace prefix).
fn attr_value(tag: &BytesStart<'_>, name: &str) -> Option<String> {
    for attr in tag.attributes().flatten() {
        if local_name(attr.key.as_ref()) == name
            && let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

/// Append a `GeneralRef` event (predefined entity or numeric character reference) into `buf`.
fn push_general_ref(buf: &mut String, e: &BytesRef<'_>) {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        buf.push(ch);
    } else if let Some(resolved) = resolve_xml_entity(e.as_ref()) {
        buf.push_str(resolved);
    }
}

/// Resolve a worksheet's `(sheet_name, zip_entry_path)` from `xl/workbook.xml` and
/// `xl/_rels/workbook.xml.rels`.
pub(super) fn resolve_sheet_target(archive: &ZipArchive<'_>, sheet: Option<&str>, budget: &mut usize) -> Result<(String, String), String> {
    let wb_xml = archive.read_entry_str("xl/workbook.xml", budget)?;
    let sheets = parse_workbook_sheets(&wb_xml)?;
    if sheets.is_empty() {
        return Err("invalid .xlsx workbook: contains no worksheets".into());
    }
    let chosen = pick_sheet(&sheets, sheet)?;
    let rels_xml = archive.read_entry_str("xl/_rels/workbook.xml.rels", budget)?;
    let rels = parse_workbook_rels(&rels_xml)?;
    let target = rels.get(&chosen.1).ok_or_else(|| format!("invalid .xlsx workbook: missing relationship {} for sheet '{}'", chosen.1, chosen.0))?;
    let entry_path = normalize_rel_target(target)?;
    Ok((chosen.0.clone(), entry_path))
}

fn pick_sheet<'a>(sheets: &'a [(String, String)], sheet: Option<&str>) -> Result<&'a (String, String), String> {
    let Some(query) = sheet.map(str::trim).filter(|s| !s.is_empty()) else {
        return sheets.first().ok_or_else(|| "workbook has no sheets".to_string());
    };
    if let Some(found) = sheets.iter().find(|(name, _)| name.eq_ignore_ascii_case(query)) {
        return Ok(found);
    }
    if let Ok(idx) = query.parse::<usize>()
        && idx >= 1
        && let Some(found) = sheets.get(idx - 1)
    {
        return Ok(found);
    }
    let names: Vec<&str> = sheets.iter().map(|(n, _)| n.as_str()).collect();
    Err(format!("worksheet '{query}' not found (available: {})", names.join(", ")))
}

fn normalize_rel_target(target: &str) -> Result<String, String> {
    let cleaned = target.replace('\\', "/");
    if cleaned.contains('\0') || cleaned.split('/').any(|s| s == "..") {
        return Err(format!("invalid worksheet relationship target: {target}"));
    }
    if let Some(stripped) = cleaned.strip_prefix('/') {
        Ok(stripped.to_string())
    } else if cleaned.starts_with("xl/") {
        Ok(cleaned)
    } else {
        Ok(format!("xl/{cleaned}"))
    }
}

fn parse_workbook_sheets(xml: &str) -> Result<Vec<(String, String)>, String> {
    let mut reader = Reader::from_str(xml);
    let mut sheets = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local_name(e.name().as_ref()) == "sheet" => {
                if let (Some(name), Some(rid)) = (attr_value(&e, "name"), attr_value(&e, "id")) {
                    sheets.push((name, rid));
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("failed to parse xl/workbook.xml: {e}")),
            _ => {}
        }
    }
    Ok(sheets)
}

fn parse_workbook_rels(xml: &str) -> Result<HashMap<String, String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut rels = HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local_name(e.name().as_ref()) == "Relationship" => {
                if let (Some(id), Some(target)) = (attr_value(&e, "Id"), attr_value(&e, "Target")) {
                    rels.insert(id, target);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("failed to parse workbook relationships: {e}")),
            _ => {}
        }
    }
    Ok(rels)
}

/// Parse optional `xl/sharedStrings.xml`.
pub(super) fn parse_shared_strings(archive: &ZipArchive<'_>, budget: &mut usize) -> Result<Vec<String>, String> {
    if !archive.contains("xl/sharedStrings.xml") {
        return Ok(Vec::new());
    }
    let xml = archive.read_entry_str("xl/sharedStrings.xml", budget)?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut cur = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());
                if tag == "si" {
                    in_si = true;
                    cur.clear();
                } else if tag == "t" && in_si {
                    in_t = true;
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "si" => {
                push_shared_string(&mut strings, String::new())?;
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());
                if tag == "t" {
                    in_t = false;
                } else if tag == "si" && in_si {
                    push_shared_string(&mut strings, std::mem::take(&mut cur))?;
                    in_si = false;
                    in_t = false;
                }
            }
            Ok(Event::Text(e)) if in_t => cur.push_str(e.as_ref()),
            Ok(Event::CData(e)) if in_t => cur.push_str(e.as_ref()),
            Ok(Event::GeneralRef(e)) if in_t => push_general_ref(&mut cur, &e),
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("failed to parse sharedStrings.xml: {e}")),
            _ => {}
        }
    }
    Ok(strings)
}

fn push_shared_string(strings: &mut Vec<String>, s: String) -> Result<(), String> {
    if strings.len() >= MAX_SHARED_STRINGS {
        return Err(format!("sharedStrings.xml exceeds {MAX_SHARED_STRINGS} strings"));
    }
    strings.push(s);
    Ok(())
}

#[derive(Default)]
struct CellAccum {
    active: bool,
    coord: (usize, usize),
    kind: String,
    in_v: bool,
    in_is: bool,
    in_is_t: bool,
    val: String,
    inline: String,
}

impl CellAccum {
    fn start(&mut self, coord: (usize, usize), kind: String) {
        self.active = true;
        self.coord = coord;
        self.kind = kind;
        self.in_v = false;
        self.in_is = false;
        self.in_is_t = false;
        self.val.clear();
        self.inline.clear();
    }

    fn finish(&mut self, shared: &[String]) -> Option<((usize, usize), XlsxCell)> {
        if !self.active {
            return None;
        }
        self.active = false;
        self.in_v = false;
        self.in_is = false;
        self.in_is_t = false;
        let cell = decode_cell(&self.kind, &self.val, &self.inline, shared);
        self.val.clear();
        self.inline.clear();
        self.kind.clear();
        (!matches!(cell, XlsxCell::Empty)).then_some((self.coord, cell))
    }
}

fn decode_cell(kind: &str, val: &str, inline: &str, shared: &[String]) -> XlsxCell {
    match kind {
        "s" => val.trim().parse::<usize>().ok().and_then(|idx| shared.get(idx)).map(|s| XlsxCell::Text(s.clone())).unwrap_or(XlsxCell::Empty),
        "inlineStr" => XlsxCell::Text(inline.to_string()),
        "b" => match val.trim() {
            "1" | "true" | "TRUE" => XlsxCell::Bool(true),
            "0" | "false" | "FALSE" => XlsxCell::Bool(false),
            _ => XlsxCell::Empty,
        },
        "str" | "e" => XlsxCell::Text(val.to_string()),
        _ => {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                XlsxCell::Empty
            } else if let Some(n) = super::parse_exact_f64(trimmed) {
                XlsxCell::Number(n)
            } else {
                XlsxCell::Text(val.to_string())
            }
        }
    }
}

struct SheetState {
    cur_row: usize,
    next_col: usize,
    acc: CellAccum,
    grid: BTreeMap<(usize, usize), XlsxCell>,
    text_bytes: usize,
}

impl SheetState {
    fn new() -> Self {
        Self { cur_row: 0, next_col: 0, acc: CellAccum::default(), grid: BTreeMap::new(), text_bytes: 0 }
    }

    fn handle_start(&mut self, e: &BytesStart<'_>) {
        match local_name(e.name().as_ref()) {
            "row" => {
                if let Some(r) = attr_value(e, "r").and_then(|s| s.parse::<usize>().ok()).filter(|&r| r >= 1) {
                    self.cur_row = r - 1;
                }
                self.next_col = 0;
            }
            "c" => {
                let coord = attr_value(e, "r").and_then(|r| parse_a1_ref(&r)).unwrap_or((self.cur_row, self.next_col));
                self.next_col = coord.1.saturating_add(1);
                self.acc.start(coord, attr_value(e, "t").unwrap_or_default());
            }
            "v" if self.acc.active => self.acc.in_v = true,
            "is" if self.acc.active => self.acc.in_is = true,
            "t" if self.acc.active && self.acc.in_is => self.acc.in_is_t = true,
            _ => {}
        }
    }

    fn handle_end(&mut self, tag: &str, shared: &[String]) -> Result<(), String> {
        match tag {
            "v" => self.acc.in_v = false,
            "t" => self.acc.in_is_t = false,
            "is" => {
                self.acc.in_is = false;
                self.acc.in_is_t = false;
            }
            "c" => {
                if let Some((coord, cell)) = self.acc.finish(shared) {
                    if self.grid.len() >= MAX_PARSED_CELLS {
                        return Err(format!("worksheet exceeds {MAX_PARSED_CELLS} cells"));
                    }
                    if let XlsxCell::Text(s) = &cell {
                        self.text_bytes = self.text_bytes.saturating_add(s.len());
                        if self.text_bytes > super::zip::MAX_TOTAL_UNCOMPRESSED {
                            return Err(format!("worksheet text exceeds {} bytes", super::zip::MAX_TOTAL_UNCOMPRESSED));
                        }
                    }
                    self.grid.insert(coord, cell);
                }
            }
            "row" => self.cur_row = self.cur_row.saturating_add(1),
            _ => {}
        }
        Ok(())
    }

    fn push_text(&mut self, s: &str) {
        if self.acc.in_v {
            self.acc.val.push_str(s);
        } else if self.acc.in_is_t {
            self.acc.inline.push_str(s);
        }
    }
}

/// Parse a worksheet XML string into a sparse `(row, col) -> XlsxCell` map (0-based indices).
pub(super) fn parse_worksheet_grid(xml: &str, shared: &[String]) -> Result<BTreeMap<(usize, usize), XlsxCell>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut st = SheetState::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => st.handle_start(&e),
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "c" => {
                let coord = attr_value(&e, "r").and_then(|r| parse_a1_ref(&r));
                st.next_col = coord.map_or(st.next_col, |c| c.1).saturating_add(1);
            }
            Ok(Event::End(e)) => st.handle_end(local_name(e.name().as_ref()), shared)?,
            Ok(Event::Text(e)) if st.acc.active => st.push_text(e.as_ref()),
            Ok(Event::CData(e)) if st.acc.active => st.push_text(e.as_ref()),
            Ok(Event::GeneralRef(e)) if st.acc.active => {
                if st.acc.in_v {
                    push_general_ref(&mut st.acc.val, &e);
                } else if st.acc.in_is_t {
                    push_general_ref(&mut st.acc.inline, &e);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("failed to parse worksheet XML: {e}")),
            _ => {}
        }
    }
    Ok(st.grid)
}

/// Read an `.xlsx` / `.xlsm` workbook from `bytes`, returning string rows for `sheet` and `range`.
pub fn read_xlsx(bytes: &[u8], sheet: Option<&str>, range: Option<&str>, max_rows: usize, max_cols: usize) -> Result<XlsxSheetData, String> {
    let explicit_range = match range.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => Some(parse_a1_range(r)?),
        None => None,
    };
    let archive = ZipArchive::open(bytes)?;
    let mut budget = 0usize;
    let (sheet_name, target_path) = resolve_sheet_target(&archive, sheet, &mut budget)?;
    let shared = parse_shared_strings(&archive, &mut budget)?;
    let sheet_xml = archive.read_entry_str(&target_path, &mut budget)?;
    let grid = parse_worksheet_grid(&sheet_xml, &shared)?;

    let (r0, c0, r1, c1) = match explicit_range {
        Some(rng) => (rng.start_row, rng.start_col, rng.end_row, rng.end_col),
        None => {
            if grid.is_empty() {
                return Ok(XlsxSheetData { sheet_name, rows: Vec::new(), truncated: false });
            }
            let max_r = grid.keys().map(|(r, _)| *r).max().unwrap_or(0);
            let max_c = grid.keys().map(|(_, c)| *c).max().unwrap_or(0);
            (0, 0, max_r, max_c)
        }
    };

    let span_rows = r1.saturating_sub(r0).saturating_add(1);
    let span_cols = c1.saturating_sub(c0).saturating_add(1);
    let truncated = span_rows > max_rows || span_cols > max_cols;
    let row_count = span_rows.min(max_rows);
    let col_count = span_cols.min(max_cols);
    let mut rows = Vec::with_capacity(row_count);
    let mut mat_bytes = 0usize;
    const MAX_MATERIALIZED_BYTES: usize = 32 << 20;
    for dr in 0..row_count {
        let mut row = Vec::with_capacity(col_count);
        for dc in 0..col_count {
            let text = grid.get(&(r0 + dr, c0 + dc)).map(XlsxCell::display).unwrap_or_default();
            mat_bytes = mat_bytes.saturating_add(text.len());
            if mat_bytes > MAX_MATERIALIZED_BYTES {
                return Err(format!("worksheet materialized output exceeds {MAX_MATERIALIZED_BYTES} bytes"));
            }
            row.push(text);
        }
        rows.push(row);
    }
    Ok(XlsxSheetData { sheet_name, rows, truncated })
}
