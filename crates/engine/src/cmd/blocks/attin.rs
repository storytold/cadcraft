//! ATTIN: attribute values read back from a tab-separated file that ATTOUT wrote (and a
//! spreadsheet may have edited), matched to block references by handle, in one undo step.
//!
//! The file is ATTOUT's format: a header row, then one row per reference; fields are separated by
//! tabs, a field holding a tab, a quote or a line break is quoted with its quotes doubled, and rows
//! end with a line break. The header's `Handle` column names the reference; `Name`, `Layer`,
//! `Position X`, `Position Y`, `Rotation` and `Count` (spelled as ATTOUT writes them) are not
//! attributes; every other column is an attribute tag (any case).

use std::collections::HashSet;

use cadcraft_doc::{EntityKind, Handle};
use serde_json::{Value, json};

use crate::cmd::{CommandSpec, bad, str_param};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// Largest file read (bytes).
const MAX_BYTES: usize = 8 << 20;
/// Most rows (the header included) and columns, and most fields in all.
const MAX_ROWS: usize = 100_000;
const MAX_COLS: usize = 256;
const MAX_FIELDS: usize = 1_000_000;
/// Longest attribute value (bytes), as ATTEDIT allows.
const MAX_VALUE: usize = 65_536;
/// Handles listed per kind of problem at the command line.
const SHOWN: usize = 10;

/// Columns ATTOUT writes that are not attribute tags.
const NOT_TAGS: &[&str] = &["Count", "Name", "Handle", "Layer", "Position X", "Position Y", "Rotation"];

const PARAMS: &str = "{file: path of a tab-separated file as ATTOUT writes it (UTF-8, or UTF-16 with its byte order mark) | text: its contents} → {changed (attributes), references (changed), notFound?: [handle], notBlockReferences?: [handle], unknownTags?: [{reference, tags}], locked?: [handle], constantTags?: [{reference, tags}], lineBreakTags?: [{reference, tags}] (left unchanged: a single-line attribute does not take a line break)}";

pub(super) fn attin_spec() -> CommandSpec {
    CommandSpec::new("attin", "Import Attribute Values...", run).params(PARAMS).interactive(|_| Ok(Box::new(AttinM)))
}

/// Where a row stands in the file, for messages: its number as a spreadsheet counts it (every row,
/// blank ones too) and the line it starts on, which is further down once a value above it holds a
/// line break.
#[derive(Clone, Copy)]
struct Place {
    row: usize,
    line: usize,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "row {}", self.row)?;
        if self.line != self.row {
            write!(f, " (line {} of the file)", self.line)?;
        }
        Ok(())
    }
}

/// One row of the file and where it stands.
struct Row {
    fields: Vec<String>,
    at: Place,
}

/// Line breaks in a value: CR, LF or CRLF, as the reader ends rows.
fn line_breaks(value: &str) -> usize {
    let b = value.as_bytes();
    b.iter().enumerate().filter(|&(i, &c)| c == b'\n' || (c == b'\r' && b.get(i + 1) != Some(&b'\n'))).count()
}

/// [`rows_of`] with its refusal as the command's error.
fn parse(text: &str) -> Result<Vec<Row>> {
    rows_of(text).map_err(|why| bad("attin", why))
}

/// Why ATTIN refuses `text` as a file's contents whatever the drawing holds, or `None` when it
/// reads it: the size, the rows ([`rows_of`]) and the header ([`columns`]). ATTOUT asks this of
/// what it wrote, so the two cannot disagree about a limit or a header.
pub(super) fn refusal(text: &str) -> Option<String> {
    if text.len() > MAX_BYTES {
        return Some(format!("the file is larger than {} MB", MAX_BYTES >> 20));
    }
    match rows_of(text) {
        Err(why) => Some(why),
        Ok(rows) => match rows.first() {
            None => Some(EMPTY.to_string()),
            Some(header) => columns(&header.fields).err(),
        },
    }
}

const EMPTY: &str = "the file is empty";

