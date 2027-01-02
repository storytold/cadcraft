//! Table data in DXF beyond the plain table: cell styles and per-cell styles and formulas.
//!
//! TABLESTYLE: the Data, Title and Header cell types are written in the groups the public DXF
//! Reference documents (text style 7, height 140, alignment 170, text colour 62, fill colour 63
//! with flag 283, border lineweights 274–279, visibility 284–289 and colours 64–69). Everything
//! else — custom cell styles, per-style margins, data format and precision, true colours — goes
//! into CADCraft xdata (`CELLSTYLES`, JSON). ACAD_TABLE: the cell texts are the evaluated values;
//! row and cell styles and the formulas go into CADCraft xdata (`TABLEX`, JSON).

use cadcraft_color::Color;
use cadcraft_doc::{CellBorder, CellStyle, DataLink, Lineweight, MAX_CELL_STYLES, MAX_TABLE_PARTS, RawTag, Table, TableBreak, TableStyle};
use craft_dxf::{Tag, Version};
use serde::{Deserialize, Serialize};

use crate::dxf_ext::{APP, xdata, xdata_chunks};

/// Marker of the cell styles in a TABLESTYLE's xdata.
pub(crate) const CELLSTYLES: &str = "CELLSTYLES";
/// Written on every TABLESTYLE, before any [`CELLSTYLES`] so older readers skip it.
pub(crate) const ROW_ORDER: &str = "TITLEFIRST";
/// Marker of the extra table data in an ACAD_TABLE's xdata.
pub(crate) const TABLEX: &str = "TABLEX";
/// Largest JSON payload read back, a caret's or a backslash's escape counted as what it stands for.
const MAX_PAYLOAD: usize = 8 << 20;
/// TABLESTYLE group 7 blocks in file order (Open Design Specification for .dwg files,
/// version 5.4.1, section 20.4.101.1).
pub(crate) const CELL_TYPES: [&str; 3] = [CellStyle::DATA, CellStyle::TITLE, CellStyle::HEADER];
/// The order older CADCraft versions wrote.
const OLD_CELL_TYPES: [&str; 3] = [CellStyle::DATA, CellStyle::HEADER, CellStyle::TITLE];

/// The `1000` strings after `marker` in our xdata, joined; `None` without the marker.
fn payload(tags: &[Tag], marker: &str) -> Option<String> {
    let x = xdata(tags, APP);
    let at = x.iter().position(|t| t.code == 1000 && t.str().trim() == marker)?;
    let mut out = String::new();
    for t in x.get(at + 1..).unwrap_or(&[]) {
        if t.code != 1000 {
            continue;
        }
        let s = t.str();
        // An escape is at most six times what it stands for.
        if out.len() + s.len() > 6 * MAX_PAYLOAD {
            return None;
        }
        out.push_str(&s);
    }
    (out.len().saturating_sub(escape_overhead(&out)) <= MAX_PAYLOAD).then_some(out)
}

/// The bytes `json` is longer by for its escapes of carets and backslashes.
fn escape_overhead(json: &str) -> usize {
    let (mut rest, mut added) = (json.as_bytes(), 0);
    while let Some(at) = rest.iter().position(|b| *b == b'\\') {
        rest = rest.get(at..).unwrap_or_default();
        // `^` is one byte of the JSON and `\\` two, where their escapes are six. Any other escape is
        // passed over whole: in `\\u005e`, as typed, the second backslash starts none.
        let (len, more) = if rest.starts_with(CARET.as_bytes()) {
            (CARET.len(), 5)
        } else if rest.starts_with(BACKSLASH.as_bytes()) {
            (BACKSLASH.len(), 4)
        } else {
            (2, 0)
        };
        added += more;
        rest = rest.get(len..).unwrap_or_default();
    }
    added
}

#[derive(Serialize, Deserialize)]
struct CellStylesPayload {
    v: u32,
    /// The style's own text height, which the cell styles not listed follow. Only when the Data
    /// style has another, which is then the one in the group; else the group holds the style's own,
    /// and another program may have changed it since. Absent in older files.
    #[serde(default, rename = "textHeight", skip_serializing_if = "Option::is_none")]
    text_height: Option<f64>,
    styles: Vec<CellStyle>,
}

