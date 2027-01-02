//! PURGE / -PURGE: remove unused named objects (blocks, layers, linetypes, styles, multiline
//! styles, groups) and zero-length geometry or empty text.
//!
//! The JSON form takes `{type?, names?}` and purges without asking. Typed, it asks for the type,
//! the names and whether to verify each one, as AutoCAD's -PURGE does.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, removed_roles};
use cadcraft_doc::{Block, Drawing, EntityKind, Handle, STANDARD_MLINE_STYLE};
use serde_json::{Map, Value, json};

use super::super::qselect::wildcard;
use super::super::{bad, find_command, layer, str_param};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// The post-command pass for records a command removed (PURGE, a delete, a merge): their file
/// handles are released ([`Foreign::release_handles`]), so a record made later under the same name
/// is not saved with the old one's. Undo brings both back with the drawing.
///
/// The commands that put an earlier or later drawing back (UNDO, U, REDO, MREDO) are skipped: what
/// the drawing they leave lacks, compared with the one they started from, was not removed, and the
/// handles it holds are those of that snapshot.
pub(crate) fn after_command(s: &mut Session, before: Option<&Arc<Drawing>>, uid: Option<u64>, id: &str) {
    if ["u", "undo", "redo", "mredo"].iter().any(|h| id.eq_ignore_ascii_case(h)) {
        return;
    }
    let (Some(st), Some(before)) = (s.try_state_mut(), before) else { return };
    if uid.is_some_and(|u| u != st.uid) || st.doc.foreign.handles.is_empty() || Arc::ptr_eq(before, &st.doc) {
        return;
    }
    let gone = removed_roles(before, &st.doc);
    if st.doc.foreign.handles.values().any(|k| gone.contains(k)) {
        Foreign::release_handles(&mut Arc::make_mut(&mut st.doc).foreign, |k| gone.contains(k));
    }
}

/// The named objects PURGE can remove. `USAGE` runs the same scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::cmd) enum Kind {
    Blocks,
    Dimstyles,
    Groups,
    Layers,
    Linetypes,
    MleaderStyles,
    MlineStyles,
    TableStyles,
    TextStyles,
    ZeroLength,
    EmptyText,
    /// An object type CADCraft does not have: nothing to purge.
    Absent,
    All,
}

/// Prompt keyword, JSON names (normalised: lower case, letters and digits only), kind.
const KINDS: &[(&str, &[&str], Kind)] = &[
    ("Blocks", &["blocks", "block"], Kind::Blocks),
    ("DEtailviewstyles", &["detailviewstyles"], Kind::Absent),
    ("Dimstyles", &["dimstyles", "dimstyle"], Kind::Dimstyles),
    ("Groups", &["groups", "group"], Kind::Groups),
    ("LAyers", &["layers", "layer"], Kind::Layers),
    ("LTypes", &["ltypes", "linetypes", "linetype"], Kind::Linetypes),
    ("MAterials", &["materials"], Kind::Absent),
    ("MUltileaderstyles", &["multileaderstyles", "mleaderstyles", "mleaderstyle"], Kind::MleaderStyles),
    ("Plotstyles", &["plotstyles"], Kind::Absent),
    ("SHapes", &["shapes"], Kind::Absent),
    ("textSTyles", &["textstyles", "textstyle", "styles", "style"], Kind::TextStyles),
    ("Mlinestyles", &["mlinestyles", "mlinestyle"], Kind::MlineStyles),
    ("SEctionviewstyles", &["sectionviewstyles"], Kind::Absent),
    ("Tablestyles", &["tablestyles", "tablestyle"], Kind::TableStyles),
    ("Visualstyles", &["visualstyles"], Kind::Absent),
    ("Regapps", &["regapps"], Kind::Absent),
    ("Zero-length geometry", &["zerolengthgeometry", "zerolength"], Kind::ZeroLength),
    ("Empty text objects", &["emptytextobjects", "emptytext"], Kind::EmptyText),
    ("Orphaned data", &["orphaneddata", "orphaned"], Kind::Absent),
    ("All", &["all"], Kind::All),
];