/// The header's `Handle` column and its attribute columns as `(column, tag)`, or why ATTIN
/// refuses the header.
fn columns(header: &[String]) -> std::result::Result<(usize, Vec<(usize, &str)>), String> {
    let handle_col = header
        .iter()
        .position(|h| h == "Handle")
        .ok_or_else(|| "the header has no Handle column: export with ATTOUT (one row per block reference)".to_string())?;
    let mut tags: Vec<(usize, &str)> = Vec::new();
    for (i, h) in header.iter().enumerate().filter(|(_, h)| !NOT_TAGS.contains(&h.as_str())) {
        if h.trim().is_empty() {
            return Err(format!("column {} has no tag in the header", i + 1));
        }
        if tags.iter().any(|(_, t)| t.eq_ignore_ascii_case(h)) {
            return Err(format!("the tag {h} heads more than one column"));
        }
        tags.push((i, h.as_str()));
    }
    Ok((handle_col, tags))
}

/// The rows of tab-separated `text` (read by the shared delimited-text reader), quoted fields
/// unquoted and blank lines left out. Refuses quotes that are not ATTOUT's ([`quotes_as_written`]):
/// the reader takes a stray quote as text and lets an open field run to the end of the file.
/// Refuses anything past the limits.
fn rows_of(text: &str) -> std::result::Result<Vec<Row>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !quotes_as_written(text) {
        return Err(
            "a quote is not closed, or stands in a value that is not quoted (a value with a quote in it must be quoted, with its quotes doubled)"
                .to_string(),
        );
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut fields = 0usize;
    let mut at = Place { row: 1, line: 1 };
    let mut err = None;
    craft_csv::parse_records(text, '\t', '"', MAX_COLS + 1, |row| {
        fields = fields.saturating_add(row.len());
        err = if row.len() > MAX_COLS || fields > MAX_FIELDS {
            Some(format!("{at}: more than {MAX_COLS} columns or {MAX_FIELDS} fields in all"))
        } else if row.iter().any(|f| f.len() > MAX_VALUE) {
            Some(format!("{at}: a value is longer than {MAX_VALUE} bytes"))
        } else if rows.len() >= MAX_ROWS {
            Some(format!("more than {MAX_ROWS} rows"))
        } else {
            None
        };
        let next = Place { row: at.row + 1, line: at.line + 1 + row.iter().map(|f| line_breaks(f)).sum::<usize>() };
        if err.is_none() && !(row.len() == 1 && row.first().is_some_and(String::is_empty)) {
            rows.push(Row { fields: row, at });
        }
        at = next;
        err.is_none()
    });
    match err {
        Some(e) => Err(e),
        None => Ok(rows),
    }
}

/// Whether every quote in `text` is one ATTOUT writes: a field with a quote in it starts with a
/// quote, doubles the quotes of its value, and ends with a quote right before the next tab, line
/// break or the end of the text.
fn quotes_as_written(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    let mut field_start = true;
    while let Some(c) = chars.next() {
        match c {
            '"' if field_start => {
                loop {
                    match chars.next() {
                        None => return false,
                        Some('"') if chars.peek() == Some(&'"') => {
                            chars.next();
                        }
                        Some('"') => break,
                        Some(_) => {}
                    }
                }
                if !matches!(chars.peek(), None | Some('\t' | '\r' | '\n')) {
                    return false;
                }
                field_start = false;
            }
            '"' => return false,
            '\t' | '\r' | '\n' => field_start = true,
            _ => field_start = false,
        }
    }
    true
}

/// The file's text: `text` as given, or the file at `file` (held to the automation roots, at most
/// [`MAX_BYTES`], UTF-8 or UTF-16 with its byte order mark).
fn source(p: &Value) -> Result<String> {
    if let Some(text) = str_param(p, "text") {
        if text.len() > MAX_BYTES {
            return Err(bad("attin", format!("`text` is larger than {} MB", MAX_BYTES >> 20)));
        }
        return Ok(text.to_string());
    }
    let path = str_param(p, "file").filter(|f| !f.trim().is_empty()).ok_or_else(|| bad("attin", "`file` or `text` is required"))?;
    read_file(path)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file(path: &str) -> Result<String> {
    crate::file_access::check_read(path).map_err(|e| bad("attin", e))?;
    let bytes = crate::capped_read::read_capped(std::path::Path::new(path), MAX_BYTES).map_err(|e| bad("attin", format!("{path}: {e}")))?;
    decode(&bytes).map_err(|why| bad("attin", format!("{path}: {why}")))
}

/// The text of a file's bytes: UTF-16 when they start with its byte order mark (what a spreadsheet
/// saves as "Unicode text"), UTF-8 otherwise. Nothing is guessed and nothing is replaced: bytes
/// that are not valid text in that encoding are an error, so no value is written back damaged.
#[cfg(not(target_arch = "wasm32"))]
fn decode(bytes: &[u8]) -> std::result::Result<String, &'static str> {
    let (rest, unit): (&[u8], fn([u8; 2]) -> u16) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => (rest, u16::from_be_bytes),
        _ => return craft_csv::decode_utf8(bytes).map_err(|_| "not UTF-8 text, nor UTF-16 with a byte order mark"),
    };
    let (units, odd) = rest.as_chunks::<2>();
    if !odd.is_empty() {
        return Err("not UTF-16 text: it ends in half a character");
    }
    char::decode_utf16(units.iter().map(|&u| unit(u))).collect::<std::result::Result<String, _>>().map_err(|_| "not UTF-16 text")
}