/// The xdata strings of a table style's cell styles (marker first), or nothing for a plain style.
pub(crate) fn cell_styles_xdata(s: &TableStyle) -> Vec<String> {
    if s.cell_styles.is_empty() {
        return Vec::new();
    }
    let text_height = (s.cell_style(CellStyle::DATA).text_height != s.text_height).then_some(s.text_height);
    let payload = CellStylesPayload { v: 1, text_height, styles: s.cell_styles.clone() };
    let Ok(json) = serde_json::to_string(&payload) else { return Vec::new() };
    std::iter::once(CELLSTYLES.to_string()).chain(json_strings(&json)).collect()
}

/// A style's own order, if known. Older files start with CELLSTYLES even if its payload
/// is damaged or too large to read. Strings inside the payload are never markers.
pub(crate) fn title_first(tags: &[Tag]) -> Option<bool> {
    xdata(tags, APP).iter().filter(|t| t.code == 1000).find_map(|t| match t.str().trim() {
        ROW_ORDER => Some(true),
        CELLSTYLES => Some(false),
        _ => None,
    })
}

/// A colour from an ACI group value.
fn aci(v: i64) -> Color {
    Color::from_aci(i16::try_from(v).unwrap_or(256))
}

/// A table style from a TABLESTYLE object's groups.
pub(crate) fn read_table_style(name: &str, tags: &[Tag], old_file: bool) -> TableStyle {
    let first = |code: i32, set: &[Tag]| set.iter().find(|t| t.code == code).map(|t| t.f64()).filter(|v| v.is_finite());
    let def = TableStyle::default();
    // Groups up to the first cell type (code 7) are the style's own.
    let start = tags.iter().position(|t| t.code == 100 && t.str() == "AcDbTableStyle").unwrap_or(0);
    let body = tags.get(start..).unwrap_or(&[]);
    let body = body.get(..body.iter().position(|t| t.code >= 1000).unwrap_or(body.len())).unwrap_or(&[]);
    let head_end = body.iter().position(|t| t.code == 7).unwrap_or(body.len());
    let head = body.get(..head_end).unwrap_or(&[]);
    // Each cell type starts at a code 7 group.
    let mut blocks: Vec<&[Tag]> = Vec::new();
    let mut i = head_end;
    while i < body.len() && blocks.len() < CELL_TYPES.len() {
        let next = body.get(i + 1..).and_then(|r| r.iter().position(|t| t.code == 7)).map(|p| i + 1 + p).unwrap_or(body.len());
        blocks.push(body.get(i..next).unwrap_or(&[]));
        i = next;
    }
    let data_h = blocks.first().and_then(|b| first(140, b)).filter(|h| *h > 0.0);
    // A group 280 before the description (3) is the class version. Title suppression
    // uses another 280 after it. Older writers sometimes omit the description.
    let properties = head.iter().position(|t| t.code == 3).map_or(head, |i| &head[i + 1..]);
    let mut st = TableStyle {
        name: name.to_string(),
        text_height: data_h.unwrap_or(def.text_height),
        margin: first(40, head).filter(|m| *m >= 0.0).unwrap_or(def.margin),
        title: properties.iter().find(|t| t.code == 280).map(Tag::i64).unwrap_or(0) == 0,
        header: head.iter().find(|t| t.code == 281).map(Tag::i64).unwrap_or(0) == 0,
        cell_styles: Vec::new(),
    };
    let margin_v = first(41, head).filter(|m| *m >= 0.0);
    let kinds = if title_first(tags).unwrap_or(!old_file) { CELL_TYPES } else { OLD_CELL_TYPES };
    for (kind, block) in kinds.iter().zip(&blocks) {
        let Some(base) = st.base_cell_style(kind) else { continue };
        let mut cs = base.clone();
        if let Some(v) = margin_v {
            cs.margin_v = v;
        }
        if let Some(n) = block.iter().find(|t| t.code == 7).map(Tag::str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            cs.text_style = n;
        }
        // Heights equal to the implied ones up to rounding keep the implied value.
        if let Some(h) = first(140, block).filter(|h| *h > 0.0 && (h - base.text_height).abs() > 1e-9 * base.text_height.max(1.0)) {
            cs.text_height = h;
        }
        if let Some(a) = block.iter().find(|t| t.code == 170).map(Tag::i64).and_then(|a| u8::try_from(a).ok()).filter(|a| (1..=9).contains(a)) {
            cs.align = a;
        }
        if let Some(c) = block.iter().find(|t| t.code == 62) {
            cs.text_color = aci(c.i64());
        }
        let filled = block.iter().find(|t| t.code == 283).is_some_and(|t| t.i64() != 0);
        cs.fill = if filled { Some(block.iter().find(|t| t.code == 63).map(|t| aci(t.i64())).unwrap_or(Color::Index(7))) } else { None };
        for (k, b) in cs.borders.as_array_mut().into_iter().enumerate() {
            let k = k as i32;
            if let Some(w) = block.iter().find(|t| t.code == 274 + k) {
                b.lineweight = Lineweight::from_dxf(i16::try_from(w.i64()).unwrap_or(-2));
            }
            if let Some(v) = block.iter().find(|t| t.code == 284 + k) {
                b.visible = v.i64() != 0;
            }
            if let Some(c) = block.iter().find(|t| t.code == 64 + k) {
                b.color = aci(c.i64());
            }
        }
        st.set_cell_style(cs);
    }
    // Our own complete cell styles replace what the groups could say.
    if let Some(p) = payload(tags, CELLSTYLES).and_then(|j| serde_json::from_str::<CellStylesPayload>(&j).ok()).filter(|p| p.v == 1) {
        st.cell_styles.clear();
        st.text_height = p.text_height.filter(|h| h.is_finite() && *h > 0.0).unwrap_or(st.text_height);
        for cs in p.styles.into_iter().take(MAX_CELL_STYLES) {
            if !cs.name.trim().is_empty() {
                st.set_cell_style(cs);
            }
        }
    }
    st
}

