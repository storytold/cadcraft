//! Pure-Rust, bounded OOXML (`.xlsx`/`.xlsm`) spreadsheet reader and `.xlsx` writer.
//!
//! Used by `DATALINK`, `DATALINKUPDATE`, `TABLEEXPORT`, and `DATAEXTRACTION`.

mod read;
mod write;
mod zip;

pub use read::{list_sheets, read_xlsx};
pub use write::{write_back_xlsx, write_xlsx};

/// Maximum Excel row index (1-based: 1..=1_048_576).
const MAX_SHEET_ROWS: usize = 1_048_576;
/// Maximum Excel column index (1-based: 1..=16_384, i.e. `XFD`).
const MAX_SHEET_COLS: usize = 16_384;

/// One typed spreadsheet cell.
#[derive(Clone, Debug, PartialEq)]
pub enum XlsxCell {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
}

/// Parse `trimmed` as an `f64` only when IEEE-754 float representation preserves exact meaning
/// (rejecting leading-zero identifier codes, underflowed nonzeros, >53-bit integers, and
/// high-magnitude fractional numbers whose decimal precision is rounded).
pub(crate) fn parse_exact_f64(trimmed: &str) -> Option<f64> {
    let unsigned = trimmed.strip_prefix('-').or_else(|| trimmed.strip_prefix('+')).unwrap_or(trimmed);
    if unsigned.is_empty() {
        return None;
    }
    let has_leading_zero_code =
        unsigned.len() > 1 && unsigned.starts_with('0') && !unsigned.starts_with("0.") && !unsigned.starts_with("0e") && !unsigned.starts_with("0E");
    if has_leading_zero_code {
        return None;
    }

    let (sig_part, exp) = match unsigned.find(['e', 'E']) {
        Some(idx) => {
            let exp_str = &unsigned[idx + 1..];
            if exp_str.is_empty() {
                return None;
            }
            let exp = exp_str.parse::<i32>().ok()?;
            (&unsigned[..idx], exp)
        }
        None => (unsigned, 0),
    };
    let (int_part, frac_part) = match sig_part.split_once('.') {
        Some((a, b)) => {
            if b.contains('.') {
                return None;
            }
            (a, b)
        }
        None => (sig_part, ""),
    };
    if (int_part.is_empty() && frac_part.is_empty())
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let frac_len = i32::try_from(frac_part.len()).ok()?;
    let all_digits = format!("{int_part}{frac_part}");
    let no_leading = all_digits.trim_start_matches('0');
    let sig_digits = no_leading.trim_end_matches('0');

    let v = trimmed.parse::<f64>().ok().filter(|v| v.is_finite())?;
    if sig_digits.is_empty() {
        return Some(v);
    }
    if v == 0.0 {
        return None;
    }

    let stripped_trailing = i32::try_from(no_leading.len().saturating_sub(sig_digits.len())).ok()?;
    let eff_exp = exp.checked_sub(frac_len)?.checked_add(stripped_trailing)?;
    if eff_exp >= 0 {
        let pow = u32::try_from(eff_exp).ok()?;
        let sig = sig_digits.parse::<u128>().ok()?;
        let exact = 10u128.checked_pow(pow).and_then(|p| sig.checked_mul(p))?;
        if exact > (1u128 << 53) || (v.abs() as u128) != exact {
            return None;
        }
    } else if v.abs() >= (1u64 << 52) as f64 {
        return None;
    }
    Some(v)
}

impl XlsxCell {
    /// Classify a CAD table cell's display text as an Excel value while preserving leading-zero
    /// identifiers (e.g. `"0042"`) and >53-bit integer IDs as text.
    pub fn from_table_text(text: &str) -> Self {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return XlsxCell::Empty;
        }
        if let Some(v) = parse_exact_f64(trimmed) {
            return XlsxCell::Number(v);
        }
        XlsxCell::Text(text.to_string())
    }

    /// Format this cell for display in a CAD `Table`.
    pub fn display(&self) -> String {
        match self {
            XlsxCell::Empty => String::new(),
            XlsxCell::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            XlsxCell::Text(s) => s.clone(),
            XlsxCell::Number(v) => {
                if !v.is_finite() {
                    String::new()
                } else if *v == 0.0 {
                    "0".to_string()
                } else {
                    format!("{v}")
                }
            }
        }
    }
}

/// 0-based inclusive cell range parsed from Excel A1 notation (e.g. `A2:D10`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRange {
    pub start_row: usize,
    pub start_col: usize,
    pub end_row: usize,
    pub end_col: usize,
}

