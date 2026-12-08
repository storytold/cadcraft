//! Named table records: their session-scoped identifiers, and the cascades that keep the drawing
//! consistent when one is created, renamed or deleted.
//!
//! Entities reference a layer by name, so renaming a layer rewrites every entity that names it, in
//! model space, every layout and every block definition. Deleting a layer deletes its objects
//! everywhere. Both are one change, not a burst of property edits: otherwise two participants
//! could interleave and leave a dangling name.

use std::collections::BTreeMap;
use std::sync::Arc;

use cadcraft_doc::{Drawing, EntityKind, Handle, Layer};
use serde::{Deserialize, Serialize};

use crate::CollabError;

/// Which named table a record belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordKind {
    /// A layer; entities, viewports and the current-layer header variable name it.
    Layer,
    /// A layout (paper space); its entities live in the layout.
    Layout,
    /// A block definition; block references name it. Blocks carry their own objects, so they
    /// travel whole ([`crate::Change::BlockCreate`]) rather than through the record registry.
    Block,
    /// A linetype; layers, entities and dimension/multiline styles name it.
    Linetype,
    /// A text style; text, dimensions, multileaders, table cell styles and complex linetypes
    /// name it.
    TextStyle,
}

/// A record identifier, unique for the session and never reused (ADR 0002).
///
/// The server allocates it the first time it sees a record's name; a rename keeps the identifier,
/// so a late operation that still names the old name can be told from a different record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RecordId(pub u64);

/// The server's map from a table record to its identifier.
#[derive(Clone, Debug, Default)]
pub struct TableRegistry {
    next: u64,
    ids: BTreeMap<(RecordKind, String), RecordId>,
    /// Names whose records are gone: an operation that still names one is stale (ADR 0002).
    tombstones: BTreeMap<(RecordKind, String), RecordId>,
}

impl TableRegistry {
    /// An empty registry; identifiers start at 1.
    pub fn new() -> Self {
        TableRegistry { next: 1, ..Default::default() }
    }

    /// The identifier of `name`, allocated on first sight.
    pub fn id(&mut self, kind: RecordKind, name: &str) -> RecordId {
        let key = (kind, name.to_ascii_lowercase());
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = RecordId(self.next);
        self.next = self.next.saturating_add(1);
        self.ids.insert(key, id);
        id
    }

    /// The identifier of `name` if the registry has seen it.
    pub fn get(&self, kind: RecordKind, name: &str) -> Option<RecordId> {
        self.ids.get(&(kind, name.to_ascii_lowercase())).copied()
    }

    /// Give every record of `drawing` an identifier, so a later operation can name it.
    pub fn reconcile(&mut self, drawing: &Drawing) {
        for layer in &drawing.layers {
            self.id(RecordKind::Layer, &layer.name);
        }
        for layout in &drawing.layouts {
            self.id(RecordKind::Layout, &layout.name);
        }
        for linetype in &drawing.linetypes {
            self.id(RecordKind::Linetype, &linetype.name);
        }
        for style in &drawing.text_styles {
            self.id(RecordKind::TextStyle, &style.name);
        }
    }

    /// Forget `name` and keep a tombstone for it.
    pub fn forget(&mut self, kind: RecordKind, name: &str) -> Option<RecordId> {
        let key = (kind, name.to_ascii_lowercase());
        let id = self.ids.remove(&key)?;
        self.tombstones.insert(key, id);
        Some(id)
    }

    /// The tombstone identifier of a deleted record, when there is one.
    pub fn tombstone(&self, kind: RecordKind, name: &str) -> Option<RecordId> {
        self.tombstones.get(&(kind, name.to_ascii_lowercase())).copied()
    }

    /// Move the identifier of `from` to `to`.
    pub fn renamed(&mut self, kind: RecordKind, from: &str, to: &str) -> RecordId {
        let id = self.id(kind, from);
        self.ids.remove(&(kind, from.to_ascii_lowercase()));
        self.ids.insert((kind, to.to_ascii_lowercase()), id);
        id
    }
}

