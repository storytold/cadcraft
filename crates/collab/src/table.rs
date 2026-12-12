//! Named table records: their session-scoped identifiers, and the cascades that keep the drawing
//! consistent when one is created, renamed or deleted.
//!
//! Entities reference a layer by name, so renaming a layer rewrites every entity that names it, in
//! model space, every layout and every block definition. Deleting a layer deletes its objects
//! everywhere. Both are one change, not a burst of property edits: otherwise two participants
//! could interleave and leave a dangling name.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadcraft_doc::{Drawing, EntityKind, Handle, Layer};
use serde::{Deserialize, Serialize};

use crate::CollabError;
use crate::change::Change;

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
    /// A dimension style; dimensions, leaders, tolerances and the current-style header variable
    /// name it.
    #[serde(rename = "dimStyle")]
    DimStyle,
    /// A multileader style; multileaders and the current-style header variable name it.
    #[serde(rename = "mleaderStyle")]
    MLeaderStyle,
    /// A table style; tables and the current-style header variable name it.
    #[serde(rename = "tableStyle")]
    TableStyle,
    /// A plot style table the drawing keeps (`.ctb`/`.stb`); a layout's page setup names it, and
    /// it shadows a built-in table of the same name.
    #[serde(rename = "plotStyle")]
    PlotStyle,
    /// An annotation scale (SCALELISTEDIT). The `CANNOSCALE` header variable names the current
    /// one, and an annotative object keeps a copy of every scale it supports rather than naming
    /// the record, so no reference follows a rename.
    Scale,
    /// A named view (the VIEW table); it may name a saved layer state to restore with it.
    View,
    /// A model space viewport configuration (VPORTS); `*Active` is the one shown and, unlike a
    /// saved configuration, `RENAME` never names it.
    Vport,
    /// A named UCS; the current UCS of a space keeps its axes when its record is deleted.
    Ucs,
    /// A saved layer state (LAYERSTATE); a named view may restore one.
    LayerState,
    /// A named group of objects; its members are handles, applied as data rather than validated.
    Group,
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
        for style in &drawing.dim_styles {
            self.id(RecordKind::DimStyle, &style.name);
        }
        for style in &drawing.mleader_styles {
            self.id(RecordKind::MLeaderStyle, &style.name);
        }
        for style in &drawing.table_styles {
            self.id(RecordKind::TableStyle, &style.name);
        }
        for table in &drawing.plot_style_tables {
            self.id(RecordKind::PlotStyle, &table.name);
        }
        for scale in &drawing.scales {
            self.id(RecordKind::Scale, &scale.name);
        }
        for view in &drawing.views {
            self.id(RecordKind::View, &view.name);
        }
        for config in &drawing.vports {
            self.id(RecordKind::Vport, &config.name);
        }
        for ucs in &drawing.ucss {
            self.id(RecordKind::Ucs, &ucs.name);
        }
        for state in &drawing.layer_states {
            self.id(RecordKind::LayerState, &state.name);
        }
        for group in &drawing.groups {
            self.id(RecordKind::Group, &group.name);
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

    /// Advance the identifiers by a change set applied elsewhere — the relay's tail, or this
    /// window's own submission. A rename moves the record's identity, a delete turns it into a
    /// tombstone, and a create keeps the identifier the set carries, so an operation that names
    /// one record can be told from one that names another with the same name later (ADR 0002).
    pub fn follow(&mut self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::TableCreate { kind, id, name, .. } => {
                    let key = (*kind, name.to_ascii_lowercase());
                    self.ids.entry(key).or_insert(*id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                Change::TableRename { kind, id, from, to } => {
                    self.ids.remove(&(*kind, from.to_ascii_lowercase()));
                    self.ids.insert((*kind, to.to_ascii_lowercase()), *id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                Change::TableDelete { kind, id, name } => {
                    let key = (*kind, name.to_ascii_lowercase());
                    self.ids.remove(&key);
                    self.tombstones.insert(key, *id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                Change::LayoutCreate { id, name, .. } => {
                    self.ids.entry((RecordKind::Layout, name.to_ascii_lowercase())).or_insert(*id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                Change::LayoutRename { id, from, to } => {
                    self.ids.remove(&(RecordKind::Layout, from.to_ascii_lowercase()));
                    self.ids.insert((RecordKind::Layout, to.to_ascii_lowercase()), *id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                Change::LayoutDelete { id, name } => {
                    let key = (RecordKind::Layout, name.to_ascii_lowercase());
                    self.ids.remove(&key);
                    self.tombstones.insert(key, *id);
                    self.next = self.next.max(id.0.saturating_add(1));
                }
                _ => {}
            }
        }
    }

    /// Tombstone every record this map knows that `drawing` no longer holds, so a record later
    /// created under the same name gets an identity of its own. A record the relay renamed is
    /// known by its old name only until [`TableRegistry::follow`] moves it; its old name staying
    /// a tombstone is what tells a late operation from a new record (ADR 0002).
    pub fn prune(&mut self, drawing: &Drawing) {
        let mut live: BTreeSet<(RecordKind, String)> = BTreeSet::new();
        for layer in &drawing.layers {
            live.insert((RecordKind::Layer, layer.name.to_ascii_lowercase()));
        }
        for layout in &drawing.layouts {
            live.insert((RecordKind::Layout, layout.name.to_ascii_lowercase()));
        }
        for linetype in &drawing.linetypes {
            live.insert((RecordKind::Linetype, linetype.name.to_ascii_lowercase()));
        }
        for style in &drawing.text_styles {
            live.insert((RecordKind::TextStyle, style.name.to_ascii_lowercase()));
        }
        for style in &drawing.dim_styles {
            live.insert((RecordKind::DimStyle, style.name.to_ascii_lowercase()));
        }
        for style in &drawing.mleader_styles {
            live.insert((RecordKind::MLeaderStyle, style.name.to_ascii_lowercase()));
        }
        for style in &drawing.table_styles {
            live.insert((RecordKind::TableStyle, style.name.to_ascii_lowercase()));
        }
        for table in &drawing.plot_style_tables {
            live.insert((RecordKind::PlotStyle, table.name.to_ascii_lowercase()));
        }
        for scale in &drawing.scales {
            live.insert((RecordKind::Scale, scale.name.to_ascii_lowercase()));
        }
        for view in &drawing.views {
            live.insert((RecordKind::View, view.name.to_ascii_lowercase()));
        }
        for config in &drawing.vports {
            live.insert((RecordKind::Vport, config.name.to_ascii_lowercase()));
        }
        for ucs in &drawing.ucss {
            live.insert((RecordKind::Ucs, ucs.name.to_ascii_lowercase()));
        }
        for state in &drawing.layer_states {
            live.insert((RecordKind::LayerState, state.name.to_ascii_lowercase()));
        }
        for group in &drawing.groups {
            live.insert((RecordKind::Group, group.name.to_ascii_lowercase()));
        }
        let stale: Vec<(RecordKind, String)> = self.ids.keys().filter(|key| !live.contains(*key)).cloned().collect();
        for key in stale {
            if let Some(id) = self.ids.remove(&key) {
                self.tombstones.insert(key, id);
            }
        }
    }
}

pub use cadcraft_doc::TableRenames;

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
    let mut gone: BTreeSet<Handle> = on_layer.iter().copied().collect();
    for handle in on_layer {
        drawing.remove_entity(handle);
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles = handles_on_layer(&block.entities, name);
        gone.extend(handles.iter().copied());
        for handle in handles {
            block.entities.remove(handle);
        }
    }
    drawing.layers.remove(index);
    remove_from_viewports(drawing, name);
    // A record's objects go with it, and so does every reference to them: an association, a
    // hatch source, a viewport clip, a constraint or a group member that named a removed handle
    // is a dangling reference, whatever its position in the drawing (the cascade is by identity).
    prune_references(drawing, &gone);
    Ok(())
}

/// Drop every reference to the removed `gone` objects across the drawing: groups lose the
/// members and disappear when none are left (as the engine prunes them), constraints and their
/// bars lose what named a removed object, and associative dimensions, hatches and viewport clips
/// stop pointing at one.
pub(crate) fn prune_references(drawing: &mut Drawing, gone: &BTreeSet<Handle>) {
    if gone.is_empty() {
        return;
    }
    drawing.groups.retain_mut(|group| {
        group.members.retain(|handle| !gone.contains(handle));
        !group.members.is_empty()
    });
    drawing.constraints.retain(|constraint| constraint.refs.iter().all(|reference| !gone.contains(&reference.handle)));
    drawing.parametric.settings.bar_exceptions.retain(|handle| !gone.contains(handle));
    drawing.parametric.settings.dim_exceptions.retain(|handle| !gone.contains(handle));
    let handles: Vec<Handle> = drawing.model.iter().filter(|entity| refers_to(entity, gone)).map(|entity| entity.handle).collect();
    for handle in handles {
        drawing.model.modify(handle, |entity| drop_references(entity, gone));
    }
    for layout in &mut drawing.layouts {
        let handles: Vec<Handle> = layout.entities.iter().filter(|entity| refers_to(entity, gone)).map(|entity| entity.handle).collect();
        for handle in handles {
            layout.entities.modify(handle, |entity| drop_references(entity, gone));
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles: Vec<Handle> = block.entities.iter().filter(|entity| refers_to(entity, gone)).map(|entity| entity.handle).collect();
        for handle in handles {
            block.entities.modify(handle, |entity| drop_references(entity, gone));
        }
    }
}

/// Whether `entity` names one of the removed handles.
fn refers_to(entity: &cadcraft_doc::Entity, gone: &BTreeSet<Handle>) -> bool {
    match &entity.kind {
        EntityKind::Dimension(dim) => dim.assoc.iter().any(|assoc| {
            gone.contains(&assoc.handle)
                || matches!(&assoc.snap, cadcraft_doc::AssocSnap::Intersection { other } if gone.contains(other))
        }),
        EntityKind::Hatch(hatch) => hatch.loops.iter().any(|loop_| loop_.sources.iter().any(|handle| gone.contains(handle))),
        EntityKind::Viewport(viewport) => viewport.clip.is_some_and(|handle| gone.contains(&handle)),
        _ => false,
    }
}

/// Remove the references [`refers_to`] found.
fn drop_references(entity: &mut cadcraft_doc::Entity, gone: &BTreeSet<Handle>) {
    match &mut entity.kind {
        EntityKind::Dimension(dim) => dim.assoc.retain(|assoc| {
            !gone.contains(&assoc.handle)
                && !matches!(&assoc.snap, cadcraft_doc::AssocSnap::Intersection { other } if gone.contains(other))
        }),
        EntityKind::Hatch(hatch) => {
            for loop_ in &mut hatch.loops {
                loop_.sources.retain(|handle| !gone.contains(handle));
            }
        }
        EntityKind::Viewport(viewport) => {
            if viewport.clip.is_some_and(|handle| gone.contains(&handle)) {
                viewport.clip = None;
            }
        }
        _ => {}
    }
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
/// Layers and layouts keep bespoke change logic (their objects live in a space); linetypes, text
/// styles and the dimension, multileader and table styles are plain records, so one diff loop
/// serves them all.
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

impl NamedRecord for cadcraft_doc::DimStyle {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::MLeaderStyle {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::TableStyle {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::PlotStyleTable {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::AnnoScale {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::NamedView {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::VportConfig {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::Ucs {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::LayerState {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

impl NamedRecord for cadcraft_doc::Group {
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

/// A name `-DIMSTYLE` accepts for a dimension style: trimmed, not empty, at most 255 characters,
/// no `<>/\":;?*|,=~`. Mirrors `engine::cmd::dimstyle_cli::usable_dim_style_name`.
fn valid_dim_style_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty() || name.len() > 255 || name.contains(['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`', '~']))
}

/// A name `RENAME` accepts for a multileader or table style: trimmed, not empty, at most 255
/// characters, no leading `*`, no `<>/\":;?*|,=`. Mirrors `engine::cmd::props::rename::valid_name`.
fn valid_named_style(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty()
        || name.len() > 255
        || name.starts_with('*')
        || name.contains(['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`']))
}

/// Create a dimension style with the default properties; a change set carrying properties fills
/// them in, as `dimstyle.saveas` does against the current style.
pub fn create_dim_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a dimension style name cannot be empty".into()));
    }
    if drawing.dim_styles.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::DimStyle, name.into()));
    }
    drawing.dim_styles.push(cadcraft_doc::DimStyle { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a dimension style and every reference the drawing's `dimstyle.rename` rewrites.
///
/// That command repoints dimensions, leaders and tolerances in model space and the layouts, and
/// dimensions and leaders — but not tolerances — inside block definitions; the replica mirrors
/// that exactly, so it lands on the authoritative drawing rather than a tidier one. Widening the
/// cascade starts in the engine, as in `rename_text_style`.
pub fn rename_dim_style(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    if from.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard dimension style cannot be renamed".into()));
    }
    if !valid_dim_style_name(to) {
        return Err(CollabError::InvalidName(format!("`{}` is not a valid dimension style name", to.trim())));
    }
    let to = to.trim();
    if drawing.dim_styles.iter().any(|s| s.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::DimStyle, to.into()));
    }
    let record = drawing
        .dim_styles
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::DimStyle, from.into()))?;
    record.name = to.into();

    if drawing.header.str("DIMSTYLE", "Standard").eq_ignore_ascii_case(from) {
        drawing.header.set_str("DIMSTYLE", to);
    }
    for store in std::iter::once(&mut drawing.model).chain(drawing.layouts.iter_mut().map(|l| &mut l.entities)) {
        let handles: Vec<Handle> = store.iter().filter(|e| uses_dim_style(&e.kind, from)).map(|e| e.handle).collect();
        for handle in handles {
            store.modify(handle, |e| repoint_dim_style(&mut e.kind, from, to));
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let handles: Vec<Handle> = block.entities.iter().filter(|e| uses_dim_style_in_block(&e.kind, from)).map(|e| e.handle).collect();
        for handle in handles {
            block.entities.modify(handle, |e| repoint_dim_style_in_block(&mut e.kind, from, to));
        }
    }
    Ok(())
}

/// Delete a dimension style. `Standard` stays, as in `PURGE`; the in-use check belongs to the
/// authoritative command that produced the change, not to the replica.
pub fn delete_dim_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard dimension style cannot be deleted".into()));
    }
    let before = drawing.dim_styles.len();
    drawing.dim_styles.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.dim_styles.len() == before {
        return Err(CollabError::NoRecord(RecordKind::DimStyle, name.into()));
    }
    Ok(())
}

/// Create a multileader style with the default properties; a change set carrying properties
/// fills them in.
pub fn create_mleader_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a multileader style name cannot be empty".into()));
    }
    if drawing.mleader_styles.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::MLeaderStyle, name.into()));
    }
    drawing.mleader_styles.push(cadcraft_doc::MLeaderStyle { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a multileader style: the current-style header variable and every multileader, in model
/// space, the layouts and block definitions, as `RENAME` does.
pub fn rename_mleader_style(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    if from.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard multileader style cannot be renamed".into()));
    }
    if !valid_named_style(to) {
        return Err(CollabError::InvalidName(format!("`{}` is not a valid multileader style name", to.trim())));
    }
    let to = to.trim();
    if drawing.mleader_styles.iter().any(|s| s.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::MLeaderStyle, to.into()));
    }
    let record = drawing
        .mleader_styles
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::MLeaderStyle, from.into()))?;
    record.name = to.into();

    if drawing.header.str("CMLEADERSTYLE", "Standard").eq_ignore_ascii_case(from) {
        drawing.header.set_str("CMLEADERSTYLE", to);
    }
    repoint_entities(drawing, &|kind| uses_mleader_style(kind, from), &|kind| repoint_mleader_style(kind, from, to));
    Ok(())
}

/// Delete a multileader style. `Standard` stays; the in-use check belongs to `PURGE`.
pub fn delete_mleader_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard multileader style cannot be deleted".into()));
    }
    let before = drawing.mleader_styles.len();
    drawing.mleader_styles.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.mleader_styles.len() == before {
        return Err(CollabError::NoRecord(RecordKind::MLeaderStyle, name.into()));
    }
    Ok(())
}