/// Whether a table itself suppresses its title and its header row (groups 280 and 281 after its
/// override flags, 93); `None`: as its table style says.
pub(crate) type RowsOff = (Option<bool>, Option<bool>);

/// The groups of an ACAD_TABLE from its override flags (93) to its first cell. The 280 before the
/// flags is the version of the record.
fn table_overrides(tags: &[Tag]) -> Vec<&Tag> {
    let own = tags.iter().skip_while(|t| t.code != 100 || t.str() != "AcDbTable").take_while(|t| t.code != 171);
    own.skip_while(|t| t.code != 93).collect()
}

/// The text heights an ACAD_TABLE itself gives its title, header and data rows (groups 140, one
/// for each that its override flags name); `None`: as its table style says. The flags are those of
/// the Open Design Specification for .dwg files 5.4.1, page 224, which calls these heights row
/// heights: 0x100000 title, 0x200000 header, 0x400000 data.
pub(crate) fn own_row_text_heights(tags: &[Tag]) -> [Option<f64>; 3] {
    let overrides = table_overrides(tags);
    let flags = overrides.first().map_or(0, |t| t.i64());
    let mut heights = overrides.iter().filter(|t| t.code == 140).map(|t| t.f64());
    [0x10_0000, 0x20_0000, 0x40_0000]
        .map(|bit| if flags & bit != 0 { heights.next() } else { None }.filter(|h| h.is_finite() && *h > 0.0 && *h < 1e9))
}

/// Give the cells without a text height of their own the one the table gives their row
/// ([`own_row_text_heights`]).
pub(crate) fn set_row_text_heights(t: &mut Table, [title, header, data]: [Option<f64>; 3]) {
    let of_row = |t: &Table, row: usize| match t.row_style(row) {
        CellStyle::TITLE => title,
        CellStyle::HEADER => header,
        CellStyle::DATA => data,
        _ => None,
    };
    for row in 0..t.cells.len() {
        let Some(height) = of_row(t, row) else { continue };
        for cell in t.cells.get_mut(row).into_iter().flatten() {
            cell.text_height.get_or_insert(height);
        }
    }
}

/// The groups of a table read from another program's file, with the text height of each cell in the
/// cell itself, for a DWG since 2010: it has none for whole kinds of rows ([`own_row_text_heights`]).
/// They replace the cells' own, which can be unusable (0).
pub(crate) fn with_cell_text_heights(groups: &[RawTag], t: &Table) -> Vec<RawTag> {
    let mut cells = (0..t.row_heights.len()).flat_map(|r| (0..t.col_widths.len()).map(move |c| t.cells.get(r)?.get(c)?.text_height));
    let mut out = Vec::with_capacity(groups.len());
    let (mut height, mut in_value) = (None, false);
    for g in groups {
        match g.code {
            // A cell starts at its 171; in its value (301 … 304) a 140 is a number.
            171 => (height, in_value) = (cells.next().flatten(), false),
            301 => in_value = true,
            304 => in_value = false,
            140 if height.is_some() && !in_value => continue,
            _ => {}
        }
        out.push(g.clone());
        if let (171, Some(height)) = (g.code, height) {
            out.push(RawTag { code: 140, value: craft_dxf::format_real(height) });
        }
    }
    out
}