/// Renames the server knows were renames, so a diff reports `TableRename` instead of a delete and
/// a create, and an entity whose layer name changed only because of the rename is not sent as a
/// replacement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableRenames {
    /// `(from, to)` for layers, in the drawing's own spelling.
    pub layers: Vec<(String, String)>,
    /// `(from, to)` for layouts.
    pub layouts: Vec<(String, String)>,
    /// `(from, to)` for linetypes, as the drawing spells them.
    pub linetypes: Vec<(String, String)>,
    /// `(from, to)` for text styles.
    pub text_styles: Vec<(String, String)>,
}

impl TableRenames {
    /// Whether nothing was renamed.
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty() && self.layouts.is_empty() && self.linetypes.is_empty() && self.text_styles.is_empty()
    }

    /// The new layer name for `from`, case-insensitively.
    pub fn layer(&self, from: &str) -> Option<&str> {
        self.layers.iter().find(|(old, _)| old.eq_ignore_ascii_case(from)).map(|(_, new)| new.as_str())
    }

    /// The new linetype name for `from`, case-insensitively.
    pub fn linetype(&self, from: &str) -> Option<&str> {
        self.linetypes.iter().find(|(old, _)| old.eq_ignore_ascii_case(from)).map(|(_, new)| new.as_str())
    }

    /// The new text style name for `from`, case-insensitively.
    pub fn text_style(&self, from: &str) -> Option<&str> {
        self.text_styles.iter().find(|(old, _)| old.eq_ignore_ascii_case(from)).map(|(_, new)| new.as_str())
    }
}

/// Create a layer with the standard properties.
pub fn create_layer(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    // The drawing's own spelling is authoritative: `layer.new` keeps leading and trailing spaces,
    // and the change set must name the layer exactly as the drawing does.
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a layer name cannot be empty".into()));
    }
    if drawing.layers.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Layer, name.into()));
    }
    drawing.layers.push(Layer::new(name));
    Ok(())
}

/// Rename a layer and every entity that names it, in model space, layouts and block definitions.
pub fn rename_layer(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    // As in `create_layer`, validate the trimmed name but keep the drawing's spelling.
    if to.trim().is_empty() {
        return Err(CollabError::InvalidName("a layer name cannot be empty".into()));
    }
    if drawing.layers.iter().all(|l| !l.name.eq_ignore_ascii_case(from)) {
        return Err(CollabError::NoRecord(RecordKind::Layer, from.into()));
    }
    if drawing.layers.iter().any(|l| l.name.eq_ignore_ascii_case(to) && !l.name.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::Layer, to.into()));
    }
    if let Some(layer) = drawing.layers.iter_mut().find(|l| l.name.eq_ignore_ascii_case(from)) {
        layer.name = to.into();
    }

    for store in std::iter::once(&mut drawing.model).chain(drawing.layouts.iter_mut().map(|l| &mut l.entities)) {
        let handles = handles_on_layer(store, from);
        for handle in handles {
            store.modify(handle, |e| e.common.layer = to.into());
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles = handles_on_layer(&block.entities, from);
        for handle in handles {
            block.entities.modify(handle, |e| e.common.layer = to.into());
        }
    }
    if drawing.header.str("CLAYER", "0").eq_ignore_ascii_case(from) {
        drawing.header.set_str("CLAYER", to);
    }
    rename_in_viewports(drawing, from, to);
    Ok(())
}

