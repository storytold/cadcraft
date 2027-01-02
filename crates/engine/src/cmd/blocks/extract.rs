//! DATAEXTRACTION / EATTEXT: block references and their attribute values as rows — counted by
//! block name and values, or one row per reference with its handle, layer, position and
//! rotation — returned, written to a CSV file and/or inserted as a table. Tags match in any case.

use std::collections::{BTreeMap, HashMap};

use cadcraft_doc::{Drawing, EntityKind, Handle, Insert};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::cmd::curves::KW;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::qselect::wildcard;
use crate::cmd::table::{fit_all_rows, fit_columns, make_table};
use crate::cmd::{CommandSpec, bad, bool_or, point_param, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Table size limits (the TABLE command's).
const MAX_TABLE_ROWS: usize = 2000;
const MAX_TABLE_COLS: usize = 200;
/// Attribute columns kept at most.
const MAX_TAGS: usize = 190;
/// Memory the attribute values of one extraction may hold across all its references (each row owns
/// a copy of its values, constants included): their tag and value text plus [`VALUE_SLOT`] per value.
/// Far above any real schedule; an error, never a silent cut.
const MAX_VALUE_BYTES: usize = 1 << 30;
/// What one copied value costs beyond its text: the `(tag, value)` pair of strings that holds it.
const VALUE_SLOT: usize = std::mem::size_of::<(String, String)>();

/// Add `add` bytes to `used`; an error past `limit`.
fn charge(used: &mut usize, add: usize, limit: usize) -> Result<()> {
    *used = used.saturating_add(add);
    if *used > limit {
        return Err(bad(
            "dataextraction",
            format!("the attribute text of the block references passes {} MiB; narrow `blocks`, `tags` or `handles`", limit >> 20),
        ));
    }
    Ok(())
}

const PARAMS: &str = "{blocks?: \"A*,B\" (block names, wildcards, default *), tags?: attribute tags to include (wildcards, default *), handles? (default: the block references in model space and every layout), combine?: bool (default true: identical rows once, with a Count column; false: one row per reference with handle, layer, position and rotation), file?: path (.csv; .txt is tab-separated), at?: [x,y] (insert a table there), title?: table title} → {columns, rows, file?, table?}";

pub(super) fn dataextraction_spec() -> CommandSpec {
    CommandSpec::new("dataextraction", "Data Extraction...", run)
        .menu(&["Tools", "Data Extraction..."])
        .alias(&["dx"])
        .params(PARAMS)
        .interactive(|_| Ok(Box::new(ExtractM::default())))
}

/// ATTOUT: block references' attribute values to a tab-separated file, one row per reference, for
/// editing elsewhere and reading back with ATTIN.
pub(super) fn attout_spec() -> CommandSpec {
    CommandSpec::new("attout", "Export Attribute Values...", run_attout)
        .params("{file: path (always tab-separated), blocks?: \"A*,B\" (block names, wildcards, default *), tags?: attribute tags to include (wildcards, default *), handles? (default: the block references in model space and every layout)} → {columns, rows, file, attinRefuses?: why ATTIN will not read the file back (it is written all the same)}")
        .interactive(|_| Ok(Box::new(ExtractM { attout: true, ..ExtractM::default() })))
}

/// EATTEXT: the older name of the same command.
pub(super) fn eattext_spec() -> CommandSpec {
    CommandSpec::new("eattext", "Data Extraction...", run).params(PARAMS).interactive(|_| Ok(Box::new(ExtractM::default())))
}

/// A cell: a count, a number or text.
#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Count(u64),
    Num(f64),
    Text(String),
}

impl Cell {
    fn json(&self) -> Value {
        match self {
            Cell::Count(n) => json!(n),
            Cell::Num(v) => json!(v),
            Cell::Text(t) => json!(t),
        }
    }
    fn text(&self) -> String {
        match self {
            Cell::Count(n) => n.to_string(),
            Cell::Num(v) => {
                let t = format!("{v:.4}");
                let t = if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t };
                if t == "-0" { "0".into() } else { t }
            }
            Cell::Text(t) => t.clone(),
        }
    }
}

/// What to extract.
#[derive(Clone, Debug)]
struct Options {
    blocks: String,
    tags: String,
    combine: bool,
    /// Write the file tab-separated whatever its extension (ATTOUT).
    tab: bool,
}