/// Create a table style with the default properties; a change set carrying properties fills them
/// in.
pub fn create_table_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a table style name cannot be empty".into()));
    }
    if drawing.table_styles.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::TableStyle, name.into()));
    }
    drawing.table_styles.push(cadcraft_doc::TableStyle { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a table style: the current-style header variable and every table, in model space, the
/// layouts and block definitions, as `RENAME` does.
pub fn rename_table_style(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    if from.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard table style cannot be renamed".into()));
    }
    if !valid_named_style(to) {
        return Err(CollabError::InvalidName(format!("`{}` is not a valid table style name", to.trim())));
    }
    let to = to.trim();
    if drawing.table_styles.iter().any(|s| s.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::TableStyle, to.into()));
    }
    let record = drawing
        .table_styles
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::TableStyle, from.into()))?;
    record.name = to.into();

    if drawing.header.str("CTABLESTYLE", "Standard").eq_ignore_ascii_case(from) {
        drawing.header.set_str("CTABLESTYLE", to);
    }
    repoint_entities(drawing, &|kind| uses_table_style(kind, from), &|kind| repoint_table_style(kind, from, to));
    Ok(())
}

/// Delete a table style. `Standard` stays; the in-use check belongs to `PURGE`.
pub fn delete_table_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.eq_ignore_ascii_case("Standard") {
        return Err(CollabError::InvalidName("the Standard table style cannot be deleted".into()));
    }
    let before = drawing.table_styles.len();
    drawing.table_styles.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.table_styles.len() == before {
        return Err(CollabError::NoRecord(RecordKind::TableStyle, name.into()));
    }
    Ok(())
}

