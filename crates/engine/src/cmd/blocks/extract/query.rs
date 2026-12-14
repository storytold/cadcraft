//! Query, nested-block traversal, filtering, grouping, aggregation, and sorting engine for
//! `DATAEXTRACTION` / `EATTEXT`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{Block, DataExtractionSpec, Drawing, Entity, EntityKind, ExtractionAggregate, ExtractionSort, Handle, Insert};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::Result;
use crate::cmd::bad;
use crate::cmd::qselect::{self, Op, wildcard};
use crate::xlsx::XlsxCell;

/// Most nested block levels walked (matches drawing nesting caps).
const MAX_BLOCK_DEPTH: usize = 32;
/// Most entities visited across recursive traversal.
const MAX_VISITED: usize = 200_000;
/// Attribute columns kept at most.
pub(super) const MAX_TAGS: usize = 190;
/// Maximum output columns kept in general query mode.
const MAX_GENERAL_COLS: usize = 200;

/// Extracted table cell value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cell {
    Count(u64),
    Num(f64),
    Text(String),
}

impl Cell {
    fn group_key(&self) -> GroupKey {
        match self {
            Cell::Count(n) => GroupKey::Count(*n),
            Cell::Num(v) if v.is_finite() => GroupKey::Num(CanonicalF64::new(*v)),
            Cell::Num(_) => GroupKey::Empty,
            Cell::Text(s) if s.is_empty() => GroupKey::Empty,
            Cell::Text(s) => GroupKey::Text(s.clone()),
        }
    }

    pub(super) fn json(&self) -> Value {
        match self {
            Cell::Count(n) => json!(n),
            Cell::Num(v) => json!(v),
            Cell::Text(t) => json!(t),
        }
    }