/// One block reference found: block name, handle, layer, position, rotation (degrees), and its
/// attribute values by tag (in capitals), constant ones from the block definition included.
struct Found {
    block: String,
    handle: String,
    layer: String,
    at: Vec2,
    rotation: f64,
    values: Vec<(String, String)>,
}

/// A spec of comma-separated wildcards matching `text` (any case).
fn matches(spec: &str, text: &str) -> bool {
    spec.split(',').any(|p| wildcard(p.trim(), text))
}

/// The constant attribute values of a block definition whose tags are selected for output.
fn constants(b: &cadcraft_doc::Block, selected: &[String]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    for e in b.entities.iter() {
        if let EntityKind::AttDef(a) = &e.kind
            && a.constant
            && selected.iter().any(|tag| tag == &a.tag.to_ascii_uppercase())
            && !v.iter().any(|(t, _)| t.eq_ignore_ascii_case(&a.tag))
        {
            v.push((a.tag.to_ascii_uppercase(), a.text.value.clone()));
        }
    }
    v
}

/// The attribute values of `ins` that `o.tags` selects: its own, then the constant ones of its
/// block (`consts`, read once per block). Values no column shows are not copied.
fn values(ins: &Insert, consts: &[(String, String)], selected: &[String]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = ins
        .attribs
        .iter()
        .map(|a| (a.tag.to_ascii_uppercase(), a))
        .filter(|(t, _)| selected.contains(t))
        .map(|(t, a)| (t, a.text.value.clone()))
        .collect();
    for (t, val) in consts {
        if !v.iter().any(|(k, _)| k.eq_ignore_ascii_case(t)) {
            v.push((t.clone(), val.clone()));
        }
    }
    v
}

/// The block name a reference reports and matches against: a dynamic block reference whose
/// properties were changed points to an anonymous `*U` block, yet still counts under its dynamic
/// block's name. Other anonymous blocks are skipped.
fn extracted_name(d: &Drawing, ins: &Insert) -> Option<String> {
    if let Some(name) = super::bedit::dynamic_definition(d, &ins.block) {
        return d.block(&name).filter(|b| !b.anonymous && !b.name.starts_with('*')).map(|b| b.name.clone());
    }
    let anonymous = ins.block.starts_with('*') || d.block(&ins.block).is_some_and(|b| b.anonymous);
    if anonymous {
        return None;
    }
    Some(d.block(&ins.block).map(|b| b.name.clone()).unwrap_or_else(|| ins.block.clone()))
}

/// Select the output columns before copying any attribute text. A block definition can contain
/// many large constants that do not survive the table's 190-column limit.
fn selected_tags(ents: &[std::sync::Arc<cadcraft_doc::Entity>], d: &Drawing, o: &Options) -> Vec<String> {
    let mut selected = Vec::new();
    let mut add = |tag: &str| {
        let tag = tag.to_ascii_uppercase();
        if selected.len() < MAX_TAGS && matches(&o.tags, &tag) && !selected.contains(&tag) {
            selected.push(tag);
        }
    };
    let mut scanned = std::collections::HashSet::new();
    for entity in ents {
        let EntityKind::Insert(ins) = &entity.kind else { continue };
        let Some(name) = extracted_name(d, ins) else { continue };
        if !matches(&o.blocks, &name) {
            continue;
        }
        for attribute in &ins.attribs {
            add(&attribute.tag);
        }
        // A block's constants are read once, however many inserts reference it.
        if scanned.insert(ins.block.as_str())
            && let Some(block) = d.block(&ins.block)
        {
            for entity in block.entities.iter() {
                if let EntityKind::AttDef(attribute) = &entity.kind
                    && attribute.constant
                {
                    add(&attribute.tag);
                }
            }
        }
    }
    selected
}