/// Create a plot style table with the default properties; a change set carrying properties fills
/// them in, as `STYLESMANAGER new` does.
pub fn create_plot_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a plot style table name cannot be empty".into()));
    }
    if drawing.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::PlotStyle, name.into()));
    }
    drawing.plot_style_tables.push(cadcraft_doc::PlotStyleTable { name: name.into(), ..Default::default() });
    Ok(())
}

/// Delete a plot style table the drawing keeps.
///
/// A built-in table of the same name is not a record of the drawing (`STYLESMANAGER` cannot delete
/// it either), so only a stored table is removed and the built-in shows through again. Layouts
/// keep the name in their page setup, as they do after the engine's own delete: the next plot
/// falls back to the built-in table or to the object's properties.
pub fn delete_plot_style(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.plot_style_tables.len();
    drawing.plot_style_tables.retain(|t| !t.name.eq_ignore_ascii_case(name));
    if drawing.plot_style_tables.len() == before {
        return Err(CollabError::NoRecord(RecordKind::PlotStyle, name.into()));
    }
    Ok(())
}

/// Create an annotation scale; a change set carrying properties fills in its ratio.
///
/// `SCALELISTEDIT add` accepts a trimmed name of 1 to 255 characters and positive units, refuses a
/// name the list already holds in any case, and stops at [`cadcraft_doc::MAX_SCALES`].
pub fn create_scale(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() || name.chars().count() > 255 {
        return Err(CollabError::InvalidName("a scale name has 1 to 255 characters".into()));
    }
    if drawing.scales.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Scale, name.into()));
    }
    if drawing.scales.len() >= cadcraft_doc::MAX_SCALES {
        return Err(CollabError::InvalidName("the scale list is full".into()));
    }
    drawing.scales.push(cadcraft_doc::AnnoScale::new(name, 1.0, 1.0));
    Ok(())
}