#[cfg(target_arch = "wasm32")]
fn read_file(_path: &str) -> Result<String> {
    Err(bad("attin", "paths are not available on the web; pass the file's contents as `text`"))
}

/// What one row changes: the reference and, per attribute index, the new value.
struct Change {
    handle: Handle,
    values: Vec<(usize, String)>,
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let rows = parse(&source(p)?)?;
    let Some((header, rows)) = rows.split_first() else { return Err(bad("attin", EMPTY)) };
    let header = &header.fields;
    let (handle_col, tags) = columns(header).map_err(|why| bad("attin", why))?;
    let mut seen: HashSet<Handle> = HashSet::new();
    let (mut not_found, mut not_refs, mut locked) = (Vec::new(), Vec::new(), Vec::new());
    let (mut unknown, mut constant, mut broken) = (Vec::new(), Vec::new(), Vec::new());
    let mut changes: Vec<Change> = Vec::new();
    let d = s.doc()?;
    for Row { fields: row, at } in rows {
        if row.len() != header.len() {
            return Err(bad("attin", format!("{at} has {} fields; the header has {}", row.len(), header.len())));
        }
        let text = row.get(handle_col).map_or("", String::as_str);
        if let Some(h) = Handle::parse_hex(text)
            && !seen.insert(h)
        {
            return Err(bad("attin", format!("{at}: handle {text} is in more than one row")));
        }
        let Some((h, e)) = Handle::parse_hex(text).and_then(|h| Some((h, d.entity(h)?))) else {
            not_found.push(text.to_string());
            continue;
        };
        let EntityKind::Insert(ins) = &e.kind else {
            not_refs.push(h.hex());
            continue;
        };
        let defs = d.block(&ins.block);
        let (mut values, mut lacks, mut fixed, mut lines) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (col, tag) in &tags {
            let value = row.get(*col).map_or("", String::as_str);
            // The attribute ATTOUT shows for the tag: the reference's first with it.
            match ins.attribs.iter().enumerate().find(|(_, a)| a.tag.eq_ignore_ascii_case(tag)) {
                Some((_, a)) if a.text.value == value => {}
                Some((_, a)) if a.constant => fixed.push(a.tag.clone()),
                // A drawing file has no line break in a single-line attribute: saving would make it a space.
                Some((_, a)) if !super::attedit::keeps_lines(a) && value.contains(['\n', '\r']) => lines.push(a.tag.clone()),
                Some((k, _)) => values.push((k, value.to_string())),
                None => {
                    let def = defs.and_then(|b| {
                        b.entities.iter().find_map(|e| match &e.kind {
                            EntityKind::AttDef(a) if a.constant && a.tag.eq_ignore_ascii_case(tag) => Some(a.text.value.as_str()),
                            _ => None,
                        })
                    });
                    match def {
                        Some(v) if v != value => fixed.push(tag.to_ascii_uppercase()),
                        Some(_) => {}
                        // ATTOUT leaves the cell empty for a tag the reference doesn't have.
                        None if !value.is_empty() => lacks.push(tag.to_string()),
                        None => {}
                    }
                }
            }
        }
        // Not `handle`: that key marks what a command returns to act on next (`{last}` in `cadcraft-cli run`).
        if !lacks.is_empty() {
            unknown.push(json!({"reference": h.hex(), "tags": lacks}));
        }
        if !fixed.is_empty() {
            constant.push(json!({"reference": h.hex(), "tags": fixed}));
        }
        if !lines.is_empty() {
            broken.push(json!({"reference": h.hex(), "tags": lines}));
        }
        if values.is_empty() {
            continue;
        }
        if crate::cmd::curves::is_locked(s, h) {
            locked.push(h.hex());
            continue;
        }
        changes.push(Change { handle: h, values });
    }
    let mut changed = 0usize;
    for c in &changes {
        s.doc_mut()?.modify_entity(c.handle, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                for (k, v) in &c.values {
                    if let Some(a) = ins.attribs.get_mut(*k) {
                        super::attedit::set_value(&mut a.text, v.clone());
                        changed += 1;
                    }
                }
            }
        })?;
    }
    let mut out = json!({"changed": changed, "references": changes.len()});
    for (key, list) in [("notFound", not_found), ("notBlockReferences", not_refs), ("locked", locked)] {
        if !list.is_empty() {
            out[key] = json!(list);
        }
    }
    for (key, list) in [("unknownTags", unknown), ("constantTags", constant), ("lineBreakTags", broken)] {
        if !list.is_empty() {
            out[key] = json!(list);
        }
    }
    Ok(out)
}