/// The block references to extract from: `handles` when given, else model space and the layouts.
fn found(s: &Session, p: &Value, o: &Options) -> Result<Vec<Found>> {
    let d = s.doc()?;
    let ents: Vec<std::sync::Arc<cadcraft_doc::Entity>> = if p.get("handles").is_some() || p.get("handle").is_some() {
        targets(s, p)?.iter().filter_map(|h| d.entity(*h).cloned()).collect()
    } else {
        d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).cloned().collect()
    };
    let selected = selected_tags(&ents, d, o);
    let mut out = Vec::new();
    let mut used = 0usize;
    let mut const_sizes: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    let mut consts: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for e in &ents {
        let EntityKind::Insert(ins) = &e.kind else { continue };
        let Some(block) = extracted_name(d, ins) else { continue };
        if !matches(&o.blocks, &block) {
            continue;
        }
        let source = d.block(&ins.block).map(|b| b.name.clone()).unwrap_or_else(|| ins.block.clone());
        // Charged from the lengths, before any text is copied.
        let selected_bytes: usize = ins
            .attribs
            .iter()
            .filter(|a| selected.contains(&a.tag.to_ascii_uppercase()))
            .map(|a| a.text.value.len() + a.tag.len() + VALUE_SLOT)
            .sum();
        // The constants this row copies (those its own attributes do not override), from the lengths.
        let first_of_block = !const_sizes.contains_key(&source);
        let consts_sizes = const_sizes.entry(source.clone()).or_insert_with(|| {
            // As `constants` copies them: the first definition of each tag.
            let mut v: Vec<(String, usize)> = Vec::new();
            for e in d.block(&ins.block).map(|b| b.entities.iter()).into_iter().flatten() {
                if let EntityKind::AttDef(a) = &e.kind
                    && a.constant
                    && selected.iter().any(|t| t == &a.tag.to_ascii_uppercase())
                    && !v.iter().any(|(t, _)| t.eq_ignore_ascii_case(&a.tag))
                {
                    v.push((a.tag.to_ascii_uppercase(), a.tag.len() + a.text.value.len() + VALUE_SLOT));
                }
            }
            v
        });
        if first_of_block {
            // The per-block cache of constants is one more copy of them, made once.
            charge(&mut used, consts_sizes.iter().map(|(_, n)| *n).fold(0, usize::saturating_add), MAX_VALUE_BYTES)?;
        }
        let const_bytes: usize = consts_sizes
            .iter()
            .filter(|(tag, _)| !ins.attribs.iter().any(|a| a.tag.eq_ignore_ascii_case(tag)))
            .map(|(_, n)| *n)
            .fold(0, usize::saturating_add);
        charge(&mut used, selected_bytes.saturating_add(const_bytes), MAX_VALUE_BYTES)?;
        let values = values(
            ins,
            // Keyed by the active block's exact name: `Part` and `PART` can both exist, and a
            // modified dynamic reference's `*U` block can differ from its parent definition.
            consts.entry(source).or_insert_with(|| d.block(&ins.block).map(|b| constants(b, &selected)).unwrap_or_default()),
            &selected,
        );
        out.push(Found {
            handle: e.handle.hex(),
            layer: e.common.layer.clone(),
            at: ins.insert.xy(),
            rotation: ins.rotation.to_degrees(),
            block,
            values,
        });
    }
    Ok(out)
}

/// Columns and rows for what was found.
fn table(found: &[Found], o: &Options) -> (Vec<String>, Vec<Vec<Cell>>) {
    let mut tags: Vec<String> = Vec::new();
    for f in found {
        for (t, _) in &f.values {
            if tags.len() < MAX_TAGS && matches(&o.tags, t) && !tags.contains(t) {
                tags.push(t.clone());
            }
        }
    }
    let attrs = |f: &Found| -> Vec<Cell> {
        tags.iter().map(|t| Cell::Text(f.values.iter().find(|(k, _)| k == t).map(|(_, v)| v.clone()).unwrap_or_default())).collect()
    };
    let mut columns: Vec<String>;
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    if o.combine {
        columns = vec!["Count".into(), "Name".into()];
        // Rows keyed by block name (any case) and values, sorted by them.
        let mut counted: BTreeMap<(String, Vec<String>), (String, Vec<Cell>, u64)> = BTreeMap::new();
        for f in found {
            let a = attrs(f);
            let key = (f.block.to_ascii_uppercase(), a.iter().map(Cell::text).collect());
            let entry = counted.entry(key).or_insert_with(|| (f.block.clone(), a, 0));
            entry.2 = entry.2.saturating_add(1);
        }
        for (_, (name, a, n)) in counted {
            let mut r = vec![Cell::Count(n), Cell::Text(name)];
            r.extend(a);
            rows.push(r);
        }
    } else {
        columns = ["Name", "Handle", "Layer", "Position X", "Position Y", "Rotation"].map(String::from).to_vec();
        let mut sorted: Vec<&Found> = found.iter().collect();
        sorted.sort_by_key(|f| f.block.to_ascii_uppercase());
        for f in sorted {
            let mut r = vec![
                Cell::Text(f.block.clone()),
                Cell::Text(f.handle.clone()),
                Cell::Text(f.layer.clone()),
                Cell::Num(f.at.x),
                Cell::Num(f.at.y),
                Cell::Num(f.rotation),
            ];
            r.extend(attrs(f));
            rows.push(r);
        }
    }
    columns.extend(tags);
    (columns, rows)
}