/// Worksheet read result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XlsxSheetData {
    pub sheet_name: String,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

/// Parse an Excel A1 cell reference (optional `$` anchors) into 0-based `(row, col)`.
pub fn parse_a1_ref(s: &str) -> Option<(usize, usize)> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'$'));
    let (col, next) = parse_a1_col(bytes, i)?;
    i = next;
    if bytes.get(i) == Some(&b'$') {
        i += 1;
    }
    let row = parse_a1_row(bytes, i)?;
    Some((row - 1, col - 1))
}

fn parse_a1_col(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut i = start;
    let mut col: usize = 0;
    while let Some(&b) = bytes.get(i) {
        if !b.is_ascii_alphabetic() {
            break;
        }
        let digit = usize::from(b.to_ascii_uppercase() - b'A') + 1;
        col = col.checked_mul(26)?.checked_add(digit)?;
        if col > MAX_SHEET_COLS {
            return None;
        }
        i += 1;
    }
    (i > start && col > 0).then_some((col, i))
}

fn parse_a1_row(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    let mut row: usize = 0;
    while let Some(&b) = bytes.get(i) {
        if !b.is_ascii_digit() {
            return None;
        }
        row = row.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
        if row > MAX_SHEET_ROWS {
            return None;
        }
        i += 1;
    }
    (i > start && row > 0).then_some(row)
}