/// [`RowsOff`] of an ACAD_TABLE's groups.
pub(crate) fn rows_off(tags: &[Tag]) -> RowsOff {
    let overrides = table_overrides(tags);
    let flag = |code: i32| overrides.iter().find(|t| t.code == code).map(|t| t.i64() != 0);
    (flag(280), flag(281))
}

/// The cell style number of each row of a TABLECONTENT object: 1 title, 2 header, 3 data, others
/// are cell styles of the user or none.
pub(crate) fn content_row_styles(tags: &[Tag]) -> Vec<i64> {
    let mut out = Vec::new();
    let mut in_row = false;
    for t in tags {
        match t.code {
            1 => in_row = t.str() == "TABLEROW_BEGIN",
            90 if std::mem::take(&mut in_row) => out.push(t.i64()),
            // The number comes right after the mark; a name or a text that reads the same has none.
            _ => in_row = false,
        }
    }
    out
}

/// Give a table of another program its title and header rows: from the cell style number of each
/// row (`rows`, see [`content_row_styles`]) when the file has them, else the first row and the next
/// one unless they are `suppressed`.
pub(crate) fn set_row_kinds(t: &mut Table, rows: &[i64], suppressed: (bool, bool)) {
    // A file that gives no row a cell style says nothing about them.
    let known = rows.len() == t.row_heights.len() && rows.iter().any(|n| (1..=3).contains(n) || *n > 100);
    let rows = if known { rows } else { &[] };
    let kind = |row: usize| match rows.get(row) {
        Some(1) => Some(CellStyle::TITLE),
        Some(2) => Some(CellStyle::HEADER),
        Some(3) => Some(CellStyle::DATA),
        _ => None,
    };
    if let Some(first) = kind(0) {
        t.title = first == CellStyle::TITLE;
    }
    t.header = match kind(usize::from(t.title)) {
        Some(k) => k == CellStyle::HEADER,
        // A cell style of the user, or no second row.
        None if known => false,
        // The reader takes a first row merged across the table for a title. Where that and the
        // flags disagree, the header row is not known.
        None => !suppressed.1 && t.title != suppressed.0,
    };
    let own: Vec<String> = (0..t.row_heights.len())
        .map(|r| kind(r).filter(|k| *k != cadcraft_doc::positional_cell_style(r, t.title, t.header)).unwrap_or_default().to_string())
        .collect();
    if let Some(last) = own.iter().rposition(|s| !s.is_empty()) {
        t.row_styles = own[..=last].to_vec();
    }
}

/// The groups of one documented cell type of a TABLESTYLE, in file order.
pub(crate) fn cell_type_tags(cs: &CellStyle, text_style: &str) -> Vec<Tag> {
    let mut out = vec![
        Tag::s(7, text_style),
        Tag::f(140, cs.text_height),
        Tag::i(170, i64::from(cs.align.clamp(1, 9))),
        Tag::i(62, i64::from(cs.text_color.to_aci())),
        Tag::i(63, i64::from(cs.fill.unwrap_or(Color::Index(7)).to_aci())),
        Tag::i(283, i64::from(cs.fill.is_some())),
    ];
    let b: [CellBorder; 6] = cs.borders.as_array();
    out.extend(b.iter().enumerate().map(|(k, x)| Tag::i(274 + k as i32, i64::from(x.lineweight.to_dxf()))));
    out.extend(b.iter().enumerate().map(|(k, x)| Tag::i(284 + k as i32, i64::from(x.visible))));
    out.extend(b.iter().enumerate().map(|(k, x)| Tag::i(64 + k as i32, i64::from(x.color.to_aci()))));
    out
}

/// Row styles and per-cell styles and formulas of a table.
#[derive(Default, Serialize, Deserialize)]
struct TableExtra {
    v: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rows: Vec<String>,
    /// (row, col, cell style, formula).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cells: Vec<(usize, usize, String, Option<String>)>,
    /// Table breaking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    breaks: Option<TableBreak>,
    /// The data link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link: Option<DataLink>,
}