/// `text` as a CSV field: quoted when it holds a separator, quote or line break.
fn csv_field(text: &str, sep: char) -> String {
    if text.contains([sep, '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_string() }
}

/// The rows as CSV (or tab-separated with `sep` '\t'), header first.
fn csv(columns: &[String], rows: &[Vec<Cell>], sep: char) -> String {
    let line = |cells: Vec<String>| cells.iter().map(|c| csv_field(c, sep)).collect::<Vec<_>>().join(&sep.to_string());
    let mut out = line(columns.to_vec());
    out.push_str("\r\n");
    for r in rows {
        out.push_str(&line(r.iter().map(Cell::text).collect()));
        out.push_str("\r\n");
    }
    out
}

/// Write the extracted table to `path`, held to the automation roots.
fn write_file(path: &str, text: &str) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_write(path).map_err(EngineError::Other)?;
        std::fs::write(path, text).map_err(|e| EngineError::Other(format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = text;
        Err(EngineError::Other(format!("{path}: files can't be written in the browser")))
    }
}

/// Insert the rows as a table at `at` (a header row of the column names, an optional title); the
/// caller checks the size against the table limits.
fn insert_table(s: &mut Session, at: Vec2, title: Option<&str>, columns: &[String], rows: &[Vec<Cell>]) -> Result<String> {
    let st = {
        let d = s.doc()?;
        let cur = d.header.str("CTABLESTYLE", "Standard");
        d.table_styles.iter().find(|t| t.name.eq_ignore_ascii_case(&cur)).or(d.table_styles.first()).cloned().unwrap_or_default()
    };
    let cells: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(Cell::text).collect()).collect();
    let mut t = make_table(&st, at, rows.len(), columns.len(), None, None, title, Some(columns.to_vec()), &cells);
    fit_columns(&mut t, &st);
    fit_all_rows(s.doc()?, &mut t);
    Ok(s.add_entity(EntityKind::Table(t))?.hex())
}

/// Extract; write `file` and insert a table at `at` when given.
fn extract(s: &mut Session, p: &Value, o: &Options, file: Option<&str>, at: Option<Vec2>, title: Option<&str>) -> Result<Value> {
    crate::cmd::file::update_room_labels(s)?;
    let found = found(s, p, o)?;
    let (columns, rows) = table(&found, o);
    let mut r = json!({
        "columns": columns,
        "rows": rows.iter().map(|r| r.iter().map(Cell::json).collect::<Vec<_>>()).collect::<Vec<_>>(),
    });
    if at.is_some() && (rows.len().saturating_add(2) > MAX_TABLE_ROWS || columns.len() > MAX_TABLE_COLS) {
        return Err(EngineError::Other(format!("Too much data for a table ({} rows, {} columns).", rows.len(), columns.len())));
    }
    if let Some(path) = file {
        let tab = o.tab || std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        let text = csv(&columns, &rows, if tab { '\t' } else { ',' });
        write_file(path, &text)?;
        r["file"] = json!(path);
        // ATTOUT's file is for ATTIN: say so now when ATTIN's limits will keep it from coming back.
        if o.tab
            && let Some(why) = super::attin::refusal(&text)
        {
            r["attinRefuses"] = json!(why);
        }
    }
    if let Some(at) = at {
        r["table"] = json!(insert_table(s, at, title, &columns, &rows)?);
    }
    Ok(r)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let o = Options {
        blocks: str_param(p, "blocks").filter(|b| !b.trim().is_empty()).unwrap_or("*").to_string(),
        tags: str_param(p, "tags").filter(|b| !b.trim().is_empty()).unwrap_or("*").to_string(),
        combine: bool_or(p, "combine", true),
        tab: false,
    };
    let at = match p.get("at") {
        None | Some(Value::Null) => None,
        Some(_) => Some(point_param(p, "at").ok_or_else(|| bad("dataextraction", "`at` must be a point [x, y]"))?),
    };
    let file = str_param(p, "file").filter(|f| !f.trim().is_empty());
    extract(s, p, &o, file, at, str_param(p, "title"))
}

/// ATTOUT: DATAEXTRACTION with one row per reference, written tab-separated: the file ATTIN reads.
fn run_attout(s: &mut Session, p: &Value) -> Result<Value> {
    let o = Options {
        blocks: str_param(p, "blocks").filter(|b| !b.trim().is_empty()).unwrap_or("*").to_string(),
        tags: str_param(p, "tags").filter(|b| !b.trim().is_empty()).unwrap_or("*").to_string(),
        combine: false,
        tab: true,
    };
    let file = str_param(p, "file").filter(|f| !f.trim().is_empty()).ok_or_else(|| bad("attout", "`file` is required"))?;
    extract(s, p, &o, Some(file), None, None)
}

// ---------------- command line ----------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Blocks,
    Combine,
    /// The options of the Combine prompt: each returns to it.
    Tags,
    Objects,
    Title,
    Output,
    Point,
    File,
}