/// Delete an annotation scale.
///
/// `SCALELISTEDIT delete` refuses the current scale and any scale an annotative object supports,
/// so the authoritative drawing deletes only a spare one; refusing here would turn a valid change
/// into a poisoned replica. The header that names the current scale travels as a `HeaderSet`
/// before the deletions of the same set, so this fallback fires only when a replica was behind: it
/// drops back to 1:1 rather than leaving `CANNOSCALE` naming a scale the list no longer has. An
/// object that still carries a copy of the scale keeps it until its own replacement arrives.
pub fn delete_scale(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if drawing.header.str("CANNOSCALE", "1:1").eq_ignore_ascii_case(name) {
        let unit = cadcraft_doc::AnnoScale::unit();
        drawing.header.set_str("CANNOSCALE", &unit.name);
    }
    let before = drawing.scales.len();
    drawing.scales.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.scales.len() == before {
        return Err(CollabError::NoRecord(RecordKind::Scale, name.into()));
    }
    Ok(())
}

/// A name `RENAME` accepts for a view or a UCS: trimmed, not empty, at most 255 bytes, no leading
/// `*`, no `<>/\":;?*|,=``. Mirrors `engine::cmd::props::rename::valid_name`.
fn valid_rename_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty()
        || name.len() > 255
        || name.starts_with('*')
        || name.contains(['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`']))
}