/// Delete a layer and every object on it, in model space, layouts and block definitions.
///
/// Layer `0` and `Defpoints` are never deleted, and neither is the current layer, as in `LAYDEL`.
pub fn delete_layer(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name == "0" || name.eq_ignore_ascii_case("Defpoints") {
        return Err(CollabError::InvalidName(format!("layer `{name}` cannot be deleted")));
    }
    if drawing.header.str("CLAYER", "0").eq_ignore_ascii_case(name) {
        return Err(CollabError::InvalidName(format!("the current layer `{name}` cannot be deleted")));
    }
    let Some(index) = drawing.layers.iter().position(|l| l.name.eq_ignore_ascii_case(name)) else {
        return Err(CollabError::NoRecord(RecordKind::Layer, name.into()));
    };
    let on_layer: Vec<Handle> = std::iter::once(&drawing.model)
        .chain(drawing.layouts.iter().map(|l| &l.entities))
        .flat_map(|store| store.iter())
        .filter(|e| e.common.layer.eq_ignore_ascii_case(name))
        .map(|e| e.handle)
        .collect();
    for handle in on_layer {
        drawing.remove_entity(handle);
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles = handles_on_layer(&block.entities, name);
        for handle in handles {
            block.entities.remove(handle);
        }
    }
    drawing.layers.remove(index);
    remove_from_viewports(drawing, name);
    Ok(())
}

/// Whether `old` differs from `new` only by the names `renames` changed.
pub(crate) fn explained_by_rename(old: &cadcraft_doc::Entity, new: &cadcraft_doc::Entity, renames: &TableRenames) -> bool {
    if old == new {
        return true;
    }
    let mut probe = old.clone();
    if let Some(to) = renames.layer(&probe.common.layer) {
        probe.common.layer = to.into();
    }
    probe == *new
}

fn handles_on_layer(store: &cadcraft_doc::EntityStore, name: &str) -> Vec<Handle> {
    store.iter().filter(|e| e.common.layer.eq_ignore_ascii_case(name)).map(|e| e.handle).collect()
}

/// Rewrite a viewport's frozen-layer and colour-override lists after a rename.
fn rename_in_viewports(drawing: &mut Drawing, from: &str, to: &str) {
    for layout in &mut drawing.layouts {
        let handles: Vec<Handle> = layout.entities.iter().filter(|e| matches!(e.kind, EntityKind::Viewport(_))).map(|e| e.handle).collect();
        for handle in handles {
            layout.entities.modify(handle, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    for name in &mut v.frozen_layers {
                        if name.eq_ignore_ascii_case(from) {
                            *name = to.into();
                        }
                    }
                    for (name, _) in &mut v.layer_colors {
                        if name.eq_ignore_ascii_case(from) {
                            *name = to.into();
                        }
                    }
                }
            });
        }
    }
}

/// Drop a deleted layer from a viewport's frozen-layer and colour-override lists.
fn remove_from_viewports(drawing: &mut Drawing, name: &str) {
    for layout in &mut drawing.layouts {
        let handles: Vec<Handle> = layout.entities.iter().filter(|e| matches!(e.kind, EntityKind::Viewport(_))).map(|e| e.handle).collect();
        for handle in handles {
            layout.entities.modify(handle, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    v.frozen_layers.retain(|n| !n.eq_ignore_ascii_case(name));
                    v.layer_colors.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
                }
            });
        }
    }
}

/// A table record whose properties are the whole value and whose identity is its name.
///
/// Layers and layouts keep bespoke change logic (their objects live in a space); linetypes and
/// text styles are plain records, so one diff loop serves both.
pub(crate) trait NamedRecord: Clone + PartialEq {
    fn name(&self) -> &str;
    fn set_name(&mut self, name: String);
}

impl NamedRecord for cadcraft_doc::Linetype {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::TextStyle {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

/// Create a linetype with no pattern; a change set that carries its properties fills it in.
pub fn create_linetype(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a linetype name cannot be empty".into()));
    }
    if drawing.linetypes.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Linetype, name.into()));
    }
    drawing.linetypes.push(cadcraft_doc::Linetype { name: name.into(), description: String::new(), pattern: Vec::new() });
    Ok(())
}