/// DATAEXTRACTION at the command line: blocks, combine, then a table and/or a file. The combine
/// prompt also takes Tags, Objects and tItle, so the answers a script gives without them still fit.
#[derive(Default)]
struct ExtractM {
    stage: Stage,
    blocks: Option<String>,
    /// Attribute tags to include; `None` is all of them.
    tags: Option<String>,
    /// The references to extract from; `None` is every one in the drawing.
    objects: Option<Vec<Handle>>,
    sel: SelectPhase,
    title: Option<String>,
    combine: bool,
    table: bool,
    file: bool,
    at: Option<Vec2>,
    /// ATTOUT: one row per reference, straight to a tab-separated file.
    attout: bool,
}

impl ExtractM {
    fn options(&self) -> Options {
        Options {
            blocks: self.blocks.clone().unwrap_or_else(|| "*".into()),
            tags: self.tags.clone().unwrap_or_else(|| "*".into()),
            combine: self.combine && !self.attout,
            tab: self.attout,
        }
    }

    /// The default file name: the drawing's, with a .csv extension (.txt for ATTOUT).
    fn default_file(&self, s: &Session) -> String {
        let ext = if self.attout { "txt" } else { "csv" };
        let Ok(st) = s.state() else { return format!("extraction.{ext}") };
        let base = st.path.clone().unwrap_or_else(|| st.title.clone());
        std::path::Path::new(&base).with_extension(ext).to_string_lossy().into_owned()
    }