/// The xdata strings of a table's extra data (marker first), or nothing for a plain table.
pub(crate) fn table_xdata(t: &Table) -> Vec<String> {
    let mut x = TableExtra { v: 1, rows: t.row_styles.clone(), cells: Vec::new(), breaks: t.breaks.clone(), link: t.data_link.clone() };
    for (r, row) in t.cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if !cell.style.is_empty() || cell.formula.is_some() {
                x.cells.push((r, c, cell.style.clone(), cell.formula.clone()));
            }
        }
    }
    if x.rows.is_empty() && x.cells.is_empty() && x.breaks.is_none() && x.link.is_none() {
        return Vec::new();
    }
    let Ok(json) = serde_json::to_string(&x) else { return Vec::new() };
    std::iter::once(TABLEX.to_string()).chain(json_strings(&json)).collect()
}

/// A table's JSON in `1000` strings ([`xdata_chunks`]), its carets escaped so none is read as a
/// control character's.
fn json_strings(json: &str) -> Vec<String> {
    xdata_chunks(&json.replace('^', CARET))
}

/// The text style a cell style of a DWG names, as the DXF it is read through spells the style's own
/// name: with a space after each caret.
pub(crate) fn text_style_of_bridge(name: &str) -> String {
    name.replace("^ ", "^").replace('^', "^ ")
}

/// Tells, given the tags of a file in order, which are the strings with CADCraft's JSON of the tables
/// and table styles. A table's style comes before it and is not one: the style itself has that name.
pub(crate) fn is_table_json() -> impl FnMut(&Tag) -> bool {
    let (mut table, mut ours, mut json) = (false, false, false);
    move |t| {
        match t.code {
            0 => (table, ours, json) = (matches!(t.str_ref().unwrap_or_default().trim(), "ACAD_TABLE" | "TABLESTYLE"), false, false),
            1001 => (ours, json) = (table && t.str_ref().unwrap_or_default().trim().eq_ignore_ascii_case(APP), false),
            // No name has a quote.
            1000 if ours => json |= t.str_ref().unwrap_or_default().starts_with("{\""),
            _ => {}
        }
        json && t.code == 1000
    }
}

/// Write the tables' JSON for the bridge to a DWG of `version`: its carets and backslashes as
/// [`short_escapes`] has them, and in as few strings as the DWG allows.
pub(crate) fn table_json_to_bridge(tags: &mut Vec<Tag>, version: Version) {
    // Most drawings have no table JSON: leave their groups in place instead of moving them all.
    if !tags.iter().any(is_table_json()) {
        return;
    }
    let mut is_json = is_table_json();
    let mut out = Vec::with_capacity(tags.len());
    let mut json = String::new();
    for t in tags.drain(..) {
        if is_json(&t) {
            json.push_str(&t.str());
            continue;
        }
        if !json.is_empty() {
            out.extend(bridge_strings(&std::mem::take(&mut json), version));
        }
        out.push(t);
    }
    out.extend(bridge_strings(&json, version));
    *tags = out;
}

/// `json` with its escapes of carets and backslashes as short as a DWG can keep them: a caret as a
/// DXF's `^ `, one character of the DWG where `\u005e` takes six (a formula has one for each
/// power), and a backslash as JSON's `\\`, two where `\u005c` takes six (a Windows path has many).
/// The escape stays where the short form would be read as something else: a caret before a space,
/// as acadrust writes both of `^` and `^ ` back as `^ `, and a backslash before `U+` or `M+`, as
/// `\\U+00E9` holds the DWG's escape of a character.
fn short_escapes(json: &str) -> String {
    // serde_json writes control characters as escapes, so the JSON holds none to mistake for these.
    let carets = json.replace("\\u005e ", "\0").replace(CARET, "^").replace('\0', "\\u005e ");
    // After the carets: `\\` before `u005e` as typed would look like a caret's escape.
    let kept = carets.replace("\\u005cU+", "\u{1}U+").replace("\\u005cM+", "\u{1}M+");
    kept.replace(BACKSLASH, "\\\\").replace('\u{1}', BACKSLASH)
}