/// The named kinds `All` purges, in an order where purging one frees the next (blocks free
/// layers, layers free linetypes, dimension styles free text styles).
const ALL: &[Kind] = &[
    Kind::Blocks,
    Kind::Groups,
    Kind::Dimstyles,
    Kind::MleaderStyles,
    Kind::MlineStyles,
    Kind::TableStyles,
    Kind::Layers,
    Kind::Linetypes,
    Kind::TextStyles,
];

fn norm(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

fn kind_of(name: &str) -> Option<(&'static str, Kind)> {
    let n = norm(name);
    KINDS.iter().find(|(k, alias, _)| norm(k) == n || alias.contains(&n.as_str())).map(|(k, _, kind)| (*k, *kind))
}

/// Singular noun for messages.
fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::Blocks => "block",
        Kind::Dimstyles => "dimension style",
        Kind::Groups => "group",
        Kind::Layers => "layer",
        Kind::Linetypes => "linetype",
        Kind::MleaderStyles => "multileader style",
        Kind::MlineStyles => "multiline style",
        Kind::TableStyles => "table style",
        Kind::TextStyles => "text style",
        Kind::ZeroLength => "zero-length object",
        Kind::EmptyText => "empty text object",
        Kind::Absent | Kind::All => "object",
    }
}

fn json_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Blocks => "blocks",
        Kind::Dimstyles => "dimstyles",
        Kind::Groups => "groups",
        Kind::Layers => "layers",
        Kind::Linetypes => "linetypes",
        Kind::MleaderStyles => "mleaderstyles",
        Kind::MlineStyles => "mlinestyles",
        Kind::TableStyles => "tablestyles",
        Kind::TextStyles => "textstyles",
        Kind::ZeroLength => "zeroLength",
        Kind::EmptyText => "emptyText",
        Kind::Absent | Kind::All => "other",
    }
}

/// Most objects PURGE's scan reads, as the scan of used layers does.
const MAX_SCAN: usize = 5_000_000;

pub(in crate::cmd) fn all_entities(d: &Drawing) -> impl Iterator<Item = &std::sync::Arc<cadcraft_doc::Entity>> {
    d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()))
}

fn entities(d: &Drawing) -> impl Iterator<Item = &std::sync::Arc<cadcraft_doc::Entity>> {
    all_entities(d).take(MAX_SCAN)
}

/// Whether the scan reads the whole drawing: past its limit, what is in use can look unused.
pub(in crate::cmd) fn scan_reads_everything(d: &Drawing) -> bool {
    all_entities(d).nth(MAX_SCAN).is_none()
}

/// Whether a dimension override sets an arrowhead block.
pub(in crate::cmd) fn is_arrow_override(key: &str) -> bool {
    cadcraft_doc::DimStyle::field_name(key).is_some_and(|f| f.starts_with("arrowBlock") || f == "leaderArrowBlock")
}

/// The name a dimension override gives a style, linetype or arrowhead block. A number names one
/// too: DIMOVERRIDE keeps it as given, and the dimension is drawn with it as text.
pub(in crate::cmd) fn override_name(v: &Value) -> Option<String> {
    match v {
        Value::String(n) => Some(n.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The arrowhead block names a dimension's overrides set.
pub(in crate::cmd) fn override_arrows(dm: &cadcraft_doc::Dimension) -> impl Iterator<Item = String> + '_ {
    arrows_in(&dm.overrides)
}

/// The arrowhead block names a leader's overrides set (its DIMLDRBLK), as [`override_arrows`]
/// gives a dimension's.
pub(in crate::cmd) fn leader_override_arrows(l: &cadcraft_doc::Leader) -> impl Iterator<Item = String> + '_ {
    arrows_in(&l.overrides)
}

/// The arrowhead block names a set of dimension style overrides names.
fn arrows_in(overrides: &serde_json::Map<String, Value>) -> impl Iterator<Item = String> + '_ {
    overrides.iter().filter(|(k, _)| is_arrow_override(k)).filter_map(|(_, v)| override_name(v)).filter(|n| !n.is_empty())
}