/// Format 0-based `(row, col)` into Excel A1 notation (e.g. `(0, 0)` -> `"A1"`).
pub fn format_a1_ref(row: usize, col: usize) -> String {
    let mut letters = Vec::new();
    let mut n = col + 1;
    while n > 0 {
        let rem = (n - 1) % 26;
        letters.push((b'A' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    let col_str: String = letters.into_iter().rev().collect();
    format!("{col_str}{}", row + 1)
}

/// Parse an Excel A1 range (e.g. `"A1:D20"` or single cell `"B3"`).
pub fn parse_a1_range(s: &str) -> Result<CellRange, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err("range cannot be empty".into());
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [single] => {
            let (r, c) = parse_a1_ref(single).ok_or_else(|| format!("invalid A1 cell reference: {trimmed:?}"))?;
            Ok(CellRange { start_row: r, start_col: c, end_row: r, end_col: c })
        }
        [a, b] => {
            let (r1, c1) = parse_a1_ref(a).ok_or_else(|| format!("invalid A1 range start: {a:?}"))?;
            let (r2, c2) = parse_a1_ref(b).ok_or_else(|| format!("invalid A1 range end: {b:?}"))?;
            Ok(CellRange { start_row: r1.min(r2), start_col: c1.min(c2), end_row: r1.max(r2), end_col: c1.max(c2) })
        }
        _ => Err(format!("invalid A1 range: {trimmed:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::zip::{ZipArchive, ZipWriter};
    use super::*;

    #[test]
    fn a1_ref_and_range_roundtrip() {
        assert_eq!(parse_a1_ref("A1"), Some((0, 0)));
        assert_eq!(parse_a1_ref("$B$12"), Some((11, 1)));
        assert_eq!(parse_a1_ref("Z1"), Some((0, 25)));
        assert_eq!(parse_a1_ref("AA2"), Some((1, 26)));
        assert_eq!(parse_a1_ref("XFD1048576"), Some((1_048_575, 16_383)));
        assert_eq!(parse_a1_ref("XFE1"), None);
        assert_eq!(parse_a1_ref("A0"), None);
        assert_eq!(parse_a1_ref("1A"), None);

        assert_eq!(format_a1_ref(0, 0), "A1");
        assert_eq!(format_a1_ref(0, 25), "Z1");
        assert_eq!(format_a1_ref(1, 26), "AA2");

        let rng = parse_a1_range("D5:B2").unwrap();
        assert_eq!(rng, CellRange { start_row: 1, start_col: 1, end_row: 4, end_col: 3 });
        assert!(parse_a1_range("A1:B2:C3").is_err());
        assert!(parse_a1_range("").is_err());
    }

    #[test]
    fn xlsx_write_and_read_roundtrip_with_special_chars_and_ranges() {
        let rows = vec![
            vec![XlsxCell::Text("Part & <Code>".into()), XlsxCell::Text("Qty".into()), XlsxCell::Text("Active".into())],
            vec![XlsxCell::Text("0042".into()), XlsxCell::Number(12.5), XlsxCell::Bool(true)],
            vec![XlsxCell::Text("Valve \"A\"".into()), XlsxCell::Number(-0.0), XlsxCell::Empty],
        ];
        let bytes = write_xlsx("BOM / Schedule", &rows, true).unwrap();
        let data = read_xlsx(&bytes, None, None, 2000, 200).unwrap();
        assert_eq!(data.sheet_name, "BOM  Schedule");
        assert_eq!(data.rows, vec![vec!["Part & <Code>", "Qty", "Active"], vec!["0042", "12.5", "TRUE"], vec!["Valve \"A\"", "0", ""],]);

        let sliced = read_xlsx(&bytes, Some("1"), Some("A2:B3"), 2000, 200).unwrap();
        assert_eq!(sliced.rows, vec![vec!["0042", "12.5"], vec!["Valve \"A\"", "0"]]);
    }

    #[test]
    fn multisheet_read_and_write_back_preserves_other_cells_and_sheets() {
        let mut zw = ZipWriter::new();
        zw.add_entry(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Summary" sheetId="1" r:id="rId1"/>
    <sheet name="Parts" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet2.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/sharedStrings.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <si><t>KeepMe</t></si>
  <si><r><t>Rich </t></r><r><t>Bolt &amp; Nut</t></r></si>
  <si><t>SheetOneText</t></si>
</sst>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData><row r="1"><c r="A1" t="s"><v>2</v></c></row></sheetData>
</worksheet>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/worksheets/sheet2.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="n"><v>99</v></c></row>
    <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2" t="n"><v>4</v></c></row>
  </sheetData>
</worksheet>"#,
        )
        .unwrap();
        let bytes = zw.finish().unwrap();

        assert_eq!(list_sheets(&bytes).unwrap(), vec!["Summary", "Parts"]);
        let p = read_xlsx(&bytes, Some("parts"), Some("A2:B2"), 2000, 200).unwrap();
        assert_eq!(p.sheet_name, "Parts");
        assert_eq!(p.rows, vec![vec!["Rich Bolt & Nut", "4"]]);

        let updated =
            write_back_xlsx(Some(&bytes), Some("Parts"), Some("A2:B2"), &[vec![XlsxCell::Text("Washer".into()), XlsxCell::Number(16.0)]]).unwrap();
        let p_after = read_xlsx(&updated, Some("Parts"), None, 2000, 200).unwrap();
        assert_eq!(p_after.rows, vec![vec!["KeepMe", "99"], vec!["Washer", "16"]]);
        let s_after = read_xlsx(&updated, Some("Summary"), None, 2000, 200).unwrap();
        assert_eq!(s_after.rows, vec![vec!["SheetOneText"]]);
    }

    #[test]
    fn rejects_corrupted_and_traversal_archives() {
        assert!(read_xlsx(b"not a zip file", None, None, 100, 100).is_err());

        let mut zw = ZipWriter::new();
        zw.add_entry(
            "xl/workbook.xml",
            br#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        )
        .unwrap();
        zw.add_entry("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="rId1" Target="../../etc/passwd"/></Relationships>"#).unwrap();
        let bad = zw.finish().unwrap();
        assert!(read_xlsx(&bad, None, None, 100, 100).is_err());

        let huge = vec![b'A'; 17 << 20];
        let mut bomb = ZipWriter::new();
        bomb.add_entry_unchecked("xl/workbook.xml", &huge).unwrap();
        let bomb_bytes = bomb.finish().unwrap();
        assert!(read_xlsx(&bomb_bytes, None, None, 100, 100).is_err());

        let mut bounded = ZipWriter::new();
        assert!(bounded.add_entry("xl/worksheets/sheet1.xml", &huge).is_err());
    }

    #[test]
    fn preserves_leading_zero_and_large_integer_identifiers() {
        assert_eq!(XlsxCell::from_table_text("00123"), XlsxCell::Text("00123".into()));
        assert_eq!(XlsxCell::from_table_text("-00123"), XlsxCell::Text("-00123".into()));
        assert_eq!(XlsxCell::from_table_text("+00123"), XlsxCell::Text("+00123".into()));
        assert_eq!(XlsxCell::from_table_text("+123"), XlsxCell::Number(123.0));
        assert_eq!(XlsxCell::from_table_text("+0.5"), XlsxCell::Number(0.5));
        assert_eq!(XlsxCell::from_table_text("9007199254740993"), XlsxCell::Text("9007199254740993".into()));
        assert_eq!(XlsxCell::from_table_text("9007199254740993.0"), XlsxCell::Text("9007199254740993.0".into()));
        assert_eq!(XlsxCell::from_table_text("9007199254740993e0"), XlsxCell::Text("9007199254740993e0".into()));
        assert_eq!(XlsxCell::from_table_text("1e-400"), XlsxCell::Text("1e-400".into()));
        assert_eq!(XlsxCell::from_table_text("12345678901234567890.5"), XlsxCell::Text("12345678901234567890.5".into()));
        assert_eq!(XlsxCell::from_table_text("1.5e2"), XlsxCell::Number(150.0));
        assert_eq!(XlsxCell::from_table_text("-5.25"), XlsxCell::Number(-5.25));
    }

    #[test]
    fn write_back_rejects_range_overflow() {
        let rows = vec![vec![XlsxCell::Text("A".into()), XlsxCell::Text("B".into())], vec![XlsxCell::Text("C".into()), XlsxCell::Text("D".into())]];
        assert!(write_back_xlsx(None, None, Some("A1:A2"), &rows).is_err());
        assert!(write_back_xlsx(None, None, Some("A1:B1"), &rows).is_err());
    }

    #[test]
    fn write_back_preserves_formulas_styles_merges_cols_and_views() {
        let mut zw = ZipWriter::new();
        zw.add_entry(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetViews><sheetView workbookViewId="0"><selection activeCell="C1"/></sheetView></sheetViews>
  <cols><col min="1" max="1" width="24" customWidth="1"/></cols>
  <sheetData>
    <row r="1" ht="20" customHeight="1">
      <c r="A1" s="1" t="inlineStr"><is><t>OldA1</t></is></c>
      <c r="B1" t="n"><v>10</v></c>
      <c r="C1" s="2"><f>SUM(B1:B2)</f><v>30</v></c>
    </row>
    <row r="2">
      <c r="A2" t="n"><v>1</v></c>
      <c r="B2" s="3" t="n"><v>20</v></c>
    </row>
    <row r="4">
      <c r="A4" s="2"><f>A1</f><v>0</v></c>
    </row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="D1:E1"/></mergeCells>
</worksheet>"#,
        )
        .unwrap();
        let bytes = zw.finish().unwrap();

        let new_rows = vec![vec![XlsxCell::Text("NewA1".into()), XlsxCell::Number(7.0)], vec![XlsxCell::Number(8.0), XlsxCell::Empty]];
        let updated = write_back_xlsx(Some(&bytes), Some("Sheet1"), Some("A1:B2"), &new_rows).unwrap();

        let arch = ZipArchive::open(&updated).unwrap();
        let mut budget = 0usize;
        let xml = arch.read_entry_str("xl/worksheets/sheet1.xml", &mut budget).unwrap();

        assert!(xml.contains(r#"<sheetView workbookViewId="0">"#), "{xml}");
        assert!(xml.contains(r#"<col min="1" max="1" width="24" customWidth="1""#), "{xml}");
        assert!(xml.contains(r#"<mergeCells count="1"><mergeCell ref="D1:E1"/></mergeCells>"#), "{xml}");
        assert!(xml.contains(r#"<row r="1" ht="20" customHeight="1">"#), "{xml}");
        assert!(xml.contains(r#"<c r="A1" s="1" t="inlineStr">"#), "{xml}");
        assert!(xml.contains(r#"<c r="B2" s="3"/>"#), "{xml}");
        assert!(xml.contains(r#"<c r="C1" s="2"><f>SUM(B1:B2)</f></c>"#), "formula cache must be invalidated: {xml}");
        assert!(xml.contains(r#"<c r="A4" s="2"><f>A1</f></c>"#), "formula cache in untouched row must be invalidated: {xml}");

        let data = read_xlsx(&updated, Some("Sheet1"), Some("A1:B2"), 100, 100).unwrap();
        assert_eq!(data.rows[0], vec!["NewA1", "7"]);
        assert_eq!(data.rows[1], vec!["8", ""]);
        assert!(read_xlsx(&updated, Some("Sheet1"), None, 100, 100).is_err(), "reading uncached formula range must report pending recalculation");
    }

    #[test]
    fn reader_handles_rph_self_closing_rows_invalid_refs_and_non_worksheets() {
        let mut zw = ZipWriter::new();
        zw.add_entry(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/workbook.xml",
            br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Main" sheetId="1" r:id="rId1"/>
    <sheet name="Chart" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartsheet" Target="chartsheets/sheet1.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.add_entry(
            "xl/sharedStrings.xml",
            "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\n  <si><t>漢字</t><rPh sb=\"0\" eb=\"2\"><t>かんじ</t></rPh></si>\n</sst>"
                .as_bytes(),
        )
        .unwrap();
        zw.add_entry(
            "xl/worksheets/sheet1.xml",
            "<x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\n  <x:sheetData>\n    <x:row r=\"1\">\n      <x:c t=\"s\"><x:v>0</x:v></x:c>\n      <x:c t=\"inlineStr\"><x:is><x:t>日本語</x:t><x:rPh sb=\"0\" eb=\"3\"><x:t>にほんご</x:t></x:rPh></x:is></x:c>\n    </x:row>\n    <x:row r=\"4\"/>\n    <x:row><x:c><x:v>7</x:v></x:c></x:row>\n  </x:sheetData>\n</x:worksheet>"
                .as_bytes(),
        )
        .unwrap();
        zw.add_entry("xl/chartsheets/sheet1.xml", br#"<chartsheet/>"#).unwrap();
        let bytes = zw.finish().unwrap();

        let data = read_xlsx(&bytes, Some("Main"), None, 100, 100).unwrap();
        assert_eq!(data.rows[0], vec!["漢字", "日本語"]);
        assert_eq!(data.rows.len(), 5);
        assert_eq!(data.rows[4], vec!["7", ""]);
        assert!(read_xlsx(&bytes, Some("Chart"), None, 100, 100).is_err(), "chartsheet target must be rejected");
        assert!(
            read_xlsx(&bytes, Some("Main"), Some("A1:XFD1048576"), MAX_SHEET_ROWS, MAX_SHEET_COLS).is_err(),
            "oversized range cell count must be rejected"
        );

        // Invalid explicit cell ref is rejected rather than silently shifted.
        let mut bad_ref = ZipWriter::new();
        bad_ref.add_entry("xl/workbook.xml", br#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#).unwrap();
        bad_ref.add_entry("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).unwrap();
        bad_ref
            .add_entry("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="XFE1"><v>5</v></c></row></sheetData></worksheet>"#)
            .unwrap();
        let bad_ref_bytes = bad_ref.finish().unwrap();
        assert!(read_xlsx(&bad_ref_bytes, None, None, 100, 100).is_err());

        // Prefixed write-back + unstyled clear preserves implicit column positions & XML-escapes control chars.
        let mut impl_zw = ZipWriter::new();
        impl_zw.add_entry("xl/workbook.xml", br#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#).unwrap();
        impl_zw.add_entry("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).unwrap();
        impl_zw.add_entry("xl/worksheets/sheet1.xml", br#"<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><x:sheetData><x:row r="1"><x:c t="n"><x:v>1</x:v></x:c><x:c t="n"><x:v>2</x:v></x:c></x:row></x:sheetData></x:worksheet>"#).unwrap();
        let impl_bytes = impl_zw.finish().unwrap();
        let patched = write_back_xlsx(Some(&impl_bytes), Some("S"), Some("A1:A1"), &[vec![XlsxCell::Empty]]).unwrap();
        let arch = ZipArchive::open(&patched).unwrap();
        let mut b = 0usize;
        let pxml = arch.read_entry_str("xl/worksheets/sheet1.xml", &mut b).unwrap();
        assert!(pxml.contains("<x:c t=\"n\" r=\"B1\">"), "implicit following cell must keep B1 position: {pxml}");
        let back = read_xlsx(&patched, Some("S"), None, 100, 100).unwrap();
        assert_eq!(back.rows, vec![vec!["", "2"]]);

        let ctrl_xlsx = write_xlsx("Bad\x07Name", &[vec![XlsxCell::Text("A\x00B".into())]], false).unwrap();
        let ctrl_read = read_xlsx(&ctrl_xlsx, None, None, 10, 10).unwrap();
        assert_eq!(ctrl_read.rows, vec![vec!["A_x0000_B"]]);
    }

    #[test]
    fn zip_add_raw_enforces_aggregate_limit() {
        let chunk = vec![b'Z'; 10 << 20];
        let mut zw = ZipWriter::new();
        for i in 0..2 {
            zw.add_raw(&format!("e{i}.bin"), &chunk, 8, 0, 11 << 20).unwrap();
        }
        assert!(zw.add_raw("overflow.bin", &chunk, 8, 0, 11 << 20).is_err());
    }
}