/// JSON text in `1000` strings of at most 250 units of a DWG of `version`: characters since 2007,
/// before it bytes, of which a character outside the code page takes seven.
fn bridge_strings(json: &str, version: Version) -> Vec<Tag> {
    let (mut out, mut cur, mut size) = (Vec::new(), String::new(), 0);
    for c in short_escapes(json).chars() {
        let n = if c.is_ascii() || version >= Version::R2007 { c.len_utf16() } else { 7 * c.len_utf16() };
        if size + n > 250 {
            out.push(Tag::s(1000, std::mem::take(&mut cur)));
            size = 0;
        }
        cur.push(c);
        if c == '^' {
            cur.push(' ');
        }
        size += n;
    }
    if !cur.is_empty() {
        out.push(Tag::s(1000, cur));
    }
    out
}

/// Undo the carets of [`table_json_to_bridge`] in the DXF a DWG is read through.
pub(crate) fn table_json_from_bridge(tags: &mut [Tag]) {
    let mut is_json = is_table_json();
    for t in tags {
        if is_json(t) && t.str().contains("^ ") {
            *t = Tag::s(1000, t.str().replace("^ ", "^"));
        }
    }
}

/// A caret in our JSON.
const CARET: &str = "\\u005e";
/// A backslash in our JSON, as [`xdata_chunks`] writes it.
const BACKSLASH: &str = "\\u005c";

/// Most bytes of one application's extended data on one object of a DWG: its size is a signed 16-bit
/// number, and acadrust leaves out the whole of a larger one.
pub(crate) const DWG_MAX_XDATA: usize = 32_767;

/// Whether a table's xdata may take more than [`DWG_MAX_XDATA`] bytes in some DWG version. A byte of
/// UTF-8 takes at most four there: two in UTF-16, and a character's escapes seven or fourteen.
pub(crate) fn may_exceed_dwg(t: &Table) -> bool {
    (table_xdata(t).iter().map(|s| s.len() + 1).sum::<usize>() + t.style.len() + 16) * 4 > DWG_MAX_XDATA
}

/// The code page to measure a DWG before 2007 in for the bridge's `code_page`: acadrust takes the
/// names it doesn't know, such as `GBK`, for Windows-1252. It writes Johab, which `craft_dxf` only
/// reads; its characters are those of `ANSI_949`, with as many bytes each.
pub(crate) fn dwg_code_page(code_page: &str) -> &str {
    let name = code_page.to_ascii_lowercase();
    if name == "johab" {
        return "ANSI_949";
    }
    let known = match name.strip_prefix("ansi_").or_else(|| name.strip_prefix("dos")) {
        Some(number) => number.bytes().all(|b| b.is_ascii_digit()),
        None => matches!(name.as_str(), "gb2312" | "big5" | "korean" | "mac-roman") || name.starts_with("iso8859-") || name.starts_with("iso_8859-"),
    };
    if known { code_page } else { "ANSI_1252" }
}

/// The handles of the tables among the bridge's `tags` whose CADCraft xdata takes more than
/// [`DWG_MAX_XDATA`] bytes in a DWG of `version`, which before 2007 stores it in `code_page`.
pub(crate) fn tables_exceeding_dwg(tags: &[Tag], version: Version, code_page: &str) -> Vec<String> {
    let code_page = dwg_code_page(code_page);
    let encoded = |s: &str| craft_dxf::write_ascii_in_page(&[Tag::s(1000, s)], code_page).len();
    let empty = encoded("");
    let size = |t: &Tag| match t.code {
        // The bridge's `^ ` is one character of the DWG.
        1000 if version >= Version::R2007 => 3 + 2 * t.str().replace("^ ", "^").encode_utf16().count(),
        1000 => 4 + encoded(&t.str().replace("^ ", "^")) - empty,
        1040 => 9,
        _ => 3,
    };
    tags.chunk_by(|_, next| next.code != 0)
        .filter(|r| r.first().is_some_and(|t| t.code == 0 && t.str() == "ACAD_TABLE"))
        .filter(|r| xdata(r, APP).iter().map(size).sum::<usize>() > DWG_MAX_XDATA)
        .filter_map(|r| r.iter().find(|t| t.code == 5).map(|t| t.str().to_string()))
        .collect()
}