/// Upper-case names of the blocks in use ([`used_definitions`]). Names that differ only by case
/// count as one, so none of them is unused while another is used.
pub(in crate::cmd) fn used_blocks(d: &Drawing) -> HashSet<String> {
    let used = used_definitions(d);
    d.blocks.iter().filter(|(_, b)| used.contains(&std::ptr::from_ref(*b))).map(|(key, _)| key.to_ascii_uppercase()).collect()
}

/// The arrowhead block names a dimension style sets.
pub(in crate::cmd) fn style_arrows(st: &cadcraft_doc::DimStyle) -> impl Iterator<Item = String> + use<> {
    let arrows = [&st.arrow_block, &st.arrow_block1, &st.arrow_block2, &st.leader_arrow_block];
    arrows.map(|n| n.trim().to_string()).into_iter().filter(|n| !n.is_empty())
}

/// The blocks object `e` names itself: the one it draws, and the arrowheads its overrides set.
pub(in crate::cmd) fn object_blocks(e: &cadcraft_doc::Entity) -> Vec<String> {
    let mut out: Vec<String> = super::referenced_block(e).into_iter().collect();
    match &e.kind {
        EntityKind::Dimension(dm) => out.extend(override_arrows(dm)),
        EntityKind::Leader(l) => out.extend(leader_override_arrows(l)),
        // A dimension kept as read draws, and is saved with, the block it names (#3438).
        EntityKind::Unknown(u) => out.extend(u.dimension_block().map(str::to_string)),
        _ => {}
    }
    out
}

/// The source and replacement blocks the parameters of the associative array `b` name. No item
/// needs to draw them: a replacement outside a shrunk array's item grid comes back when the array
/// grows, and the source when a replacement is reset.
pub(in crate::cmd) fn array_blocks(b: &Block) -> impl Iterator<Item = String> + '_ {
    b.array.iter().flat_map(|a| std::iter::once(&a.source).chain(a.replaced.iter().map(|r| &r.block))).cloned()
}

/// The definitions of blocks reachable from model space, the layouts and dimensions, the
/// arrowhead blocks dimension styles and dimension or leader overrides name, and the source and
/// replacement blocks an associative array's parameters name.
pub(in crate::cmd) fn used_definitions(d: &Drawing) -> HashSet<*const Arc<Block>> {
    let mut used = HashSet::new();
    let mut frontier: Vec<String> = crate::blockedit::needed(d);
    frontier.extend(d.dim_styles.iter().flat_map(style_arrows));
    for e in d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())) {
        frontier.extend(object_blocks(e));
    }
    // Each block is walked once, so this ends, cycles included.
    while let Some(n) = frontier.pop() {
        if let Some(b) = d.block(&n)
            && used.insert(std::ptr::from_ref(b))
        {
            frontier.extend(b.entities.iter().flat_map(|e| object_blocks(e)));
            frontier.extend(array_blocks(b));
        }
    }
    used
}

fn is(name: &str, list: &[&str]) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// The header's variables that name a linetype for new dimensions.
pub(in crate::cmd) const DIM_LINETYPE_VARS: [&str; 3] = ["DIMLTYPE", "DIMLTEX1", "DIMLTEX2"];

/// Whether a dimension override is one of the linetypes (DIMLTYPE, DIMLTEX1, DIMLTEX2).
pub(in crate::cmd) fn is_linetype_override(key: &str) -> bool {
    cadcraft_doc::DimStyle::field_name(key).is_some_and(|f| matches!(f, "dimLinetype" | "extLinetype1" | "extLinetype2"))
}

/// The linetypes an object names besides its own: its attributes' overrides, its dimension
/// overrides (a leader has them too), and the copy of its style a multiline keeps.
pub(in crate::cmd) fn linetypes_inside(e: &cadcraft_doc::Entity) -> Vec<String> {
    let in_overrides = |o: &serde_json::Map<String, Value>| -> Vec<String> {
        o.iter().filter(|(k, _)| is_linetype_override(k)).filter_map(|(_, v)| override_name(v)).collect()
    };
    let mut out: Vec<String> = super::object_attribs(e).iter().filter_map(|a| a.props.linetype.clone()).collect();
    match &e.kind {
        EntityKind::Dimension(dm) => out.extend(in_overrides(&dm.overrides)),
        EntityKind::Leader(l) => out.extend(in_overrides(&l.overrides)),
        // The multiline renderer trims these names before looking them up.
        EntityKind::MLine(m) => out.extend(m.def.elements.iter().map(|e| e.linetype.trim().to_string())),
        _ => {}
    }
    out
}