/// Rename a linetype and every reference the drawing's `RENAME` rewrites.
///
/// Mirrors `engine::cmd::props`: layers, entities' common linetype (in model space, layouts and
/// block definitions) and the participant's own `CELTYPE`. Attribute overrides and multiline
/// elements are not rewritten there either; a broader cascade has to start in the engine, so a
/// replica that rewrote more would drift from the authoritative drawing (see `adapters.md`).
pub fn rename_linetype(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    // `RENAME` stores the new name trimmed, and refuses the three built-in linetypes.
    let to = to.trim();
    if to.is_empty() {
        return Err(CollabError::InvalidName("a linetype name cannot be empty".into()));
    }
    if ["ByBlock", "ByLayer", "Continuous"].iter().any(|n| from.eq_ignore_ascii_case(n)) {
        return Err(CollabError::InvalidName(format!("linetype `{from}` cannot be renamed")));
    }
    if drawing.linetypes.iter().any(|l| l.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::Linetype, to.into()));
    }
    let record = drawing
        .linetypes
        .iter_mut()
        .find(|l| l.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::Linetype, from.into()))?;
    record.name = to.into();

    let fix = |name: &mut String| {
        if name.eq_ignore_ascii_case(from) {
            *name = to.into();
        }
    };
    drawing.layers.iter_mut().for_each(|layer| fix(&mut layer.linetype));
    if drawing.header.str("CELTYPE", "ByLayer").eq_ignore_ascii_case(from) {
        drawing.header.set_str("CELTYPE", to);
    }
    for store in std::iter::once(&mut drawing.model).chain(drawing.layouts.iter_mut().map(|l| &mut l.entities)) {
        let handles: Vec<Handle> = store.iter().filter(|e| e.common.linetype.eq_ignore_ascii_case(from)).map(|e| e.handle).collect();
        for handle in handles {
            store.modify(handle, |e| e.common.linetype = to.into());
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles: Vec<Handle> = block.entities.iter().filter(|e| e.common.linetype.eq_ignore_ascii_case(from)).map(|e| e.handle).collect();
        for handle in handles {
            block.entities.modify(handle, |e| e.common.linetype = to.into());
        }
    }
    Ok(())
}

/// Delete a linetype. The three built-in ones stay, as in `PURGE`.
///
/// The authoritative drawing only deletes a linetype nothing names (`PURGE` checks that before
/// the operation exists), so the replica removes the record and lets the next diff prove the
/// drawing still matches; refusing here would turn a valid change into a poisoned replica.
pub fn delete_linetype(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if ["ByBlock", "ByLayer", "Continuous"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return Err(CollabError::InvalidName(format!("linetype `{name}` cannot be deleted")));
    }
    // The current linetype is local, so the server's `PURGE` cannot know it named the record:
    // a replica whose `CELTYPE` still points at it falls back to the layer's, as `LAYDEL` does
    // with `CLAYER`.
    if drawing.header.str("CELTYPE", "ByLayer").eq_ignore_ascii_case(name) {
        drawing.header.set_str("CELTYPE", "ByLayer");
    }
    let before = drawing.linetypes.len();
    drawing.linetypes.retain(|l| !l.name.eq_ignore_ascii_case(name));
    if drawing.linetypes.len() == before {
        return Err(CollabError::NoRecord(RecordKind::Linetype, name.into()));
    }
    Ok(())
}