/// A viewport configuration name: as `RENAME`, counted in characters as `-VPORTS` does.
fn valid_vport_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty()
        || name.chars().count() > 255
        || name.starts_with('*')
        || name.contains(['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`']))
}

/// A group name `GROUPEDIT rename` accepts: as `RENAME`, and no control character.
fn valid_group_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty() || name.len() > 255 || name.starts_with('*') || name.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c)))
}

/// A layer state name: as `LAYERSTATE`, which allows a leading `*` (a view's snapshot is one).
fn valid_layer_state_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty() || name.len() > 255 || name.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c)))
}

/// Create a named view with the default area; a change set carrying properties fills it in.
pub fn create_view(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a view name cannot be empty".into()));
    }
    if drawing.views.iter().any(|v| v.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::View, name.into()));
    }
    drawing.views.push(cadcraft_doc::NamedView { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a named view; `RENAME` changes the name alone, so the replica does too.
pub fn rename_view(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    let to = to.trim();
    if !valid_rename_name(to) {
        return Err(CollabError::InvalidName(format!("`{to}` is not a valid view name")));
    }
    if drawing.views.iter().any(|v| v.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::View, to.into()));
    }
    let view =
        drawing.views.iter_mut().find(|v| v.name.eq_ignore_ascii_case(from)).ok_or_else(|| CollabError::NoRecord(RecordKind::View, from.into()))?;
    view.name = to.into();
    Ok(())
}