/// The linetypes named by objects, layers, dimension styles, the header's dimension variables
/// (new dimensions take those on) and multiline styles, and the ones
/// proxy graphics draw with (as for layers: saving names them by their index in the table).
fn linetypes_in_use(d: &Drawing) -> impl Iterator<Item = String> + '_ {
    let objects = entities(d).map(|e| e.common.linetype.clone());
    let graphics = entities(d).flat_map(|e| match &e.kind {
        EntityKind::Unknown(u) => u.graphics.iter().map(|g| g.common.linetype.clone()).collect(),
        _ => Vec::new(),
    });
    let inside = entities(d).flat_map(|e| linetypes_inside(e));
    let layers = d.layers.iter().map(|l| l.linetype.clone());
    // The dimension renderer trims these names before looking them up.
    let dims = d.dim_styles.iter().flat_map(|t| [&t.dim_linetype, &t.ext_linetype1, &t.ext_linetype2].map(|name| name.trim().to_string()));
    let mlines = d.mline_styles.iter().flat_map(|t| t.elements.iter().map(|e| e.linetype.trim().to_string()));
    // Orphaned snapshots do not protect a linetype: PURGE All can free a layer and then
    // its linetype. Removing the definition retires those saved references too.
    let saved_layers = d.layer_states.iter().flat_map(|s| s.layers.iter()).filter(|l| d.layer(&l.name).is_some()).map(|l| l.linetype.clone());
    let copies = super::super::layer::linetypes_in_copies(d);
    let dim_vars = DIM_LINETYPE_VARS.into_iter().map(|key| d.header.str(key, "").trim().to_string());
    let plot_styles = d.plot_style_tables.iter().flat_map(|t| t.styles.iter()).filter_map(|style| style.linetype.clone());
    objects.chain(graphics).chain(inside).chain(layers).chain(saved_layers).chain(copies).chain(dims).chain(mlines).chain(dim_vars).chain(plot_styles)
}