/// Handles for the command line, the first [`SHOWN`] of them, each with the tags it is listed
/// for (`{handle, tags}` or `{reference, tags}`): "1A (PART, QTY)".
pub(super) fn listed(list: &[Value], between: &str) -> String {
    let entry = |v: &Value| match (v["handle"].as_str().or(v["reference"].as_str()), v["tags"].as_array()) {
        (Some(h), Some(tags)) => format!("{h} ({})", tags.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
        _ => v.as_str().unwrap_or("").to_string(),
    };
    let more = if list.len() > SHOWN { format!(" (and {} more)", list.len() - SHOWN) } else { String::new() };
    format!("{}{more}", list.iter().take(SHOWN).map(entry).collect::<Vec<_>>().join(between))
}

/// The report at the command line: what changed, then each kind of row left alone.
fn echo_report(s: &mut Session, r: &Value) {
    let n = |k: &str| r[k].as_u64().unwrap_or(0);
    s.echo(format!("{} attribute values changed in {} block references.", n("changed"), n("references")));
    for (key, what) in [
        ("notFound", "Handles not found"),
        ("notBlockReferences", "Not block references"),
        ("locked", "On locked layers, left unchanged"),
        ("unknownTags", "Values for tags the reference does not have, ignored"),
        ("constantTags", "Constant attributes, left unchanged"),
        ("lineBreakTags", "Values with a line break for single-line attributes, left unchanged"),
    ] {
        let Some(hs) = r[key].as_array().filter(|a| !a.is_empty()) else { continue };
        let between = if key.ends_with("Tags") { "; " } else { ", " };
        s.echo(format!("{what}: {}", listed(hs, between)));
    }
}

/// ATTIN at the command line: asks for the file, then reports.
struct AttinM;

impl AttinM {
    /// The default file name: the drawing's, with a .txt extension.
    fn default_file(s: &Session) -> String {
        let Ok(st) = s.state() else { return "attributes.txt".into() };
        let base = st.path.clone().unwrap_or_else(|| st.title.clone());
        std::path::Path::new(&base).with_extension("txt").to_string_lossy().into_owned()
    }
}

impl Interactive for AttinM {
    fn name(&self) -> &'static str {
        "ATTIN"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        Prompt::new("Enter file name to import", Accept::TEXT).quoted_name().default(Self::default_file(s))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let file = match &i {
            Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
            Input::Text(_) | Input::Enter => Self::default_file(s),
            _ => return Ok(Step::Continue),
        };
        let r = run(s, &json!({ "file": file }))?;
        echo_report(s, &r);
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_keep_tabs_quotes_and_line_breaks() {
        let rows = parse("A\tB\r\n\"x\ty\"\t\"say \"\"hi\"\"\r\nnext\"\r\n").unwrap_or_default();
        let rows: Vec<Vec<String>> = rows.into_iter().map(|r| r.fields).collect();
        assert_eq!(rows, vec![vec!["A".to_string(), "B".into()], vec!["x\ty".into(), "say \"hi\"\r\nnext".into()]]);
        assert!(parse("A\t\"open").is_err());
        assert!(parse("6\" pipe\tx").is_err());
        // An even number of quotes is not enough: a stray one and an open field make two.
        assert!(parse("A\tB\r\n6\" pipe\t\"open").is_err());
        assert!(parse("A\tB\r\n\"x\"y\tz\r\n").is_err(), "text after a closing quote");
    }
}