/// Delete a named view. Its snapshots are layer states and their deletion is its own change.
pub fn delete_view(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.views.len();
    drawing.views.retain(|v| !v.name.eq_ignore_ascii_case(name));
    if drawing.views.len() == before {
        return Err(CollabError::NoRecord(RecordKind::View, name.into()));
    }
    Ok(())
}

/// Create a saved viewport configuration; a change set carrying properties fills its tiles in.
pub fn create_vport(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a viewport configuration name cannot be empty".into()));
    }
    if drawing.vports.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Vport, name.into()));
    }
    // `*Active` is a record too: splitting a viewport creates it with no command behind it.
    drawing.vports.push(cadcraft_doc::VportConfig { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a saved viewport configuration; the one shown (`*Active`) is not a saved name.
pub fn rename_vport(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    if from.eq_ignore_ascii_case(cadcraft_doc::VportConfig::ACTIVE) {
        return Err(CollabError::InvalidName("the shown viewport configuration is not renamed".into()));
    }
    let to = to.trim();
    if !valid_vport_name(to) {
        return Err(CollabError::InvalidName(format!("`{to}` is not a valid viewport configuration name")));
    }
    if drawing.vports.iter().any(|c| !c.is_active() && c.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::Vport, to.into()));
    }
    let config = drawing
        .vports
        .iter_mut()
        .find(|c| !c.is_active() && c.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::Vport, from.into()))?;
    config.name = to.into();
    Ok(())
}

/// Delete a viewport configuration. `*Active` is removed when the drawing no longer holds it,
/// which the diff decides; `-VPORTS delete` only ever removes a saved one.
pub fn delete_vport(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.vports.len();
    drawing.vports.retain(|c| !c.name.eq_ignore_ascii_case(name));
    if drawing.vports.len() == before {
        return Err(CollabError::NoRecord(RecordKind::Vport, name.into()));
    }
    Ok(())
}

/// Create a named UCS with the world axes; a change set carrying properties fills them in.
pub fn create_ucs(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a UCS name cannot be empty".into()));
    }
    if drawing.ucss.iter().any(|u| u.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Ucs, name.into()));
    }
    drawing.ucss.push(cadcraft_doc::Ucs {
        name: name.into(),
        origin: cadcraft_doc::geom::Vec3::ZERO,
        x_axis: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0),
        y_axis: cadcraft_doc::geom::Vec3::new(0.0, 1.0, 0.0),
    });
    Ok(())
}