    pub(super) fn text(&self) -> String {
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

    pub(super) fn as_f64(&self) -> Option<f64> {
        match self {
            Cell::Count(n) => Some(*n as f64),
            Cell::Num(v) if v.is_finite() => Some(*v),
            Cell::Text(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
            Cell::Num(_) => None,
        }
    }

    pub(super) fn to_xlsx(&self) -> XlsxCell {
        match self {
            Cell::Count(n) => XlsxCell::Number(*n as f64),
            Cell::Num(v) if v.is_finite() => XlsxCell::Number(*v),
            Cell::Num(_) => XlsxCell::Empty,
            Cell::Text(s) => XlsxCell::from_table_text(s),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CanonicalF64(f64);

impl CanonicalF64 {
    fn new(v: f64) -> Self {
        Self(if v == 0.0 { 0.0 } else { v })
    }
}

impl PartialEq for CanonicalF64 {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0) == std::cmp::Ordering::Equal
    }
}

impl Eq for CanonicalF64 {}

impl PartialOrd for CanonicalF64 {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CanonicalF64 {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum GroupKey {
    Empty,
    Count(u64),
    Num(CanonicalF64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SortVal {
    Empty,
    Num(CanonicalF64),
    Text(String, String),
}

impl SortVal {
    fn from_cell(cell: Option<&Cell>) -> Self {
        let Some(c) = cell else { return Self::Empty };
        if c.text().trim().is_empty() {
            return Self::Empty;
        }
        if let Some(v) = c.as_f64() {
            return Self::Num(CanonicalF64::new(v));
        }
        let exact = c.text();
        Self::Text(exact.to_ascii_lowercase(), exact)
    }
}

/// Extracted table output before serialization or insertion.
pub(super) struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub numeric_cols: Vec<bool>,
    pub has_totals_row: bool,
}

/// Normalize property/column key for case- and separator-insensitive matching.
fn norm(k: &str) -> String {
    k.chars().filter(|c| !c.is_whitespace() && *c != '_' && *c != '-').flat_map(char::to_lowercase).collect()
}

/// Comma-separated wildcards matching `text` (any case).
fn matches(spec: &str, text: &str) -> bool {
    spec.split(',').any(|p| wildcard(p.trim(), text))
}

/// Match `spec` against `kind`'s display type name or its internal/DXF alias (e.g. `LwPolyline`, `Insert`).
fn entity_type_matches(spec: &str, kind: &EntityKind) -> bool {
    if matches(spec, kind.type_name()) {
        return true;
    }
    let alias = match kind {
        EntityKind::LwPolyline(_) => Some("LwPolyline"),
        EntityKind::Polyline3d(_) => Some("Polyline3d"),
        EntityKind::Insert(_) => Some("Insert"),
        EntityKind::AttDef(_) => Some("AttDef"),
        EntityKind::MLeader(_) => Some("MLeader"),
        EntityKind::Solid(_) => Some("Solid"),
        EntityKind::Face3d(_) => Some("Face3d"),
        EntityKind::PolyfaceMesh(_) => Some("PolyfaceMesh"),
        EntityKind::Image(_) => Some("Image"),
        _ => None,
    };
    alias.is_some_and(|a| matches(spec, a))
}

/// 2D affine matrix `[a, b, tx, c, d, ty]` mapping local coordinates to world coordinates.
#[derive(Clone, Copy, Debug)]
struct Transform2D([f64; 6]);

impl Transform2D {
    fn identity() -> Self {
        Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0])
    }

    fn from_insert(ins: &Insert, block_base: Vec2) -> Self {
        let (s, c) = ins.rotation.sin_cos();
        let sx = ins.scale.x;
        let sy = ins.scale.y;
        let a = c * sx;
        let b = -s * sy;
        let c_m = s * sx;
        let d = c * sy;
        let tx = ins.insert.x - (a * block_base.x + b * block_base.y);
        let ty = ins.insert.y - (c_m * block_base.x + d * block_base.y);
        Self([a, b, tx, c_m, d, ty])
    }

    fn compose(self, child: Self) -> Self {
        let [a1, b1, tx1, c1, d1, ty1] = self.0;
        let [a2, b2, tx2, c2, d2, ty2] = child.0;
        Self([a1 * a2 + b1 * c2, a1 * b2 + b1 * d2, a1 * tx2 + b1 * ty2 + tx1, c1 * a2 + d1 * c2, c1 * b2 + d1 * d2, c1 * tx2 + d1 * ty2 + ty1])
    }

    fn apply(self, p: Vec2) -> Vec2 {
        let [a, b, tx, c, d, ty] = self.0;
        Vec2::new(a * p.x + b * p.y + tx, c * p.x + d * p.y + ty)
    }

    fn det(self) -> f64 {
        self.0[0] * self.0[4] - self.0[1] * self.0[3]
    }

    fn rotation_deg(self, local_rad: f64) -> f64 {
        let (sin_r, cos_r) = local_rad.sin_cos();
        let wx = self.0[0] * cos_r + self.0[1] * sin_r;
        let wy = self.0[3] * cos_r + self.0[4] * sin_r;
        wy.atan2(wx).to_degrees()
    }
}

/// Collect root entities from explicit handles or all drawing spaces, excluding `exclude`.
pub(super) fn collect_roots(d: &Drawing, handles: Option<&[Handle]>, exclude: Option<Handle>) -> Vec<Arc<Entity>> {
    let iter: Box<dyn Iterator<Item = Arc<Entity>>> = match handles {
        Some(hs) => Box::new(hs.iter().filter_map(|h| d.entity(*h).cloned())),
        None => Box::new(d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).cloned()),
    };
    iter.filter(|e| Some(e.handle) != exclude).collect()
}

/// Entry produced when flattening drawing entities (and optional nested block contents).
struct VisitedEntity {
    entity: Arc<Entity>,
    tx: Transform2D,
    parent: String,
    depth: usize,
}

struct Walk<'a> {
    d: &'a Drawing,
    nested: bool,
    stack: Vec<String>,
    out: Vec<VisitedEntity>,
    truncated: bool,
}

impl<'a> Walk<'a> {
    fn visit(&mut self, e: &Arc<Entity>, parent_tx: Transform2D, parent_path: &str, depth: usize) {
        if self.out.len() >= MAX_VISITED {
            self.truncated = true;
            return;
        }
        self.out.push(VisitedEntity { entity: Arc::clone(e), tx: parent_tx, parent: parent_path.to_string(), depth });
        if !self.nested || depth >= MAX_BLOCK_DEPTH {
            return;
        }
        let EntityKind::Insert(ins) = &e.kind else { return };
        let Some(block) = self.d.block(&ins.block) else { return };
        if block.anonymous || ins.block.starts_with('*') {
            return;
        }
        let key = block.name.to_ascii_uppercase();
        if self.stack.contains(&key) {
            return;
        }
        let child_tx = parent_tx.compose(Transform2D::from_insert(ins, block.base.xy()));
        let next_path = if parent_path.is_empty() { block.name.clone() } else { format!("{parent_path} > {}", block.name) };
        self.stack.push(key);
        for child in block.entities.iter() {
            if self.out.len() >= MAX_VISITED {
                self.truncated = true;
                break;
            }
            self.visit(child, child_tx, &next_path, depth + 1);
        }
        self.stack.pop();
    }
}

fn walk_entities(d: &Drawing, roots: &[Arc<Entity>], nested: bool) -> Result<Vec<VisitedEntity>> {
    let mut walk = Walk { d, nested, stack: Vec::new(), out: Vec::new(), truncated: false };
    for e in roots {
        if walk.out.len() >= MAX_VISITED {
            walk.truncated = true;
            break;
        }
        walk.visit(e, Transform2D::identity(), "", 0);
    }
    if walk.truncated {
        return Err(bad("dataextraction", format!("extraction exceeded {MAX_VISITED} visited entities; narrow your selection or filter")));
    }
    Ok(walk.out)
}

// ---------------------------------------------------------------- legacy block-attribute mode

struct FoundInsert {
    block: String,
    handle: String,
    layer: String,
    at: Vec2,
    rotation: f64,
    parent: String,
    depth: usize,
    values: Vec<(String, String)>,
}

fn legacy_mode(spec: &DataExtractionSpec) -> bool {
    spec.types.is_none()
        && spec.layers.is_none()
        && spec.properties.is_empty()
        && spec.filters.is_empty()
        && spec.group_by.is_empty()
        && spec.aggregates.is_empty()
}

fn constants_of(b: &Block, selected: &[String]) -> Vec<(String, String)> {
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

fn insert_attr_values(ins: &Insert, consts: &[(String, String)], selected: &[String]) -> Vec<(String, String)> {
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

fn selected_tags(items: &[VisitedEntity], d: &Drawing, blocks_pat: &str, tags_pat: &str) -> Vec<String> {
    let mut selected = Vec::new();
    let mut add = |tag: &str| {
        let tag = tag.to_ascii_uppercase();
        if selected.len() < MAX_TAGS && matches(tags_pat, &tag) && !selected.contains(&tag) {
            selected.push(tag);
        }
    };
    let mut scanned = HashSet::new();
    for item in items {
        let EntityKind::Insert(ins) = &item.entity.kind else { continue };
        let anonymous = ins.block.starts_with('*') || d.block(&ins.block).is_some_and(|b| b.anonymous);
        if anonymous || !matches(blocks_pat, &ins.block) {
            continue;
        }
        for attribute in &ins.attribs {
            add(&attribute.tag);
        }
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

fn run_legacy_blocks(d: &Drawing, roots: &[Arc<Entity>], spec: &DataExtractionSpec) -> Result<QueryResult> {
    let blocks_pat = spec.blocks.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("*");
    let tags_pat = spec.tags.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("*");
    let combine = spec.combine.unwrap_or(true);
    let visited = walk_entities(d, roots, spec.nested)?;
    let selected = selected_tags(&visited, d, blocks_pat, tags_pat);

    let mut found = Vec::new();
    let mut consts: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for item in &visited {
        let EntityKind::Insert(ins) = &item.entity.kind else { continue };
        let anonymous = ins.block.starts_with('*') || d.block(&ins.block).is_some_and(|b| b.anonymous);
        if anonymous || !matches(blocks_pat, &ins.block) {
            continue;
        }
        let block = d.block(&ins.block).map(|b| b.name.clone()).unwrap_or_else(|| ins.block.clone());
        let world_at = item.tx.apply(ins.insert.xy());
        let world_rot = item.tx.rotation_deg(ins.rotation);
        found.push(FoundInsert {
            handle: item.entity.handle.hex(),
            layer: item.entity.common.layer.clone(),
            at: world_at,
            rotation: world_rot,
            parent: item.parent.clone(),
            depth: item.depth,
            block: block.clone(),
            values: insert_attr_values(
                ins,
                consts.entry(block).or_insert_with(|| d.block(&ins.block).map(|b| constants_of(b, &selected)).unwrap_or_default()),
                &selected,
            ),
        });
    }

    let mut tags: Vec<String> = Vec::new();
    for f in &found {
        for (t, _) in &f.values {
            if tags.len() < MAX_TAGS && matches(tags_pat, t) && !tags.contains(t) {
                tags.push(t.clone());
            }
        }
    }
    let attrs = |f: &FoundInsert| -> Vec<Cell> {
        tags.iter().map(|t| Cell::Text(f.values.iter().find(|(k, _)| k == t).map(|(_, v)| v.clone()).unwrap_or_default())).collect()
    };

    let mut columns: Vec<String>;
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    if combine {
        columns = vec!["Count".into(), "Name".into()];
        let mut counted: BTreeMap<(String, Vec<String>), (String, Vec<Cell>, u64)> = BTreeMap::new();
        for f in &found {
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
        if spec.nested {
            columns.push("Parent".into());
            columns.push("Depth".into());
        }
        let mut sorted: Vec<&FoundInsert> = found.iter().collect();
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
            if spec.nested {
                r.push(Cell::Text(f.parent.clone()));
                r.push(Cell::Count(f.depth as u64));
            }
            r.extend(attrs(f));
            rows.push(r);
        }
    }
    columns.extend(tags);
    let numeric_cols: Vec<bool> = columns.iter().map(|c| c == "Count").collect();
    sort_rows(&columns, &mut rows, &spec.sort_by);
    let has_totals_row = spec.totals_row && !rows.is_empty();
    if has_totals_row {
        append_totals_row(&columns, &mut rows, &numeric_cols);
    }
    Ok(QueryResult { columns, rows, numeric_cols, has_totals_row })
}

// ---------------------------------------------------------------- general query mode

fn json_to_cell(v: &Value) -> Cell {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map_or_else(|| Cell::Text(n.to_string()), Cell::Num),
        Value::Bool(b) => Cell::Text(b.to_string()),
        Value::String(s) => Cell::Text(s.clone()),
        _ => Cell::Text(String::new()),
    }
}

fn insert_prop_map(d: &Drawing, item: &VisitedEntity) -> HashMap<String, Cell> {
    let e = &item.entity;
    let mut map: HashMap<String, Cell> = HashMap::new();
    for (k, v) in qselect::properties(d, e) {
        map.insert(norm(&k), json_to_cell(&v));
    }
    apply_geometry_metrics(e, item.tx, &mut map);
    map.insert("parent".into(), Cell::Text(item.parent.clone()));
    map.insert("depth".into(), Cell::Count(item.depth as u64));
    if let EntityKind::Insert(ins) = &e.kind {
        let bname = d.block(&ins.block).map(|b| b.name.clone()).unwrap_or_else(|| ins.block.clone());
        let world_at = item.tx.apply(ins.insert.xy());
        let world_rot = item.tx.rotation_deg(ins.rotation);
        map.insert("name".into(), Cell::Text(bname.clone()));
        map.insert("block".into(), Cell::Text(bname));
        map.insert("positionx".into(), Cell::Num(world_at.x));
        map.insert("positiony".into(), Cell::Num(world_at.y));
        map.insert("rotation".into(), Cell::Num(world_rot));
        apply_insert_attrs(d, ins, &mut map);
    }
    map
}

fn apply_geometry_metrics(e: &Entity, tx: Transform2D, map: &mut HashMap<String, Cell>) {
    let [a, b, _, c, d, _] = tx.0;
    let scale_area = tx.det().abs();
    let scale_len = 0.5 * (a.hypot(c) + b.hypot(d));
    if let EntityKind::Line(l) = &e.kind {
        let len = tx.apply(l.a.xy()).dist(tx.apply(l.b.xy()));
        map.insert("length".into(), Cell::Num(len));
    } else if let EntityKind::LwPolyline(pl) = &e.kind
        && pl.vertices.iter().all(|v| v.bulge == 0.0)
    {
        let pts: Vec<Vec2> = pl.vertices.iter().map(|v| tx.apply(v.p)).collect();
        let area = if pts.len() >= 3 { cadcraft_geom::shoelace(&pts).abs() } else { 0.0 };
        let drawn_len = if pts.len() < 2 {
            0.0
        } else {
            let segs: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
            if pl.closed { segs + pts[pts.len() - 1].dist(pts[0]) } else { segs }
        };
        map.insert("area".into(), Cell::Num(area));
        map.insert("length".into(), Cell::Num(drawn_len));
        map.insert("perimeter".into(), Cell::Num(drawn_len));
    } else if let Some((area, perim)) = crate::cmd::inquiry::entity_area_perimeter(e) {
        let scaled_perim = perim * scale_len;
        map.insert("area".into(), Cell::Num(area * scale_area));
        map.insert("length".into(), Cell::Num(scaled_perim));
        map.insert("perimeter".into(), Cell::Num(scaled_perim));
        if map.contains_key("circumference") {
            map.insert("circumference".into(), Cell::Num(scaled_perim));
        }
    } else if let Some(v) = map.get("arclength").and_then(Cell::as_f64) {
        let scaled = v * scale_len;
        map.insert("arclength".into(), Cell::Num(scaled));
        map.insert("length".into(), Cell::Num(scaled));
    } else if let Some(v) = map.get("circumference").and_then(Cell::as_f64) {
        let scaled = v * scale_len;
        map.insert("circumference".into(), Cell::Num(scaled));
        map.insert("length".into(), Cell::Num(scaled));
    }
}

fn apply_insert_attrs(d: &Drawing, ins: &Insert, map: &mut HashMap<String, Cell>) {
    for a in &ins.attribs {
        map.entry(norm(&a.tag)).or_insert_with(|| Cell::Text(a.text.value.clone()));
    }
    if let Some(block) = d.block(&ins.block) {
        for child in block.entities.iter() {
            if let EntityKind::AttDef(a) = &child.kind
                && a.constant
            {
                map.entry(norm(&a.tag)).or_insert_with(|| Cell::Text(a.text.value.clone()));
            }
        }
    }
}

fn eval_filters(map: &HashMap<String, Cell>, filters: &[(String, Op, String)]) -> bool {
    for (key, op, rhs_str) in filters {
        let cell = map.get(key);
        let lhs_str = cell.map(Cell::text).unwrap_or_default();
        let matched = match op {
            Op::Eq => compare_eq(cell, &lhs_str, rhs_str),
            Op::Ne => !compare_eq(cell, &lhs_str, rhs_str),
            Op::Wild => wildcard(rhs_str, &lhs_str),
            Op::Gt => match (cell.and_then(Cell::as_f64), rhs_str.trim().parse::<f64>().ok().filter(|v| v.is_finite())) {
                (Some(a), Some(b)) => a > b,
                _ => false,
            },
            Op::Lt => match (cell.and_then(Cell::as_f64), rhs_str.trim().parse::<f64>().ok().filter(|v| v.is_finite())) {
                (Some(a), Some(b)) => a < b,
                _ => false,
            },
        };
        if !matched {
            return false;
        }
    }
    true
}

fn compare_eq(cell: Option<&Cell>, lhs_str: &str, rhs_str: &str) -> bool {
    if let (Some(a), Ok(b)) = (cell.and_then(Cell::as_f64), rhs_str.trim().parse::<f64>())
        && b.is_finite()
    {
        return (a - b).abs() <= 1e-9;
    }
    lhs_str.eq_ignore_ascii_case(rhs_str.trim())
}

fn parse_filters(spec: &DataExtractionSpec) -> Result<Vec<(String, Op, String)>> {
    let mut out = Vec::with_capacity(spec.filters.len());
    for f in &spec.filters {
        let op = Op::parse(&f.op).ok_or_else(|| bad("dataextraction", format!("unsupported filter operator {:?} (use =, !=, >, <, *)", f.op)))?;
        out.push((norm(&f.property), op, f.value.clone()));
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AggOp {
    Sum,
    Avg,
    Min,
    Max,
    Count,
}

impl AggOp {
    fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sum" => Ok(Self::Sum),
            "avg" | "average" | "mean" => Ok(Self::Avg),
            "min" => Ok(Self::Min),
            "max" => Ok(Self::Max),
            "count" => Ok(Self::Count),
            other => Err(bad("dataextraction", format!("unsupported aggregate op {other:?} (use sum, avg, min, max, count)"))),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Sum => "SUM",
            Self::Avg => "AVG",
            Self::Min => "MIN",
            Self::Max => "MAX",
            Self::Count => "COUNT",
        }
    }
}

fn parse_aggregates(spec: &[ExtractionAggregate]) -> Result<Vec<(String, AggOp, String)>> {
    let mut out = Vec::with_capacity(spec.len());
    for a in spec {
        let op = AggOp::parse(&a.op)?;
        let header = a.alias.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
            if op == AggOp::Count && (a.column.trim().is_empty() || a.column.trim() == "*") {
                "COUNT".to_string()
            } else {
                format!("{}({})", op.label(), a.column.trim())
            }
        });
        out.push((norm(&a.column), op, header));
    }
    Ok(out)
}

fn aggregate_values(rows: &[&HashMap<String, Cell>], key: &str, op: AggOp) -> Cell {
    if op == AggOp::Count {
        let n = if key.is_empty() || key == "*" {
            rows.len() as u64
        } else {
            rows.iter().filter(|m| m.get(key).is_some_and(|c| !c.text().trim().is_empty())).count() as u64
        };
        return Cell::Count(n);
    }
    let nums: Vec<f64> = rows.iter().filter_map(|m| m.get(key).and_then(Cell::as_f64)).collect();
    if nums.is_empty() {
        return Cell::Text(String::new());
    }
    match op {
        AggOp::Sum => Cell::Num(nums.iter().sum()),
        AggOp::Avg => Cell::Num(nums.iter().sum::<f64>() / nums.len() as f64),
        AggOp::Min => Cell::Num(nums.iter().copied().fold(f64::INFINITY, f64::min)),
        AggOp::Max => Cell::Num(nums.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        AggOp::Count => Cell::Count(nums.len() as u64),
    }
}

fn sort_rows(columns: &[String], rows: &mut [Vec<Cell>], sort_by: &[ExtractionSort]) {
    if sort_by.is_empty() {
        return;
    }
    let keys: Vec<(usize, bool)> = sort_by
        .iter()
        .filter_map(|s| {
            let target = norm(&s.column);
            columns.iter().position(|c| norm(c) == target).map(|idx| (idx, s.desc))
        })
        .collect();
    if keys.is_empty() {
        return;
    }
    rows.sort_by(|a, b| {
        for &(col, desc) in &keys {
            let ord = SortVal::from_cell(a.get(col)).cmp(&SortVal::from_cell(b.get(col)));
            if ord != std::cmp::Ordering::Equal {
                return if desc { ord.reverse() } else { ord };
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn append_totals_row(columns: &[String], rows: &mut Vec<Vec<Cell>>, numeric_cols: &[bool]) {
    if rows.is_empty() || columns.is_empty() {
        return;
    }
    let mut totals = vec![Cell::Text(String::new()); columns.len()];
    let mut label_placed = false;
    for (c, is_num) in numeric_cols.iter().enumerate() {
        let all_count = rows.iter().all(|r| matches!(r.get(c), Some(Cell::Count(_))));
        let has_num = rows.iter().any(|r| r.get(c).and_then(Cell::as_f64).is_some());
        if *is_num && has_num && rows.iter().all(|r| r.get(c).is_some_and(|cell| cell.as_f64().is_some() || cell.text().is_empty())) {
            if all_count {
                let sum: u64 = rows
                    .iter()
                    .filter_map(|r| match r.get(c) {
                        Some(Cell::Count(n)) => Some(*n),
                        _ => None,
                    })
                    .sum();
                totals[c] = Cell::Count(sum);
            } else {
                let sum: f64 = rows.iter().filter_map(|r| r.get(c).and_then(Cell::as_f64)).sum();
                totals[c] = Cell::Num(sum);
            }
        } else if !label_placed {
            totals[c] = Cell::Text("Total".into());
            label_placed = true;
        }
    }
    if !label_placed && columns.len() > 1 && matches!(totals[0], Cell::Text(ref s) if s.is_empty()) {
        totals[0] = Cell::Text("Total".into());
    }
    rows.push(totals);
}

fn run_general(d: &Drawing, roots: &[Arc<Entity>], spec: &DataExtractionSpec) -> Result<QueryResult> {
    let default_types = if spec.blocks.is_some() && spec.types.is_none() { "Insert" } else { "*" };
    let types_pat = spec.types.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(default_types);
    let layers_pat = spec.layers.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("*");
    let blocks_pat = spec.blocks.as_deref().filter(|s| !s.trim().is_empty());
    let filters = parse_filters(spec)?;
    let aggs = parse_aggregates(&spec.aggregates)?;
    let combine = spec.combine.unwrap_or(true);

    let visited = walk_entities(d, roots, spec.nested)?;
    let mut matched: Vec<HashMap<String, Cell>> = Vec::new();
    for item in &visited {
        let e = &item.entity;
        if !matches(layers_pat, &e.common.layer) || !entity_type_matches(types_pat, &e.kind) {
            continue;
        }
        if let Some(b_pat) = blocks_pat {
            let EntityKind::Insert(ins) = &e.kind else { continue };
            let anonymous = ins.block.starts_with('*') || d.block(&ins.block).is_some_and(|b| b.anonymous);
            if anonymous || !matches(b_pat, &ins.block) {
                continue;
            }
        }
        let props = insert_prop_map(d, item);
        if eval_filters(&props, &filters) {
            matched.push(props);
        }
    }

    let (columns, mut rows, numeric_cols) = if !spec.group_by.is_empty() || !aggs.is_empty() {
        build_grouped_rows(&matched, &spec.group_by, &aggs, combine)
    } else {
        build_flat_rows(&matched, &spec.properties, combine)
    };

    sort_rows(&columns, &mut rows, &spec.sort_by);
    let has_totals_row = spec.totals_row && !rows.is_empty();
    if has_totals_row {
        append_totals_row(&columns, &mut rows, &numeric_cols);
    }
    Ok(QueryResult { columns, rows, numeric_cols, has_totals_row })
}

fn build_grouped_rows(
    matched: &[HashMap<String, Cell>],
    group_by: &[String],
    aggs: &[(String, AggOp, String)],
    include_count: bool,
) -> (Vec<String>, Vec<Vec<Cell>>, Vec<bool>) {
    let mut groups: BTreeMap<Vec<GroupKey>, (Vec<Cell>, Vec<&HashMap<String, Cell>>)> = BTreeMap::new();
    let group_norms: Vec<String> = group_by.iter().take(MAX_GENERAL_COLS).map(|g| norm(g)).collect();
    for row in matched {
        let g_cells: Vec<Cell> = group_norms.iter().map(|k| row.get(k).cloned().unwrap_or_else(|| Cell::Text(String::new()))).collect();
        let g_keys: Vec<GroupKey> = g_cells.iter().map(Cell::group_key).collect();
        let entry = groups.entry(g_keys).or_insert_with(|| (g_cells, Vec::new()));
        entry.1.push(row);
    }

    let show_count = include_count && !aggs.iter().any(|(_, _, h)| h.eq_ignore_ascii_case("Count"));
    let mut columns: Vec<String> = group_by.iter().take(MAX_GENERAL_COLS).cloned().collect();
    let mut numeric_cols = vec![false; columns.len()];
    if show_count && columns.len() < MAX_GENERAL_COLS {
        columns.push("Count".into());
        numeric_cols.push(true);
    }
    for (_, _, header) in aggs {
        if columns.len() >= MAX_GENERAL_COLS {
            break;
        }
        columns.push(header.clone());
        numeric_cols.push(true);
    }

    let mut out_rows = Vec::with_capacity(groups.len());
    for (_, (mut g_cells, group_items)) in groups {
        if show_count && g_cells.len() < columns.len() {
            g_cells.push(Cell::Count(group_items.len() as u64));
        }
        for (col_norm, op, _) in aggs {
            if g_cells.len() >= columns.len() {
                break;
            }
            g_cells.push(aggregate_values(&group_items, col_norm, *op));
        }
        out_rows.push(g_cells);
    }
    (columns, out_rows, numeric_cols)
}

fn build_flat_rows(matched: &[HashMap<String, Cell>], requested_props: &[String], combine: bool) -> (Vec<String>, Vec<Vec<Cell>>, Vec<bool>) {
    let props: Vec<String> = if !requested_props.is_empty() {
        requested_props.iter().take(MAX_GENERAL_COLS.saturating_sub(1)).cloned().collect()
    } else if combine {
        vec!["Type".into(), "Layer".into()]
    } else {
        vec!["Type".into(), "Layer".into(), "Handle".into(), "Length".into(), "Area".into()]
    };
    let prop_norms: Vec<String> = props.iter().map(|p| norm(p)).collect();

    if combine {
        let mut counted: BTreeMap<Vec<GroupKey>, (Vec<Cell>, u64)> = BTreeMap::new();
        for m in matched {
            let cells: Vec<Cell> = prop_norms.iter().map(|k| m.get(k).cloned().unwrap_or_else(|| Cell::Text(String::new()))).collect();
            let key: Vec<GroupKey> = cells.iter().map(Cell::group_key).collect();
            let entry = counted.entry(key).or_insert_with(|| (cells, 0));
            entry.1 = entry.1.saturating_add(1);
        }
        let mut columns = vec!["Count".into()];
        columns.extend(props);
        let mut rows = Vec::with_capacity(counted.len());
        let mut numeric_cols = vec![false; columns.len()];
        numeric_cols[0] = true;
        for (_, (cells, n)) in counted {
            for (idx, cell) in cells.iter().enumerate() {
                if matches!(cell, Cell::Count(_) | Cell::Num(_)) {
                    numeric_cols[idx + 1] = true;
                }
            }
            let mut r = vec![Cell::Count(n)];
            r.extend(cells);
            rows.push(r);
        }
        (columns, rows, numeric_cols)
    } else {
        let mut rows = Vec::with_capacity(matched.len());
        let mut numeric_cols = vec![false; props.len()];
        for m in matched {
            let r: Vec<Cell> = prop_norms.iter().map(|k| m.get(k).cloned().unwrap_or_else(|| Cell::Text(String::new()))).collect();
            for (idx, cell) in r.iter().enumerate() {
                if matches!(cell, Cell::Count(_) | Cell::Num(_)) {
                    numeric_cols[idx] = true;
                }
            }
            rows.push(r);
        }
        (props, rows, numeric_cols)
    }
}

/// Execute `spec` against `d`, returning columns, typed cells, numeric column flags, and totals state.
pub(super) fn execute_query(d: &Drawing, handles: Option<&[Handle]>, exclude: Option<Handle>, spec: &DataExtractionSpec) -> Result<QueryResult> {
    let roots = collect_roots(d, handles, exclude);
    if legacy_mode(spec) {
        return run_legacy_blocks(d, &roots, spec);
    }
    run_general(d, &roots, spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_row_does_not_sum_columns_marked_non_numeric() {
        let cols = vec!["Radius".to_string(), "Qty".to_string()];
        let mut rows = vec![vec![Cell::Num(5.0), Cell::Count(2)], vec![Cell::Num(10.0), Cell::Count(3)]];
        append_totals_row(&cols, &mut rows, &[false, true]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2][0], Cell::Text("Total".into()));
        assert_eq!(rows[2][1], Cell::Count(5));
    }
}