/// Apply a table's extra data from its xdata.
pub(crate) fn read_table_xdata(tags: &[Tag], t: &mut Table) {
    let Some(x) = payload(tags, TABLEX).and_then(|j| serde_json::from_str::<TableExtra>(&j).ok()).filter(|x| x.v == 1) else { return };
    let rows = t.cells.len();
    t.row_styles = x.rows.into_iter().take(rows).map(|s| s.chars().take(255).collect()).collect();
    for (r, c, style, formula) in x.cells {
        if let Some(cell) = t.cells.get_mut(r).and_then(|row| row.get_mut(c)) {
            cell.style = style.chars().take(255).collect();
            cell.formula = formula.filter(|f| f.chars().count() <= 1024);
        }
    }
    t.breaks = x.breaks.map(|mut b| {
        b.heights.truncate(MAX_TABLE_PARTS);
        b.offsets.truncate(MAX_TABLE_PARTS);
        b
    });
    t.data_link = x.link.filter(|l| !l.path.trim().is_empty() && l.path.len() <= 4096);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_legacy_cell_styles_still_identify_the_row_order() {
        let mut tags = vec![
            Tag::s(7, "Standard"),
            Tag::f(140, 2.5),
            Tag::s(7, "Standard"),
            Tag::f(140, 3.0),
            Tag::s(7, "Standard"),
            Tag::f(140, 5.0),
            Tag::s(1001, APP),
            Tag::s(1000, CELLSTYLES),
        ];
        tags.extend(std::iter::repeat_n(Tag::s(1000, "x".repeat(250)), MAX_PAYLOAD / 250 + 1));
        // Even when the file's handle record is gone, the style has its own marker.
        let style = read_table_style("Parts", &tags, false);
        assert_eq!(style.cell_style(CellStyle::TITLE).text_height, 5.0);
        assert_eq!(style.cell_style(CellStyle::HEADER).text_height, 3.0);
    }

    #[test]
    fn chunks_respect_byte_limit_and_characters() {
        let s = "é".repeat(300);
        let c = xdata_chunks(&s);
        assert!(c.iter().all(|x| x.len() <= 250));
        assert_eq!(c.concat(), s);
    }

    /// The limit on the payload counts a caret and a backslash as typed, not as their escapes, so
    /// what fitted before they were escaped still does (review of #5162).
    #[test]
    fn escapes_do_not_count_against_the_payload_limit() {
        // Over 9 MiB as escaped, under 2 MiB as typed.
        let name = format!("S{}", "^".repeat(199));
        let t = Table { row_styles: vec![name; 8000], cells: vec![Vec::new(); 8000], ..Table::default() };
        let mut tags = vec![Tag::s(1001, APP)];
        tags.extend(table_xdata(&t).into_iter().map(|s| Tag::s(1000, s)));
        let mut back = Table { cells: t.cells.clone(), ..Table::default() };
        read_table_xdata(&tags, &mut back);
        assert!(back.row_styles == t.row_styles, "{} row styles read", back.row_styles.len());
        // `\u005e` and `\u005c` as typed, the way a DWG holds them, are no escapes: all of them counts.
        let typed = r"\\u005e\\u005c".repeat(MAX_PAYLOAD / 14 + 1);
        let tags = [Tag::s(1001, APP), Tag::s(1000, TABLEX), Tag::s(1000, typed)];
        assert!(payload(&tags, TABLEX).is_none());
    }

    #[test]
    fn cell_text_heights_leave_the_numbers_in_cell_values() {
        let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
        let cell_with_number = |own: Option<&str>| {
            let mut g = vec![tag(171, "1")];
            g.extend(own.map(|h| tag(140, h)));
            g.extend([tag(301, "CELL_VALUE"), tag(140, "12.5"), tag(304, "ACVALUE_END")]);
            g
        };
        // A cell with a height of 0 in its groups and one with none.
        let groups: Vec<RawTag> = [cell_with_number(Some("0")), cell_with_number(None)].concat();
        let cell = |text_height| cadcraft_doc::TableCell { text_height, ..Default::default() };
        let t = Table { row_heights: vec![0.4], col_widths: vec![2.0; 2], cells: vec![vec![cell(Some(0.3)), cell(None)]], ..Table::default() };
        let expected: Vec<RawTag> =
            [vec![tag(171, "1"), tag(140, &craft_dxf::format_real(0.3))], cell_with_number(None).split_off(1), cell_with_number(None)].concat();
        assert_eq!(with_cell_text_heights(&groups, &t), expected);
    }
}