/// Rename a named UCS; `RENAME` changes the name alone, so the replica does too.
pub fn rename_ucs(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    let to = to.trim();
    if !valid_rename_name(to) {
        return Err(CollabError::InvalidName(format!("`{to}` is not a valid UCS name")));
    }
    if drawing.ucss.iter().any(|u| u.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::Ucs, to.into()));
    }
    let ucs =
        drawing.ucss.iter_mut().find(|u| u.name.eq_ignore_ascii_case(from)).ok_or_else(|| CollabError::NoRecord(RecordKind::Ucs, from.into()))?;
    ucs.name = to.into();
    Ok(())
}

/// Delete a named UCS.
///
/// The current frame keeps its axes and loses the name in the engine; here the header and the
/// layout's own frame travel as their own changes, while the UCS Previous histories are never
/// written to a file and have no change of their own, so their stale names are cleared here.
pub fn delete_ucs(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.ucss.len();
    drawing.ucss.retain(|u| !u.name.eq_ignore_ascii_case(name));
    if drawing.ucss.len() == before {
        return Err(CollabError::NoRecord(RecordKind::Ucs, name.into()));
    }
    let stale = |u: &cadcraft_doc::Ucs| u.name.eq_ignore_ascii_case(name);
    drawing.ucs_previous.iter_mut().for_each(|u| {
        if stale(u) {
            u.name.clear()
        }
    });
    for layout in &mut drawing.layouts {
        layout.ucs_previous.iter_mut().for_each(|u| {
            if stale(u) {
                u.name.clear()
            }
        });
    }
    Ok(())
}

/// Create a saved layer state with no layers; a change set carrying properties fills the snapshot.
pub fn create_layer_state(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a layer state name cannot be empty".into()));
    }
    if drawing.layer_states.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::LayerState, name.into()));
    }
    drawing.layer_states.push(cadcraft_doc::LayerState { name: name.into(), ..Default::default() });
    Ok(())
}

/// Rename a saved layer state; `LAYERSTATE` refuses a name any state already holds, its own case
/// included, and a rename carries only the name.
pub fn rename_layer_state(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    let to = to.trim();
    if !valid_layer_state_name(to) {
        return Err(CollabError::InvalidName(format!("`{to}` is not a valid layer state name")));
    }
    if drawing.layer_states.iter().any(|s| s.name.eq_ignore_ascii_case(to)) {
        return Err(CollabError::DuplicateName(RecordKind::LayerState, to.into()));
    }
    let state = drawing
        .layer_states
        .iter_mut()
        .find(|s| s.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| CollabError::NoRecord(RecordKind::LayerState, from.into()))?;
    state.name = to.into();
    Ok(())
}

/// Delete a saved layer state; a view that still names it shows its snapshot missing.
pub fn delete_layer_state(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.layer_states.len();
    drawing.layer_states.retain(|s| !s.name.eq_ignore_ascii_case(name));
    if drawing.layer_states.len() == before {
        return Err(CollabError::NoRecord(RecordKind::LayerState, name.into()));
    }
    Ok(())
}

/// Create a group with no objects; a change set carrying properties fills its members in.
pub fn create_group(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    if name.trim().is_empty() {
        return Err(CollabError::InvalidName("a group name cannot be empty".into()));
    }
    if drawing.groups.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
        return Err(CollabError::DuplicateName(RecordKind::Group, name.into()));
    }
    // An unnamed group is called `*A1` and up; `GROUPEDIT rename` only refuses a leading `*` for
    // a new name, not for recreating a whole record.
    drawing.groups.push(cadcraft_doc::Group { name: name.into(), description: String::new(), selectable: true, members: Vec::new() });
    Ok(())
}

/// Rename a group; its objects stay, as in `GROUPEDIT rename`.
pub fn rename_group(drawing: &mut Drawing, from: &str, to: &str) -> Result<(), CollabError> {
    let to = to.trim();
    if !valid_group_name(to) {
        return Err(CollabError::InvalidName(format!("`{to}` is not a valid group name")));
    }
    if drawing.groups.iter().any(|g| g.name.eq_ignore_ascii_case(to) && !to.eq_ignore_ascii_case(from)) {
        return Err(CollabError::DuplicateName(RecordKind::Group, to.into()));
    }
    let group =
        drawing.groups.iter_mut().find(|g| g.name.eq_ignore_ascii_case(from)).ok_or_else(|| CollabError::NoRecord(RecordKind::Group, from.into()))?;
    group.name = to.into();
    Ok(())
}