/// Create a text style with the default properties; a change set carrying properties fills them.
pub fn create_text_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a text style name cannot be empty".into()));
    }
    if drawing.text_styles.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::TextStyle, name.into()));
    }
    drawing.text_styles.push(cadcraft_doc::TextStyle { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a text style and every reference the drawing's `RENAME` rewrites.
///
/// Mirrors `engine::cmd::props::run_style_rename`: the current style, dimension, multileader and
/// table cell styles, complex linetypes' embedded-text styles, and the text of text, multiline
/// text, attribute definitions, block references' attributes, multileaders and dimensions'
/// text-style overrides. What the engine leaves alone (multiline attributes, a multileader
/// block's attributes) is left alone here too: the replica must land on the authoritative drawing,
/// not on a tidier one.
pub fn rename_text_style(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    if from.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard style cannot be renamed".into()));
    }
    if to.trim().is_empty() {
        return Err(CollabError::InvalidName("a text style name cannot be empty".into()));
    }
    if drawing.text_styles.iter().any(|s| s.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::TextStyle, to.into()));
    }
    let record = drawing
        .text_styles
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::TextStyle, from.into()))?;
    record.name = to.into();

    let fix = |name: &mut String| {
        if name.eq_ignore_ascii_case(from) {
            *name = to.into();
        }
    };
    if drawing.header.str("TEXTSTYLE", "Standard").eq_ignore_ascii_case(from) {
        drawing.header.set_str("TEXTSTYLE", to);
    }
    drawing.dim_styles.iter_mut().for_each(|style| fix(&mut style.text_style));
    drawing.mleader_styles.iter_mut().for_each(|style| fix(&mut style.text_style));
    for style in &mut drawing.table_styles {
        for cell in &mut style.cell_styles {
            fix(&mut cell.text_style);
        }
    }
    for linetype in &mut drawing.linetypes {
        for element in &mut linetype.pattern {
            if let Some(style) = &mut element.style {
                fix(style);
            }
        }
    }
    for store in std::iter::once(&mut drawing.model).chain(drawing.layouts.iter_mut().map(|l| &mut l.entities)) {
        let handles: Vec<Handle> = store.iter().filter(|e| uses_text_style(&e.kind, from)).map(|e| e.handle).collect();
        for handle in handles {
            store.modify(handle, |e| repoint_text_style(&mut e.kind, from, to));
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles: Vec<Handle> = block.entities.iter().filter(|e| uses_text_style(&e.kind, from)).map(|e| e.handle).collect();
        for handle in handles {
            block.entities.modify(handle, |e| repoint_text_style(&mut e.kind, from, to));
        }
    }
    Ok(())
}

/// Delete a text style. `Standard` stays, as in `PURGE`; the in-use check belongs to the
/// authoritative `PURGE` that produced the change, not to the replica.
pub fn delete_text_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard style cannot be deleted".into()));
    }
    let before = drawing.text_styles.len();
    drawing.text_styles.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.text_styles.len() == before {
        return Err(CollabError::NoRecord(RecordKind::TextStyle, name.into()));
    }
    Ok(())
}

/// Whether an entity's kind names `style`: the same references `RENAME` follows.
fn uses_text_style(kind: &EntityKind, style: &str) -> bool {
    let uses = |name: &str| name.eq_ignore_ascii_case(style);
    match kind {
        EntityKind::Text(text) => uses(&text.style),
        EntityKind::MText(text) => uses(&text.style),
        EntityKind::AttDef(attrib) => uses(&attrib.text.style),
        EntityKind::Insert(insert) => insert.attribs.iter().any(|a| uses(&a.text.style)),
        EntityKind::MLeader(mleader) => mleader.text.iter().any(|t| uses(&t.style)),
        EntityKind::Dimension(dimension) => dimension.overrides.iter().any(|(key, value)| is_text_style_override(key, value, style)),
        _ => false,
    }
}

/// Point one entity's text-style references at `to`, as `RENAME` does.
fn repoint_text_style(kind: &mut EntityKind, from: &str, to: &str) {
    let fix = |name: &mut String| {
        if name.eq_ignore_ascii_case(from) {
            *name = to.into();
        }
    };
    match kind {
        EntityKind::Text(text) => fix(&mut text.style),
        EntityKind::MText(text) => fix(&mut text.style),
        EntityKind::AttDef(attrib) => fix(&mut attrib.text.style),
        EntityKind::Insert(insert) => insert.attribs.iter_mut().for_each(|a| fix(&mut a.text.style)),
        EntityKind::MLeader(mleader) => mleader.text.iter_mut().for_each(|t| fix(&mut t.style)),
        // A dimension's own text style is a `DIMTXSTY` override, held as JSON.
        EntityKind::Dimension(dimension) => dimension
            .overrides
            .iter_mut()
            .filter(|(key, value)| is_text_style_override(key, value, from))
            .for_each(|(_, value)| *value = serde_json::json!(to)),
        _ => {}
    }
}

/// Whether a dimension override sets the text style to `style`.
fn is_text_style_override(key: &str, value: &serde_json::Value, style: &str) -> bool {
    cadcraft_doc::DimStyle::field_name(key) == Some("textStyle") && value.as_str().is_some_and(|name| name.eq_ignore_ascii_case(style))
}