    fn finish(&mut self, s: &mut Session, file: Option<&str>) -> Result<Step> {
        let p = match &self.objects {
            Some(hs) => json!({ "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }),
            None => json!({}),
        };
        let r = extract(s, &p, &self.options(), file, self.at, self.title.as_deref())?;
        let n = r["rows"].as_array().map_or(0, Vec::len);
        s.echo(format!("{n} row{} extracted.", if n == 1 { "" } else { "s" }));
        if let Some(f) = r["file"].as_str() {
            s.echo(format!("Written to {f}."));
        }
        if let Some(why) = r["attinRefuses"].as_str() {
            s.echo(format!("ATTIN will not read this file back: {why}."));
        }
        Ok(Step::Done)
    }

    fn after_point(&mut self, s: &mut Session) -> Result<Step> {
        if self.file {
            self.stage = Stage::File;
            Ok(Step::Continue)
        } else {
            self.finish(s, None)
        }
    }
}

impl Interactive for ExtractM {
    fn name(&self) -> &'static str {
        if self.attout { "ATTOUT" } else { "DATAEXTRACTION" }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.stage {
            Stage::Blocks => Prompt::new("Enter block names to extract", Accept::TEXT).default("*"),
            Stage::Combine => Prompt::new("Combine identical rows?", KW).kw(&["Yes", "No", "Tags", "Objects", "tItle"]).default("Yes"),
            Stage::Tags => Prompt::new("Enter attribute tags to include", Accept::TEXT).default(self.tags.clone().unwrap_or_else(|| "*".into())),
            Stage::Objects => self.sel.prompt(),
            Stage::Title => Prompt::new("Enter table title", Accept::TEXT).default(self.title.clone().unwrap_or_else(|| "none".into())),
            Stage::Output => Prompt::new("Where should the data go?", KW).kw(&["Table", "File", "Both"]).default("Table"),
            Stage::Point => Prompt::new("Specify insertion point of the table", Accept::POINT),
            Stage::File => Prompt::new("Enter file name", Accept::TEXT).quoted_name().default(self.default_file(s)),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            Stage::Blocks => {
                let spec = match &i {
                    Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                    Input::Text(_) | Input::Enter => "*".into(),
                    _ => return Ok(Step::Continue),
                };
                self.blocks = Some(spec);
                self.stage = if self.attout { Stage::File } else { Stage::Combine };
            }
            Stage::Combine => {
                self.combine = match &i {
                    Input::Keyword(k) if k == "Tags" => {
                        self.stage = Stage::Tags;
                        return Ok(Step::Continue);
                    }
                    Input::Keyword(k) if k == "Objects" => {
                        self.sel = SelectPhase::default();
                        self.stage = Stage::Objects;
                        return Ok(Step::Continue);
                    }
                    Input::Keyword(k) if k == "tItle" => {
                        self.stage = Stage::Title;
                        return Ok(Step::Continue);
                    }
                    Input::Keyword(k) if k == "No" => false,
                    Input::Keyword(_) | Input::Enter => true,
                    _ => return Err(EngineError::Other("Invalid option keyword.".into())),
                };
                self.stage = Stage::Output;
            }
            Stage::Tags => {
                match &i {
                    Input::Text(t) if !t.trim().is_empty() => self.tags = Some(t.trim().to_string()),
                    Input::Text(_) | Input::Enter => {}
                    _ => return Ok(Step::Continue),
                }
                self.stage = Stage::Combine;
            }
            Stage::Objects => {
                if i == Input::Cancel {
                    return Ok(Step::Cancel);
                }
                self.objects = match self.sel.feed(s, &i)? {
                    SelOutcome::More => return Ok(Step::Continue),
                    SelOutcome::Empty => None,
                    SelOutcome::Done(hs) => {
                        // Not left selected: the next command would take them without asking.
                        s.set_selection(Vec::new());
                        Some(hs)
                    }
                };
                self.stage = Stage::Combine;
            }
            Stage::Title => {
                match &i {
                    // `<none>` is the shown default: typed, it means no title.
                    Input::Text(t) if t.trim().eq_ignore_ascii_case("none") => self.title = None,
                    Input::Text(t) if !t.trim().is_empty() => self.title = Some(t.trim().to_string()),
                    Input::Text(_) | Input::Enter => {}
                    _ => return Ok(Step::Continue),
                }
                self.stage = Stage::Combine;
            }
            Stage::Output => {
                (self.table, self.file) = match &i {
                    Input::Keyword(k) if k == "File" => (false, true),
                    Input::Keyword(k) if k == "Both" => (true, true),
                    Input::Keyword(_) | Input::Enter => (true, false),
                    _ => return Err(EngineError::Other("Invalid option keyword.".into())),
                };
                self.stage = if self.table { Stage::Point } else { Stage::File };
            }
            Stage::Point => match i {
                Input::Point(p) => {
                    self.at = Some(p);
                    return self.after_point(s);
                }
                Input::Enter => return Ok(Step::Cancel),
                _ => {}
            },
            Stage::File => {
                let f = match &i {
                    Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                    Input::Text(_) | Input::Enter => self.default_file(s),
                    _ => return Ok(Step::Continue),
                };
                return self.finish(s, Some(&f));
            }
        }
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn attribute_text_is_charged_against_one_budget() {
        let mut used = 0;
        assert!(super::charge(&mut used, 60, 100).is_ok());
        assert!(super::charge(&mut used, 40, 100).is_ok());
        assert!(super::charge(&mut used, 1, 100).is_err());
        assert!(super::charge(&mut used, usize::MAX, 100).is_err());
    }

    use super::*;

    #[test]
    fn csv_quotes_separators_quotes_and_line_breaks() {
        assert_eq!(csv_field("plain", ','), "plain");
        assert_eq!(csv_field("a,b", ','), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\"", ','), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("a,b", '\t'), "a,b");
        assert_eq!(Cell::Num(-0.00001).text(), "0");
        assert_eq!(Cell::Num(2.5).text(), "2.5");
    }
}