/// Delete a group; its objects stay.
pub fn delete_group(drawing: &mut Drawing, name: &str) -> Result<(), CollabError> {
    let before = drawing.groups.len();
    drawing.groups.retain(|g| !g.name.eq_ignore_ascii_case(name));
    if drawing.groups.len() == before {
        return Err(CollabError::NoRecord(RecordKind::Group, name.into()));
    }
    Ok(())
}

/// Repoint every entity the predicate selects, in model space, the layouts and block definitions.
fn repoint_entities(drawing: &mut Drawing, uses: &dyn Fn(&EntityKind) -> bool, fix: &dyn Fn(&mut EntityKind)) {
    for store in std::iter::once(&mut drawing.model).chain(drawing.layouts.iter_mut().map(|l| &mut l.entities)) {
        let handles: Vec<Handle> = store.iter().filter(|e| uses(&e.kind)).map(|e| e.handle).collect();
        for handle in handles {
            store.modify(handle, |e| fix(&mut e.kind));
        }
    }
    for block in drawing.blocks.values_mut() {
        let block = Arc::make_mut(block);
        let selected: Vec<Handle> = block.entities.iter().filter(|e| uses(&e.kind)).map(|e| e.handle).collect();
        for handle in selected {
            block.entities.modify(handle, |e| fix(&mut e.kind));
        }
    }
}

/// Whether a dimension, leader or tolerance names `style`.
fn uses_dim_style(kind: &EntityKind, style: &str) -> bool {
    let uses = |name: &str| name.eq_ignore_ascii_case(style);
    match kind {
        EntityKind::Dimension(dimension) => uses(&dimension.style),
        EntityKind::Leader(leader) => uses(&leader.style),
        EntityKind::Tolerance(tolerance) => uses(&tolerance.style),
        _ => false,
    }
}

/// Whether a block entity names `style` as `dimstyle.rename` sees it: dimensions and leaders, not
/// tolerances.
fn uses_dim_style_in_block(kind: &EntityKind, style: &str) -> bool {
    match kind {
        EntityKind::Dimension(_) | EntityKind::Leader(_) => uses_dim_style(kind, style),
        _ => false,
    }
}

/// Point a dimension, leader or tolerance's dimension-style reference at `to`.
fn repoint_dim_style(kind: &mut EntityKind, from: &str, to: &str) {
    let fix = |name: &mut String| {
        if name.eq_ignore_ascii_case(from) {
            *name = to.into();
        }
    };
    match kind {
        EntityKind::Dimension(dimension) => fix(&mut dimension.style),
        EntityKind::Leader(leader) => fix(&mut leader.style),
        EntityKind::Tolerance(tolerance) => fix(&mut tolerance.style),
        _ => {}
    }
}

/// Point a block dimension or leader at `to`, leaving a tolerance as the engine leaves it.
fn repoint_dim_style_in_block(kind: &mut EntityKind, from: &str, to: &str) {
    match kind {
        EntityKind::Dimension(_) | EntityKind::Leader(_) => repoint_dim_style(kind, from, to),
        _ => {}
    }
}

/// Whether a multileader names `style`.
fn uses_mleader_style(kind: &EntityKind, style: &str) -> bool {
    matches!(kind, EntityKind::MLeader(mleader) if mleader.style.eq_ignore_ascii_case(style))
}

/// Point a multileader's style reference at `to`.
fn repoint_mleader_style(kind: &mut EntityKind, from: &str, to: &str) {
    if let EntityKind::MLeader(mleader) = kind
        && mleader.style.eq_ignore_ascii_case(from)
    {
        mleader.style = to.into();
    }
}

/// Whether a table names `style`.
fn uses_table_style(kind: &EntityKind, style: &str) -> bool {
    matches!(kind, EntityKind::Table(table) if table.style.eq_ignore_ascii_case(style))
}

/// Point a table's style reference at `to`.
fn repoint_table_style(kind: &mut EntityKind, from: &str, to: &str) {
    if let EntityKind::Table(table) = kind
        && table.style.eq_ignore_ascii_case(from)
    {
        table.style = to.into();
    }
}