/// Names of the unused objects of a named kind, in table order. This is PURGE's scan; `USAGE`
/// reads it too, without purging anything.
pub(in crate::cmd) fn candidates(d: &Drawing, kind: Kind) -> Vec<String> {
    let lower = |it: &mut dyn Iterator<Item = String>| it.map(|n| n.to_ascii_lowercase()).collect::<HashSet<String>>();
    match kind {
        Kind::Blocks => {
            let used = used_blocks(d);
            d.blocks.keys().filter(|k| !used.contains(&k.to_ascii_uppercase())).cloned().collect()
        }
        Kind::Layers => {
            let used = layer::used_layers(d);
            let cur = d.header.str("CLAYER", "0");
            d.layers
                .iter()
                .filter(|l| !is(&l.name, &["0", "Defpoints", &cur]) && !used.contains(&l.name.to_ascii_lowercase()))
                .map(|l| l.name.clone())
                .collect()
        }
        Kind::Linetypes => {
            // If the bounded entity scan is incomplete, no definition can be proved unused.
            if !scan_reads_everything(d) {
                return Vec::new();
            }
            let used = lower(&mut linetypes_in_use(d));
            let cur = d.header.str("CELTYPE", "ByLayer");
            d.linetypes
                .iter()
                .filter(|t| !is(&t.name, &["ByBlock", "ByLayer", "Continuous", &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        Kind::TextStyles => {
            let used = lower(&mut super::super::props::text_styles_in_use(d).into_iter());
            let cur = d.header.str("TEXTSTYLE", "Standard");
            d.text_styles
                .iter()
                .filter(|t| !is(&t.name, &["Standard", &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        Kind::Dimstyles => {
            let used = lower(&mut entities(d).filter_map(|e| match &e.kind {
                EntityKind::Dimension(dm) => Some(dm.style.clone()),
                EntityKind::Tolerance(t) => Some(t.style.clone()),
                EntityKind::Leader(l) => Some(l.style.clone()),
                _ => None,
            }));
            let cur = d.header.str("DIMSTYLE", "Standard");
            d.dim_styles
                .iter()
                .filter(|t| !is(&t.name, &["Standard", &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        Kind::MleaderStyles => {
            let used = lower(&mut entities(d).filter_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m.style.clone()) } else { None }));
            let cur = d.header.str("CMLEADERSTYLE", "Standard");
            d.mleader_styles
                .iter()
                .filter(|t| !is(&t.name, &["Standard", &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        Kind::MlineStyles => {
            // If the bounded entity scan is incomplete, no style can be proved unused: the table
            // holds the only copy of a description, so a used one must not go.
            if !scan_reads_everything(d) {
                return Vec::new();
            }
            // A multiline names its style as the DXF reader matched it: trimmed.
            let used =
                lower(&mut entities(d).filter_map(|e| if let EntityKind::MLine(m) = &e.kind { Some(m.style.trim().to_string()) } else { None }));
            let cur = d.header.str("CMLSTYLE", STANDARD_MLINE_STYLE);
            d.mline_styles
                .iter()
                .filter(|t| !is(&t.name, &[STANDARD_MLINE_STYLE, &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        Kind::TableStyles => {
            let used = lower(&mut entities(d).filter_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t.style.clone()) } else { None }));
            let cur = d.header.str("CTABLESTYLE", "Standard");
            d.table_styles
                .iter()
                .filter(|t| !is(&t.name, &["Standard", &cur]) && !used.contains(&t.name.to_ascii_lowercase()))
                .map(|t| t.name.clone())
                .collect()
        }
        // Groups whose members are all gone.
        Kind::Groups => d.groups.iter().filter(|g| !g.members.iter().any(|h| d.entity(*h).is_some())).map(|g| g.name.clone()).collect(),
        Kind::ZeroLength | Kind::EmptyText | Kind::Absent | Kind::All => Vec::new(),
    }
}

fn matching(d: &Drawing, kind: Kind, names: &str) -> Vec<String> {
    let pats: Vec<&str> = names.split(',').map(str::trim).filter(|p| !p.is_empty()).take(1000).collect();
    candidates(d, kind).into_iter().filter(|n| pats.iter().any(|p| wildcard(p, n))).collect()
}

/// Run a command body directly: the purge records a single undo step.
fn call(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.into()))?;
    (spec.run)(s, p)
}

/// Remove exactly one unused linetype, checking before starting an undoable edit.
pub(in crate::cmd) fn delete_linetype(s: &mut Session, name: &str) -> Result<Value> {
    if !candidates(s.doc()?, Kind::Linetypes).iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return Err(bad("linetype", "the linetype is current, reserved, in use or does not exist"));
    }
    if !purge_one(s, Kind::Linetypes, name)? {
        return Err(bad("linetype", "linetype no longer exists"));
    }
    Ok(json!({"name":name}))
}

/// Purge one named object. `false` when it is in use after all (or gone).
fn purge_one(s: &mut Session, kind: Kind, name: &str) -> Result<bool> {
    if kind == Kind::Layers {
        return Ok(s.doc()?.layer(name).is_some() && call(s, "layer.delete", &json!({ "name": name })).is_ok());
    }
    let d = s.doc_mut()?;
    let n = name.to_string();
    let gone = match kind {
        Kind::TextStyles => return Ok(call(s, "style.delete", &json!({ "name": n })).is_ok()),
        Kind::Blocks => d.blocks.remove(name).is_some(),
        Kind::Linetypes => remove_linetype(d, name),
        Kind::Dimstyles => retain(&mut d.dim_styles, |t| &t.name, name),
        Kind::MleaderStyles => retain(&mut d.mleader_styles, |t| &t.name, name),
        Kind::MlineStyles => retain(&mut d.mline_styles, |t| &t.name, name),
        Kind::TableStyles => retain(&mut d.table_styles, |t| &t.name, name),
        Kind::Groups => retain(&mut d.groups, |g| &g.name, name),
        Kind::Layers | Kind::ZeroLength | Kind::EmptyText | Kind::Absent | Kind::All => false,
    };
    Ok(gone)
}

/// A deleted layer can later be recreated under the same name. Retire references to the
/// purged definition in its saved settings so restoring them cannot revive a missing linetype.
/// Keep the other layer properties, and make this part of the same undoable purge.
fn remove_linetype(d: &mut Drawing, name: &str) -> bool {
    if !retain(&mut d.linetypes, |t| &t.name, name) {
        return false;
    }
    for layer in d.layer_states.iter_mut().flat_map(|state| state.layers.iter_mut()) {
        if layer.linetype.eq_ignore_ascii_case(name) {
            layer.linetype = "Continuous".into();
        }
    }
    super::super::layer::rename_linetype_in_copies(d, name, "Continuous");
    true
}

fn retain<T>(v: &mut Vec<T>, name: impl Fn(&T) -> &String, n: &str) -> bool {
    let before = v.len();
    v.retain(|t| !name(t).eq_ignore_ascii_case(n));
    v.len() != before
}

/// Most passes [`purge_unused`] makes: each can free what the last one's objects used (a nested
/// block, its layer, that layer's linetype).
const MAX_PASSES: usize = 64;

/// Remove every named object drawing `d` doesn't use, as PURGE All would, nested ones included;
/// the defaults and the current ones stay. For a drawing being written (WBLOCK's), not the one
/// being edited: nothing goes through the session or its undo.
pub(in crate::cmd) fn purge_unused(d: &mut Drawing) {
    for _ in 0..MAX_PASSES {
        let mut removed = false;
        for kind in ALL {
            for name in candidates(d, *kind) {
                removed |= match kind {
                    Kind::Blocks => d.blocks.remove(&name).is_some(),
                    Kind::Layers => retain(&mut d.layers, |l| &l.name, &name),
                    Kind::TextStyles => retain(&mut d.text_styles, |t| &t.name, &name),
                    Kind::Linetypes => remove_linetype(d, &name),
                    Kind::Dimstyles => retain(&mut d.dim_styles, |t| &t.name, &name),
                    Kind::MleaderStyles => retain(&mut d.mleader_styles, |t| &t.name, &name),
                    Kind::MlineStyles => retain(&mut d.mline_styles, |t| &t.name, &name),
                    Kind::TableStyles => retain(&mut d.table_styles, |t| &t.name, &name),
                    Kind::Groups => retain(&mut d.groups, |g| &g.name, &name),
                    Kind::ZeroLength | Kind::EmptyText | Kind::Absent | Kind::All => false,
                };
            }
        }
        if !removed {
            break;
        }
    }
}

/// Model-space and layout objects with no length, or text with no characters.
fn degenerate(d: &Drawing, kind: Kind) -> Vec<Handle> {
    let zero = |e: &EntityKind| match e {
        EntityKind::Line(l) => l.a == l.b,
        EntityKind::Circle(c) => c.radius == 0.0,
        EntityKind::Arc(a) => a.radius == 0.0,
        EntityKind::LwPolyline(p) => p.vertices.first().is_some_and(|f| p.vertices.iter().all(|v| v.p == f.p)),
        EntityKind::Polyline3d(p) => p.points.first().is_some_and(|f| p.points.iter().all(|v| v == f)),
        _ => false,
    };
    let empty = |e: &EntityKind| match e {
        EntityKind::Text(t) => t.value.trim().is_empty(),
        EntityKind::MText(t) => t.contents.trim().is_empty(),
        _ => false,
    };
    d.model
        .iter()
        .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
        .filter(|e| if kind == Kind::ZeroLength { zero(&e.kind) } else { empty(&e.kind) })
        .map(|e| e.handle)
        .collect()
}

/// Purges and the messages it produced, collected for the JSON result.
#[derive(Default)]
struct Report {
    purged: Map<String, Value>,
    lines: Vec<String>,
}

impl Report {
    fn add(&mut self, kind: Kind, name: &str) {
        self.lines.push(format!("Deleting {} \"{name}\".", noun(kind)));
        if let Value::Array(a) = self.purged.entry(json_key(kind)).or_insert_with(|| Value::Array(Vec::new())) {
            a.push(json!(name));
        }
    }
    fn count(&self, kind: Kind) -> usize {
        self.purged.get(json_key(kind)).and_then(Value::as_array).map_or(0, Vec::len)
    }
    fn summary(&mut self, kind: Kind) {
        let n = self.count(kind);
        let noun = noun(kind);
        self.lines.push(match n {
            0 => format!("No unreferenced {noun}s found."),
            1 => format!("1 {noun} deleted."),
            n => format!("{n} {noun}s deleted."),
        });
    }
    fn json(self) -> Value {
        let msg = self.lines.join("\n");
        let count = |k: &str| self.purged.get(k).and_then(Value::as_array).map_or(0, Vec::len);
        json!({
            "blocks": count("blocks"), "layers": count("layers"), "linetypes": count("linetypes"),
            "purged": Value::Object(self.purged.clone()), "message": msg,
        })
    }
}

/// Purge everything matching `names` for one kind (zero-length and empty text ignore names).
fn purge_kind(s: &mut Session, kind: Kind, names: &str, r: &mut Report) -> Result<()> {
    match kind {
        Kind::All => {
            for k in ALL {
                purge_kind(s, *k, names, r)?;
            }
            return Ok(());
        }
        Kind::Absent => {
            r.lines.push("No unreferenced objects of this type found.".into());
            return Ok(());
        }
        Kind::ZeroLength | Kind::EmptyText => {
            let d = s.doc_mut()?;
            for h in degenerate(d, kind) {
                if d.remove_entity(h).is_some() {
                    r.add(kind, &h.hex());
                }
            }
        }
        Kind::Layers => {
            let mut gone = HashSet::new();
            for n in matching(s.doc()?, kind, names) {
                if s.doc()?.layer(&n).is_some() && layer::delete(s, &n).is_ok() {
                    r.add(kind, &n);
                    gone.insert(n.to_ascii_lowercase());
                }
            }
            if !gone.is_empty() {
                layer::forget_in_copies(s.doc_mut()?, |l| gone.contains(&l.to_ascii_lowercase()));
            }
        }
        _ => {
            for n in matching(s.doc()?, kind, names) {
                if purge_one(s, kind, &n)? {
                    r.add(kind, &n);
                }
            }
        }
    }
    r.summary(kind);
    Ok(())
}

pub(in crate::cmd) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let ty = match p.get("type") {
        None | Some(Value::Null) => "all",
        Some(_) => str_param(p, "type").ok_or_else(|| bad("purge", "`type` must be text"))?,
    };
    let (_, kind) = kind_of(ty).ok_or_else(|| bad("purge", format!("unknown type `{ty}`")))?;
    let names = str_param(p, "names").unwrap_or("*");
    let mut r = Report::default();
    purge_kind(s, kind, names, &mut r)?;
    s.set_selection(Vec::new());
    Ok(r.json())
}

// ---------------- -PURGE prompts ----------------

/// Keyword-only: spaces separate inputs.
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };
/// A name list: Space ends the input.
const NAME: Accept = Accept { number: true, ..Accept::TEXT };

#[derive(Default)]
enum Stage {
    #[default]
    Type,
    Names(Kind),
    Verify(Kind, String),
    /// Confirm each name: the kind being asked about, its remaining names, the kinds still to
    /// come (for All) and the name pattern.
    Confirm {
        kind: Kind,
        queue: VecDeque<String>,
        rest: VecDeque<Kind>,
        names: String,
    },
}

#[derive(Default)]
pub(in crate::cmd) struct PurgeM {
    stage: Stage,
    report: Report,
}

impl PurgeM {
    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        for l in std::mem::take(&mut self.report.lines) {
            s.echo(l);
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// Move to the next kind with candidates, echoing a summary for each finished one.
    fn next_confirm(&mut self, s: &mut Session, mut rest: VecDeque<Kind>, names: String) -> Result<Step> {
        while let Some(kind) = rest.pop_front() {
            let queue: VecDeque<String> = matching(s.doc()?, kind, &names).into();
            if queue.is_empty() {
                self.report.summary(kind);
                continue;
            }
            self.stage = Stage::Confirm { kind, queue, rest, names };
            for l in std::mem::take(&mut self.report.lines) {
                s.echo(l);
            }
            return Ok(Step::Continue);
        }
        self.finish(s)
    }
}

impl Interactive for PurgeM {
    fn name(&self) -> &'static str {
        "-PURGE"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.stage {
            Stage::Type => {
                let kws: Vec<&str> = KINDS.iter().map(|(k, _, _)| *k).collect();
                Prompt::new("Enter type of unused objects to purge", KW).kw(&kws)
            }
            Stage::Names(_) => Prompt::new("Enter name(s) to purge", NAME).quoted_names().default("*"),
            Stage::Verify(..) => Prompt::new("Verify each name to be purged?", KW).kw(&["Yes", "No"]).default("Y"),
            Stage::Confirm { kind, queue, .. } => {
                let n = queue.front().map(String::as_str).unwrap_or("");
                Prompt::new(format!("Purge {} \"{n}\"?", noun(*kind)), KW).kw(&["Yes", "No"]).default("N")
            }
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        match std::mem::take(&mut self.stage) {
            Stage::Type => {
                let Input::Keyword(k) = &i else {
                    if i == Input::Enter {
                        return Ok(Step::Done);
                    }
                    return Err(EngineError::Other("Invalid option keyword.".into()));
                };
                let Some((_, kind)) = kind_of(k) else { return Err(EngineError::Other("Invalid option keyword.".into())) };
                // Zero-length geometry, empty text and orphaned data take no names.
                match kind {
                    Kind::ZeroLength | Kind::EmptyText => {
                        purge_kind(s, kind, "*", &mut self.report)?;
                        self.finish(s)
                    }
                    Kind::Absent if k == "Orphaned data" => {
                        purge_kind(s, kind, "*", &mut self.report)?;
                        self.finish(s)
                    }
                    _ => {
                        self.stage = Stage::Names(kind);
                        Ok(Step::Continue)
                    }
                }
            }
            Stage::Names(kind) => {
                let names = match &i {
                    Input::Text(t) | Input::Keyword(t) if !t.trim().is_empty() => t.trim().to_string(),
                    _ => "*".into(),
                };
                self.stage = Stage::Verify(kind, names);
                Ok(Step::Continue)
            }
            Stage::Verify(kind, names) => match &i {
                Input::Keyword(k) if k == "No" => {
                    purge_kind(s, kind, &names, &mut self.report)?;
                    self.finish(s)
                }
                Input::Keyword(_) | Input::Enter => {
                    let rest: VecDeque<Kind> = if kind == Kind::All { ALL.iter().copied().collect() } else { VecDeque::from([kind]) };
                    self.next_confirm(s, rest, names)
                }
                _ => {
                    self.stage = Stage::Verify(kind, names);
                    Err(EngineError::Other("Enter Yes or No.".into()))
                }
            },
            Stage::Confirm { kind, mut queue, rest, names } => {
                let yes = matches!(&i, Input::Keyword(k) if k == "Yes");
                if !yes && !matches!(&i, Input::Keyword(_) | Input::Enter) {
                    self.stage = Stage::Confirm { kind, queue, rest, names };
                    return Err(EngineError::Other("Enter Yes or No.".into()));
                }
                if let Some(n) = queue.pop_front()
                    && yes
                    && purge_one(s, kind, &n)?
                {
                    self.report.add(kind, &n);
                    if let Some(l) = self.report.lines.pop() {
                        s.echo(l);
                    }
                }
                if queue.is_empty() {
                    self.report.summary(kind);
                    return self.next_confirm(s, rest, names);
                }
                self.stage = Stage::Confirm { kind, queue, rest, names };
                Ok(Step::Continue)
            }
        }
    }
}
