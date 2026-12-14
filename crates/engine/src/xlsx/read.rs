//! Streaming OOXML (`.xlsx`/`.xlsm`) reader built on `quick-xml` and [`super::zip`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use quick_xml::Reader;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};

use super::zip::ZipArchive;
use super::{XlsxCell, XlsxSheetData, format_a1_ref, parse_a1_range, parse_a1_ref};

/// Most shared string items accepted in `xl/sharedStrings.xml`.
const MAX_SHARED_STRINGS: usize = 200_000;
/// Most populated cells accepted in one worksheet.
const MAX_PARSED_CELLS: usize = 400_000;

/// Local XML tag name (stripping any namespace prefix like `x:` or `r:`).
pub(super) fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Read an XML attribute by local name (ignoring namespace prefix).
pub(super) fn attr_value(tag: &BytesStart<'_>, name: &str) -> Option<String> {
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
    let (target, rel_type) =
        rels.get(&chosen.1).ok_or_else(|| format!("invalid .xlsx workbook: missing relationship {} for sheet '{}'", chosen.1, chosen.0))?;
    if !rel_type.trim().ends_with("/worksheet") {
        return Err(format!("sheet '{}' is not a worksheet (relationship type: {rel_type:?})", chosen.0));
    }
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

fn parse_workbook_rels(xml: &str) -> Result<HashMap<String, (String, String)>, String> {
    let mut reader = Reader::from_str(xml);
    let mut rels = HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local_name(e.name().as_ref()) == "Relationship" => {
                if let (Some(id), Some(target)) = (attr_value(&e, "Id"), attr_value(&e, "Target")) {
                    let rel_type = attr_value(&e, "Type").unwrap_or_default();
                    rels.insert(id, (target, rel_type));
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
fn parse_shared_strings(archive: &ZipArchive<'_>, budget: &mut usize) -> Result<Vec<String>, String> {
    if !archive.contains("xl/sharedStrings.xml") {
        return Ok(Vec::new());
    }
    let xml = archive.read_entry_str("xl/sharedStrings.xml", budget)?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut rph_depth = 0usize;
    let mut cur = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());
                if tag == "si" {
                    in_si = true;
                    in_t = false;
                    rph_depth = 0;
                    cur.clear();
                } else if tag == "rPh" && in_si {
                    rph_depth += 1;
                    in_t = false;
                } else if tag == "t" && in_si && rph_depth == 0 {
                    in_t = true;
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "si" => {
                push_shared_string(&mut strings, String::new())?;
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());
                if tag == "rPh" {
                    rph_depth = rph_depth.saturating_sub(1);
                } else if tag == "t" {
                    in_t = false;
                } else if tag == "si" && in_si {
                    push_shared_string(&mut strings, std::mem::take(&mut cur))?;
                    in_si = false;
                    in_t = false;
                    rph_depth = 0;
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
    in_is_rph_depth: usize,
    has_f: bool,
    has_v: bool,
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
        self.in_is_rph_depth = 0;
        self.has_f = false;
        self.has_v = false;
        self.val.clear();
        self.inline.clear();
    }

    fn finish(&mut self, shared: &[String], text_bytes: &mut usize) -> Result<Option<((usize, usize), XlsxCell, bool)>, String> {
        if !self.active {
            return Ok(None);
        }
        self.active = false;
        self.in_v = false;
        self.in_is = false;
        self.in_is_t = false;
        self.in_is_rph_depth = 0;
        let pending_recalc = self.has_f && !self.has_v;
        let cell = if pending_recalc { XlsxCell::Empty } else { decode_cell(&self.kind, &self.val, &mut self.inline, shared, text_bytes)? };
        self.val.clear();
        self.inline.clear();
        self.kind.clear();
        if pending_recalc || !matches!(cell, XlsxCell::Empty) { Ok(Some((self.coord, cell, pending_recalc))) } else { Ok(None) }
    }
}

fn charge_text_budget(text_bytes: &mut usize, add: usize) -> Result<(), String> {
    *text_bytes = text_bytes.saturating_add(add);
    if *text_bytes > super::zip::MAX_TOTAL_UNCOMPRESSED {
        return Err(format!("worksheet text exceeds {} bytes", super::zip::MAX_TOTAL_UNCOMPRESSED));
    }
    Ok(())
}

fn decode_cell(kind: &str, val: &str, inline: &mut String, shared: &[String], text_bytes: &mut usize) -> Result<XlsxCell, String> {
    match kind {
        "s" => match val.trim().parse::<usize>().ok().and_then(|idx| shared.get(idx)) {
            Some(s) => {
                charge_text_budget(text_bytes, s.len())?;
                Ok(XlsxCell::Text(s.clone()))
            }
            None => Ok(XlsxCell::Empty),
        },
        "inlineStr" => {
            charge_text_budget(text_bytes, inline.len())?;
            Ok(XlsxCell::Text(std::mem::take(inline)))
        }
        "b" => match val.trim() {
            "1" | "true" | "TRUE" => Ok(XlsxCell::Bool(true)),
            "0" | "false" | "FALSE" => Ok(XlsxCell::Bool(false)),
            _ => Ok(XlsxCell::Empty),
        },
        "str" | "e" => {
            charge_text_budget(text_bytes, val.len())?;
            Ok(XlsxCell::Text(val.to_string()))
        }
        _ => {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                Ok(XlsxCell::Empty)
            } else if let Some(n) = super::parse_exact_f64(trimmed) {
                Ok(XlsxCell::Number(n))
            } else {
                charge_text_budget(text_bytes, val.len())?;
                Ok(XlsxCell::Text(val.to_string()))
            }
        }
    }
}

struct SheetState {
    cur_row: usize,
    next_col: usize,
    acc: CellAccum,
    grid: BTreeMap<(usize, usize), XlsxCell>,
    pending_recalc: BTreeSet<(usize, usize)>,
    text_bytes: usize,
}

impl SheetState {
    fn new() -> Self {
        Self { cur_row: 0, next_col: 0, acc: CellAccum::default(), grid: BTreeMap::new(), pending_recalc: BTreeSet::new(), text_bytes: 0 }
    }

    fn start_row(&mut self, e: &BytesStart<'_>) {
        if let Some(r) = attr_value(e, "r").and_then(|s| s.parse::<usize>().ok()).filter(|&r| r >= 1) {
            self.cur_row = r - 1;
        }
        self.next_col = 0;
    }

    fn cell_coord(&self, e: &BytesStart<'_>) -> Result<(usize, usize), String> {
        match attr_value(e, "r") {
            Some(r) => parse_a1_ref(&r).ok_or_else(|| format!("invalid cell reference {r:?}")),
            None => Ok((self.cur_row, self.next_col)),
        }
    }

    fn handle_start(&mut self, e: &BytesStart<'_>) -> Result<(), String> {
        match local_name(e.name().as_ref()) {
            "row" => self.start_row(e),
            "c" => {
                let coord = self.cell_coord(e)?;
                self.next_col = coord.1.saturating_add(1);
                self.acc.start(coord, attr_value(e, "t").unwrap_or_default());
            }
            "f" if self.acc.active => self.acc.has_f = true,
            "v" if self.acc.active => {
                self.acc.in_v = true;
                self.acc.has_v = true;
            }
            "is" if self.acc.active => self.acc.in_is = true,
            "rPh" if self.acc.active && self.acc.in_is => {
                self.acc.in_is_rph_depth += 1;
                self.acc.in_is_t = false;
            }
            "t" if self.acc.active && self.acc.in_is && self.acc.in_is_rph_depth == 0 => self.acc.in_is_t = true,
            _ => {}
        }
        Ok(())
    }

    fn handle_end(&mut self, tag: &str, shared: &[String]) -> Result<(), String> {
        match tag {
            "v" => self.acc.in_v = false,
            "rPh" => self.acc.in_is_rph_depth = self.acc.in_is_rph_depth.saturating_sub(1),
            "t" => self.acc.in_is_t = false,
            "is" => {
                self.acc.in_is = false;
                self.acc.in_is_t = false;
                self.acc.in_is_rph_depth = 0;
            }
            "c" => {
                if let Some((coord, cell, pending_recalc)) = self.acc.finish(shared, &mut self.text_bytes)? {
                    if pending_recalc {
                        if self.grid.len().saturating_add(self.pending_recalc.len()) >= MAX_PARSED_CELLS {
                            return Err(format!("worksheet exceeds {MAX_PARSED_CELLS} cells"));
                        }
                        self.pending_recalc.insert(coord);
                    } else {
                        if self.grid.len().saturating_add(self.pending_recalc.len()) >= MAX_PARSED_CELLS {
                            return Err(format!("worksheet exceeds {MAX_PARSED_CELLS} cells"));
                        }
                        self.grid.insert(coord, cell);
                    }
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

/// Parse a worksheet XML string into a sparse `(row, col) -> XlsxCell` map plus any formula cells
/// whose cached `<v>` is absent (pending recalculation).
fn parse_worksheet_grid(xml: &str, shared: &[String]) -> Result<(BTreeMap<(usize, usize), XlsxCell>, BTreeSet<(usize, usize)>), String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut st = SheetState::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => st.handle_start(&e)?,
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                "row" => {
                    st.start_row(&e);
                    st.cur_row = st.cur_row.saturating_add(1);
                }
                "c" => {
                    let coord = st.cell_coord(&e)?;
                    st.next_col = coord.1.saturating_add(1);
                }
                "f" if st.acc.active => st.acc.has_f = true,
                _ => {}
            },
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
    Ok((st.grid, st.pending_recalc))
}

/// Return the ordered list of worksheet names from an `.xlsx` / `.xlsm` workbook.
pub fn list_sheets(bytes: &[u8]) -> Result<Vec<String>, String> {
    let archive = ZipArchive::open(bytes)?;
    let mut budget = 0usize;
    let wb_xml = archive.read_entry_str("xl/workbook.xml", &mut budget)?;
    let sheets = parse_workbook_sheets(&wb_xml)?;
    Ok(sheets.into_iter().map(|(name, _)| name).collect())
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
    let (grid, pending_recalc) = parse_worksheet_grid(&sheet_xml, &shared)?;

    let (r0, c0, r1, c1) = match explicit_range {
        Some(rng) => (rng.start_row, rng.start_col, rng.end_row, rng.end_col),
        None => {
            if grid.is_empty() && pending_recalc.is_empty() {
                return Ok(XlsxSheetData { sheet_name, rows: Vec::new(), truncated: false });
            }
            let max_r = grid.keys().chain(pending_recalc.iter()).map(|(r, _)| *r).max().unwrap_or(0);
            let max_c = grid.keys().chain(pending_recalc.iter()).map(|(_, c)| *c).max().unwrap_or(0);
            (0, 0, max_r, max_c)
        }
    };

    let span_rows = r1.saturating_sub(r0).saturating_add(1);
    let span_cols = c1.saturating_sub(c0).saturating_add(1);
    let truncated = span_rows > max_rows || span_cols > max_cols;
    let row_count = span_rows.min(max_rows);
    let col_count = span_cols.min(max_cols);
    if row_count.checked_mul(col_count).is_none_or(|cells| cells > MAX_PARSED_CELLS) {
        return Err(format!("worksheet range exceeds {MAX_PARSED_CELLS} cells"));
    }
    let mut rows = Vec::with_capacity(row_count);
    let mut mat_bytes = 0usize;
    const MAX_MATERIALIZED_BYTES: usize = 32 << 20;
    for dr in 0..row_count {
        let mut row = Vec::with_capacity(col_count);
        for dc in 0..col_count {
            let coord = (r0 + dr, c0 + dc);
            if pending_recalc.contains(&coord) {
                return Err(format!(
                    "cell {} contains a formula whose cached value requires recalculation in a spreadsheet application",
                    format_a1_ref(coord.0, coord.1)
                ));
            }
            let text = grid.get(&coord).map(XlsxCell::display).unwrap_or_default();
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
