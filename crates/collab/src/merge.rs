//! Joining a session with this window's own changes: apply them to the replica by identity.
//!
//! A window that opens a shared room has a drawing the relay has never seen. It differs from the
//! file the room started from by local edits, which are the delta a diff from that file reports.
//! The relay's history cannot be applied to the edited drawing — a peer's new object may hold the
//! same handle this window gave its own, and its layer may carry the same name — so the join
//! applies the history to the file and then this module puts the local delta on top:
//!
//! - A local object whose handle the history took is a *different* object: it gets a fresh handle,
//!   and the anchors, constraints, groups and array edits that name it follow.
//! - A local record that names a record the history already has is that record: its properties
//!   are written as an update, not a second create.
//! - A change that no longer fits (the peer deleted the object or the record it names) is left
//!   out; a change that fits is applied as every remote change is, through [`crate::apply`].
//! - The history's named records are followed by identity: a local object on a layer the history
//!   renamed lands on the new name, and one on a layer the history deleted goes with it, as the
//!   layer's own cascade would have taken it. An anchor, a constraint or a group member the
//!   history deleted is dropped rather than applied as a dangling reference; a local entity
//!   anchored to a removed object keeps its place in the window's own draw order.
//!
//! The result is the drawing the window shows after the join. The replica stays the history the
//! relay handed out, so the first tick reports the local delta and it reaches the peers.

use std::collections::{BTreeMap, BTreeSet};

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Space};

use crate::CollabError;
use crate::change::{Anchor, Change};
use crate::table::RecordKind;

/// Apply this window's pre-join changes to the replica, on top of `history`.
///
/// Handles the replica's history already took are reassigned within `local`; every change that
/// still fits is applied in order. An error is the change set's own: a malformed record or an
/// entity that names a layer neither the locally created tables nor the merged drawing has.
pub fn merge_local(drawing: &mut Drawing, history: &[Change], local: &[Change]) -> Result<(), CollabError> {
    let tables = Tables::of(history);
    let remap = reassigned_handles(drawing, local);
    let local: Vec<Change> = local.iter().map(|change| rewritten(change, &remap)).collect();
    // Objects and tables this window creates are not in `drawing` yet, but an anchor, a constraint
    // or a group may name them: they are part of the merge, not dangling references.
    let mut created: BTreeSet<Handle> = BTreeSet::new();
    let mut tables_created: BTreeMap<RecordKind, BTreeSet<String>> = BTreeMap::new();
    for change in &local {
        match change {
            Change::EntityCreate { handle, .. } => {
                created.insert(*handle);
            }
            Change::BlockCreate { entities, .. } => created.extend(entities.iter().map(|entity| entity.handle)),
            Change::TableCreate { kind, name, .. } => {
                tables_created.entry(*kind).or_default().insert(name.to_ascii_lowercase());
            }
            Change::LayoutCreate { name, .. } => {
                tables_created.entry(RecordKind::Layout).or_default().insert(name.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    let mut placed: BTreeMap<String, Handle> = BTreeMap::new();
    let merged = Merged { drawing: &*drawing, tables: &tables, created: &created, tables_created: &tables_created };
    // Decide first, then apply: every decision reads the history's drawing, and the window's own
    // creations are in `created` and `tables_created`, so no decision needs a half-merged drawing.
    let mut changes = Vec::new();
    for change in local {
        if let Some(change) = reconciled(&merged, &mut placed, change) {
            changes.push(change);
        }
    }
    for change in &changes {
        crate::apply(drawing, std::slice::from_ref(change))?;
    }
    Ok(())
}

/// The map key of a space: model space is one, and a paper space is its layout's name.
fn space_key(space: &Space) -> String {
    match space {
        Space::Model => "\u{0}model".into(),
        Space::Paper(name) => name.to_ascii_lowercase(),
    }
}

/// The named records the history created, renamed and deleted, as the join's identity map.
struct Tables {
    renamed: BTreeMap<(RecordKind, String), String>,
    deleted: BTreeSet<(RecordKind, String)>,
}

impl Tables {
    fn of(history: &[Change]) -> Self {
        let mut renamed = BTreeMap::new();
        let mut deleted = BTreeSet::new();
        for change in history {
            match change {
                Change::TableRename { kind, from, to, .. } => {
                    renamed.insert((*kind, from.to_ascii_lowercase()), to.clone());
                }
                Change::LayoutRename { from, to, .. } => {
                    renamed.insert((RecordKind::Layout, from.to_ascii_lowercase()), to.clone());
                }
                Change::TableDelete { kind, name, .. } => {
                    deleted.insert((*kind, name.to_ascii_lowercase()));
                }
                Change::LayoutDelete { name, .. } => {
                    deleted.insert((RecordKind::Layout, name.to_ascii_lowercase()));
                }
                _ => {}
            }
        }
        Tables { renamed, deleted }
    }

    /// The name `name` has after the history's renames; a chain `a → b → c` is followed.
    fn renamed(&self, kind: RecordKind, name: &str) -> String {
        let mut current = name.to_owned();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for _ in 0..64 {
            let key = (kind, current.to_ascii_lowercase());
            if !seen.insert(key.1.clone()) {
                break;
            }
            match self.renamed.get(&key) {
                Some(next) => current = next.clone(),
                None => break,
            }
        }
        current
    }

    /// Whether the history deleted `name` (after its own renames).
    fn gone(&self, kind: RecordKind, name: &str) -> bool {
        let mut current = name.to_owned();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for _ in 0..64 {
            let key = (kind, current.to_ascii_lowercase());
            if !seen.insert(key.1.clone()) {
                return false;
            }
            if self.deleted.contains(&key) {
                return true;
            }
            match self.renamed.get(&key) {
                Some(next) => current = next.clone(),
                None => return false,
            }
        }
        false
    }

    /// The live name of `name`, or `None` when the history deleted the record.
    fn live(&self, kind: RecordKind, name: &str) -> Option<String> {
        (!self.gone(kind, name)).then(|| self.renamed(kind, name))
    }
}

/// What the merge already holds: the history's drawing, the window's own creations and the
/// identity map of the history's tables.
struct Merged<'a> {
    drawing: &'a Drawing,
    tables: &'a Tables,
    created: &'a BTreeSet<Handle>,
    tables_created: &'a BTreeMap<RecordKind, BTreeSet<String>>,
}

impl Merged<'_> {
    fn has_object(&self, handle: Handle) -> bool {
        self.created.contains(&handle) || has_object(self.drawing, handle)
    }

    fn has_record(&self, kind: RecordKind, name: &str) -> bool {
        self.tables_created.get(&kind).is_some_and(|names| names.contains(&name.to_ascii_lowercase())) || has_record(self.drawing, kind, name)
    }

    /// The live name of a layer, if the change can live on it.
    fn layer(&self, name: &str) -> Option<String> {
        let name = self.tables.live(RecordKind::Layer, name)?;
        self.has_record(RecordKind::Layer, &name).then_some(name)
    }
}

/// `change` against the merged drawing, or what still fits.
fn reconciled(merged: &Merged, placed: &mut BTreeMap<String, Handle>, change: Change) -> Option<Change> {
    match change {
        Change::EntityCreate { space, handle, order, mut entity } => {
            if !merged.follow_entity(&mut entity) || !merged.has_record(RecordKind::Layer, &entity.common.layer) {
                return None;
            }
            if !merged.created.contains(&handle) && has_object(merged.drawing, handle) {
                return None;
            }
            let order = anchor(merged, placed.get(&space_key(&space)).copied(), order);
            placed.insert(space_key(&space), handle);
            Some(Change::EntityCreate { space, handle, order, entity })
        }
        Change::EntityReplace { handle, mut entity } => {
            if !merged.follow_entity(&mut entity) || !merged.has_record(RecordKind::Layer, &entity.common.layer) {
                return None;
            }
            has_object(merged.drawing, handle).then_some(Change::EntityReplace { handle, entity })
        }
        Change::EntityOrder { handle, order } => {
            if !has_object(merged.drawing, handle) {
                return None;
            }
            let space = merged.drawing.space_of(handle)?;
            Some(Change::EntityOrder { handle, order: anchor(merged, placed.get(&space_key(&space)).copied(), order) })
        }
        Change::EntityDelete { handle } => has_object(merged.drawing, handle).then_some(Change::EntityDelete { handle }),
        Change::TableCreate { kind, id, name, properties } => {
            // A name the history deleted is free again, so its create stands; a renamed one
            // follows the record that kept the identity.
            let name = if merged.tables.gone(kind, &name) { name } else { merged.tables.renamed(kind, &name) };
            let properties = follow_properties(merged, kind, properties)?;
            if has_record(merged.drawing, kind, &name) {
                properties.map(|properties| Change::RecordUpdate { kind, id, name, properties: Some(properties) })
            } else {
                Some(Change::TableCreate { kind, id, name, properties })
            }
        }
        Change::TableRename { kind, id, from, to } => {
            let from = merged.tables.live(kind, &from)?;
            let to = merged.tables.renamed(kind, &to);
            (!merged.has_record(kind, &to)).then_some(Change::TableRename { kind, id, from, to })
        }
        Change::RecordUpdate { kind, id, name, properties } => {
            let name = merged.tables.live(kind, &name)?;
            let properties = follow_properties(merged, kind, properties)?;
            merged.has_record(kind, &name).then_some(Change::RecordUpdate { kind, id, name, properties })
        }
        Change::TableDelete { kind, id, name } => {
            let name = merged.tables.live(kind, &name)?;
            merged.has_record(kind, &name).then_some(Change::TableDelete { kind, id, name })
        }
        Change::LayoutCreate { id, name, tab_order, properties } => {
            let name = if merged.tables.gone(RecordKind::Layout, &name) { name } else { merged.tables.renamed(RecordKind::Layout, &name) };
            if has_record(merged.drawing, RecordKind::Layout, &name) {
                properties.map(|properties| Change::RecordUpdate { kind: RecordKind::Layout, id, name, properties: Some(properties) })
            } else {
                Some(Change::LayoutCreate { id, name, tab_order, properties })
            }
        }
        Change::LayoutRename { id, from, to } => {
            let from = merged.tables.live(RecordKind::Layout, &from)?;
            let to = merged.tables.renamed(RecordKind::Layout, &to);
            (!merged.has_record(RecordKind::Layout, &to)).then_some(Change::LayoutRename { id, from, to })
        }
        Change::LayoutDelete { id, name } => {
            let name = merged.tables.live(RecordKind::Layout, &name)?;
            merged.has_record(RecordKind::Layout, &name).then_some(Change::LayoutDelete { id, name })
        }
        Change::ConstraintCreate { constraint } => {
            if merged.has_object_constraint(constraint.id) || !constraint.refs.iter().all(|reference| merged.has_object(reference.handle)) {
                return None;
            }
            Some(Change::ConstraintCreate { constraint })
        }
        Change::ConstraintUpdate { id, constraint } => {
            if !merged.has_object_constraint(id) || !constraint.refs.iter().all(|reference| merged.has_object(reference.handle)) {
                return None;
            }
            Some(Change::ConstraintUpdate { id, constraint })
        }
        Change::ConstraintDelete { id } => merged.has_object_constraint(id).then_some(Change::ConstraintDelete { id }),
        Change::BlockCreate { name, properties, entities } => {
            let entities: Vec<Entity> =
                entities.into_iter().filter_map(|mut entity| merged.follow_entity(&mut entity).then_some(entity)).collect();
            Some(Change::BlockCreate { name, properties, entities })
        }
        // The window's own tab is presence, not a document edit; a peer's active layout stays.
        Change::ActiveLayout { .. } => None,
        other => Some(other),
    }
}

impl Merged<'_> {
    fn has_object_constraint(&self, id: u32) -> bool {
        self.drawing.constraints.iter().any(|constraint| constraint.id == id)
    }

    /// Follow the history's names in an entity; `false` when its layer went with a deleted record.
    fn follow_entity(&self, entity: &mut Entity) -> bool {
        match self.layer(&entity.common.layer) {
            Some(name) => entity.common.layer = name,
            None => return false,
        }
        if !entity.common.linetype.is_empty()
            && !entity.common.linetype.eq_ignore_ascii_case("ByLayer")
            && !entity.common.linetype.eq_ignore_ascii_case("ByBlock")
        {
            match self.tables.live(RecordKind::Linetype, &entity.common.linetype) {
                Some(name) if self.has_record(RecordKind::Linetype, &name) => entity.common.linetype = name,
                _ => entity.common.linetype = "ByLayer".into(),
            }
        }
        let text_style = |style: &mut String| {
            let live = self.tables.live(RecordKind::TextStyle, style).filter(|name| self.has_record(RecordKind::TextStyle, name));
            *style = live.unwrap_or_else(|| "Standard".into());
        };
        match &mut entity.kind {
            EntityKind::Text(text) => text_style(&mut text.style),
            EntityKind::MText(text) => text_style(&mut text.style),
            EntityKind::AttDef(attrib) => text_style(&mut attrib.text.style),
            EntityKind::Insert(insert) => insert.attribs.iter_mut().for_each(|attrib| text_style(&mut attrib.text.style)),
            EntityKind::MLeader(mleader) => {
                if let Some(text) = &mut mleader.text {
                    text_style(&mut text.style);
                }
                let live = self.tables.live(RecordKind::MLeaderStyle, &mleader.style).filter(|name| self.has_record(RecordKind::MLeaderStyle, name));
                mleader.style = live.unwrap_or_else(|| "Standard".into());
            }
            EntityKind::Dimension(dim) => {
                let live = self.tables.live(RecordKind::DimStyle, &dim.style).filter(|name| self.has_record(RecordKind::DimStyle, name));
                dim.style = live.unwrap_or_else(|| "Standard".into());
            }
            EntityKind::Leader(leader) => {
                let live = self.tables.live(RecordKind::DimStyle, &leader.style).filter(|name| self.has_record(RecordKind::DimStyle, name));
                leader.style = live.unwrap_or_else(|| "Standard".into());
            }
            EntityKind::Tolerance(tolerance) => {
                let live = self.tables.live(RecordKind::DimStyle, &tolerance.style).filter(|name| self.has_record(RecordKind::DimStyle, name));
                tolerance.style = live.unwrap_or_else(|| "Standard".into());
            }
            EntityKind::Table(table) => {
                let live = self.tables.live(RecordKind::TableStyle, &table.style).filter(|name| self.has_record(RecordKind::TableStyle, name));
                table.style = live.unwrap_or_else(|| "Standard".into());
            }
            EntityKind::Viewport(viewport) => {
                viewport.frozen_layers = viewport
                    .frozen_layers
                    .iter()
                    .filter_map(|name| self.tables.live(RecordKind::Layer, name))
                    .filter(|name| self.has_record(RecordKind::Layer, name))
                    .collect();
                viewport.layer_colors = viewport
                    .layer_colors
                    .iter()
                    .filter_map(|(name, color)| {
                        let name = self.tables.live(RecordKind::Layer, name)?;
                        self.has_record(RecordKind::Layer, &name).then_some((name, *color))
                    })
                    .collect();
            }
            _ => {}
        }
        true
    }

}

/// A group's properties with the members the merge no longer holds dropped.
fn follow_properties(merged: &Merged, kind: RecordKind, properties: Option<serde_json::Value>) -> Option<Option<serde_json::Value>> {
    if kind == RecordKind::Layer {
        let Some(mut properties) = properties else { return Some(None) };
        if let Some(linetype) = properties.get("linetype").and_then(|value| value.as_str()).map(str::to_owned) {
            let live = merged
                .tables
                .live(RecordKind::Linetype, &linetype)
                .filter(|name| merged.has_record(RecordKind::Linetype, name))
                .unwrap_or_else(|| "Continuous".into());
            properties["linetype"] = serde_json::Value::String(live);
        }
        return Some(Some(properties));
    }
    if kind != RecordKind::Group {
        return Some(properties);
    }
    let Some(mut properties) = properties else { return Some(None) };
    if let Some(members) = properties.get_mut("members").and_then(serde_json::Value::as_array_mut) {
        members.retain(|member| member.as_u64().is_some_and(|handle| merged.has_object(Handle(handle))));
        // The engine drops a group whose last member went; so does the join.
        if members.is_empty() {
            return None;
        }
    }
    Some(Some(properties))
}

/// The draw-order anchor, kept when its object is still in the merge and otherwise the one of the
/// last object this window placed in that space: a local create keeps the window's own order.
fn anchor(merged: &Merged, last: Option<Handle>, order: Anchor) -> Anchor {
    match order {
        Anchor::Top => Anchor::Top,
        Anchor::Bottom => Anchor::Bottom,
        Anchor::After { handle } if merged.has_object(handle) || last == Some(handle) => Anchor::After { handle },
        Anchor::Before { handle } if merged.has_object(handle) || last == Some(handle) => Anchor::Before { handle },
        Anchor::After { .. } | Anchor::Before { .. } => match last {
            Some(handle) => Anchor::After { handle },
            None => Anchor::Bottom,
        },
    }
}

/// The handles the local changes must give up because the history already holds them.
fn reassigned_handles(drawing: &mut Drawing, local: &[Change]) -> BTreeMap<Handle, Handle> {
    let mut taken: BTreeSet<Handle> = taken_handles(drawing);
    // Handles a local creation keeps: a fresh one must not land on one of them either.
    let mut kept: BTreeSet<Handle> = BTreeSet::new();
    for change in local {
        match change {
            Change::EntityCreate { handle, .. } => {
                kept.insert(*handle);
            }
            Change::BlockCreate { entities, .. } => {
                for entity in entities {
                    kept.insert(entity.handle);
                }
            }
            _ => {}
        }
    }
    let mut remap = BTreeMap::new();
    for change in local {
        match change {
            Change::EntityCreate { handle, .. } => {
                if taken.contains(handle) {
                    let fresh = fresh_handle(drawing, &taken, &kept);
                    remap.insert(*handle, fresh);
                    taken.insert(fresh);
                }
            }
            Change::BlockCreate { entities, .. } => {
                for entity in entities {
                    if taken.contains(&entity.handle) {
                        let fresh = fresh_handle(drawing, &taken, &kept);
                        remap.insert(entity.handle, fresh);
                        taken.insert(fresh);
                    }
                }
            }
            _ => {}
        }
    }
    remap
}

/// A handle neither the drawing nor the local changes use.
fn fresh_handle(drawing: &mut Drawing, taken: &BTreeSet<Handle>, kept: &BTreeSet<Handle>) -> Handle {
    loop {
        let handle = drawing.new_handle();
        if !taken.contains(&handle) && !kept.contains(&handle) {
            return handle;
        }
    }
}

/// Every handle the drawing holds, in its spaces and its block definitions.
fn taken_handles(drawing: &Drawing) -> BTreeSet<Handle> {
    let mut handles = BTreeSet::new();
    for store in
        std::iter::once(&drawing.model).chain(drawing.layouts.iter().map(|l| &l.entities)).chain(drawing.blocks.values().map(|b| &b.entities))
    {
        handles.extend(store.iter().map(|entity| entity.handle));
    }
    handles
}

/// `change` with every handle the history took replaced by its fresh one.
fn rewritten(change: &Change, remap: &BTreeMap<Handle, Handle>) -> Change {
    if remap.is_empty() {
        return change.clone();
    }
    let handle = |h: Handle| remap.get(&h).copied().unwrap_or(h);
    let anchor = |order: &Anchor| match order {
        Anchor::Bottom => Anchor::Bottom,
        Anchor::Top => Anchor::Top,
        Anchor::After { handle: h } => Anchor::After { handle: handle(*h) },
        Anchor::Before { handle: h } => Anchor::Before { handle: handle(*h) },
    };
    match change {
        Change::EntityCreate { space, handle: h, order, entity } => {
            let mut entity = entity.clone();
            entity.handle = handle(*h);
            Change::EntityCreate { space: space.clone(), handle: handle(*h), order: anchor(order), entity }
        }
        Change::EntityOrder { handle: h, order } => Change::EntityOrder { handle: handle(*h), order: anchor(order) },
        Change::BlockCreate { name, properties, entities } => {
            let mut entities = entities.clone();
            for entity in &mut entities {
                entity.handle = handle(entity.handle);
            }
            Change::BlockCreate { name: name.clone(), properties: properties.clone(), entities }
        }
        Change::ConstraintCreate { constraint } => {
            let mut constraint = constraint.clone();
            for reference in &mut constraint.refs {
                reference.handle = handle(reference.handle);
            }
            Change::ConstraintCreate { constraint }
        }
        Change::ConstraintUpdate { id, constraint } => {
            let mut constraint = constraint.clone();
            for reference in &mut constraint.refs {
                reference.handle = handle(reference.handle);
            }
            Change::ConstraintUpdate { id: *id, constraint }
        }
        Change::TableCreate { kind: RecordKind::Group, id, name, properties } => {
            Change::TableCreate { kind: RecordKind::Group, id: *id, name: name.clone(), properties: remapped_group(properties, &handle) }
        }
        Change::RecordUpdate { kind: RecordKind::Group, id, name, properties } => {
            Change::RecordUpdate { kind: RecordKind::Group, id: *id, name: name.clone(), properties: remapped_group(properties, &handle) }
        }
        other => other.clone(),
    }
}

/// A group's properties with its members rehandled.
fn remapped_group(properties: &Option<serde_json::Value>, translate: &impl Fn(Handle) -> Handle) -> Option<serde_json::Value> {
    let mut properties = properties.clone()?;
    if let Some(members) = properties.get_mut("members").and_then(serde_json::Value::as_array_mut) {
        for member in members {
            if let Some(value) = member.as_u64() {
                *member = serde_json::Value::from(translate(Handle(value)).0);
            }
        }
    }
    Some(properties)
}

/// Whether the drawing holds an object with `handle`, in a space or a block definition.
fn has_object(drawing: &Drawing, handle: Handle) -> bool {
    drawing.entity(handle).is_some() || drawing.blocks.values().any(|block| block.entities.contains(handle))
}

/// Whether the drawing has a record of `kind` named `name`.
fn has_record(drawing: &Drawing, kind: RecordKind, name: &str) -> bool {
    let same = |candidate: &str| candidate.eq_ignore_ascii_case(name);
    match kind {
        RecordKind::Layer => drawing.layers.iter().any(|r| same(&r.name)),
        RecordKind::Layout => drawing.layouts.iter().any(|r| same(&r.name)),
        RecordKind::Block => drawing.blocks.keys().any(|name| same(name)),
        RecordKind::Linetype => drawing.linetypes.iter().any(|r| same(&r.name)),
        RecordKind::TextStyle => drawing.text_styles.iter().any(|r| same(&r.name)),
        RecordKind::DimStyle => drawing.dim_styles.iter().any(|r| same(&r.name)),
        RecordKind::MLeaderStyle => drawing.mleader_styles.iter().any(|r| same(&r.name)),
        RecordKind::TableStyle => drawing.table_styles.iter().any(|r| same(&r.name)),
        RecordKind::PlotStyle => drawing.plot_style_tables.iter().any(|r| same(&r.name)),
        RecordKind::Scale => drawing.scales.iter().any(|r| same(&r.name)),
        RecordKind::View => drawing.views.iter().any(|r| same(&r.name)),
        RecordKind::Vport => drawing.vports.iter().any(|r| same(&r.name)),
        RecordKind::Ucs => drawing.ucss.iter().any(|r| same(&r.name)),
        RecordKind::LayerState => drawing.layer_states.iter().any(|r| same(&r.name)),
        RecordKind::Group => drawing.groups.iter().any(|r| same(&r.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Common, EntityKind, Point, Space};

    fn point(x: f64) -> EntityKind {
        EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
    }

    fn history() -> Drawing {
        let mut drawing = Drawing::new_metric();
        drawing.layers.push(cadcraft_doc::Layer::new("Walls"));
        drawing.add(&Space::Model, Common { layer: "Walls".into(), ..Common::default() }, point(1.0)).expect("a point");
        drawing
    }

    /// A local delta that creates an object with the same handle the history already took.
    fn local() -> Vec<Change> {
        let mut drawing = Drawing::new_metric();
        drawing.add(&Space::Model, Common::default(), point(2.0)).expect("a point");
        let mut registry = crate::TableRegistry::new();
        crate::diff_all(&Drawing::new_metric(), &drawing, &mut registry, &Default::default()).expect("a diff")
    }

    #[test]
    fn a_local_object_keeps_its_place_under_a_fresh_handle() {
        let mut drawing = history();
        let local = local();
        merge_local(&mut drawing, &[], &local).expect("the local point joins");
        assert_eq!(drawing.space(&Space::Model).expect("model space").len(), 2, "both points are there");
        let handles: Vec<u64> = drawing.space(&Space::Model).expect("model space").iter().map(|e| e.handle.0).collect();
        assert_eq!(handles.len(), 2);
        assert_ne!(handles[0], handles[1]);
    }

    #[test]
    fn a_local_layer_the_history_created_is_the_same_record() {
        let mut drawing = history();
        let mut local_drawing = history();
        local_drawing.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").color = cadcraft_doc::color::Color::Index(1);
        let mut registry = crate::TableRegistry::new();
        let local = crate::diff_all(&Drawing::new_metric(), &local_drawing, &mut registry, &Default::default()).expect("a diff");
        merge_local(&mut drawing, &[], &local).expect("the local edit joins");
        let names: Vec<&str> = drawing.layers.iter().map(|layer| layer.name.as_str()).collect();
        assert_eq!(names, vec!["0", "Defpoints", "Walls"], "one Walls, not two");
        let walls = drawing.layers.iter().find(|layer| layer.name == "Walls").expect("the layer");
        assert_eq!(walls.color, cadcraft_doc::color::Color::Index(1), "the local property wins");
    }

    #[test]
    fn a_local_delete_of_an_object_the_history_also_deleted_is_left_out() {
        let mut drawing = history();
        let local = vec![Change::EntityDelete { handle: Handle(1) }];
        merge_local(&mut drawing, &[], &local).expect("a repeated delete is not an error");
        assert!(drawing.entity(Handle(1)).is_none());
    }

    /// A local delta that creates one point on `layer`, from a `base` that has the layer.
    fn local_on(layer: &str) -> Vec<Change> {
        let mut base = Drawing::new_metric();
        base.layers.push(cadcraft_doc::Layer::new(layer));
        let mut local_drawing = base.clone();
        local_drawing.add(&Space::Model, Common { layer: layer.into(), ..Common::default() }, point(2.0)).expect("a point");
        let mut registry = crate::TableRegistry::new();
        crate::diff_all(&base, &local_drawing, &mut registry, &Default::default()).expect("a diff")
    }

    #[test]
    fn a_local_object_follows_the_history_rename_of_its_layer() {
        let rename = Change::TableRename { kind: RecordKind::Layer, id: crate::RecordId(1), from: "Walls".into(), to: "WALLS".into() };
        let mut drawing = Drawing::new_metric();
        drawing.layers.push(cadcraft_doc::Layer::new("WALLS"));
        merge_local(&mut drawing, &[rename], &local_on("Walls")).expect("the local point joins");
        let created = drawing.space(&Space::Model).expect("model space").iter().next().expect("the point");
        assert_eq!(created.common.layer, "WALLS", "the window's point followed the record, not the old name");
    }

    #[test]
    fn a_local_object_on_a_layer_the_history_deleted_is_left_out() {
        let delete = Change::TableDelete { kind: RecordKind::Layer, id: crate::RecordId(1), name: "Walls".into() };
        let mut drawing = Drawing::new_metric();
        merge_local(&mut drawing, &[delete], &local_on("Walls")).expect("the local point goes with its layer");
        assert_eq!(drawing.space(&Space::Model).expect("model space").len(), 0, "the layer's cascade took it");
    }

    #[test]
    fn a_local_delete_of_a_record_the_history_renamed_targets_the_new_name() {
        let mut base = Drawing::new_metric();
        base.layers.push(cadcraft_doc::Layer::new("Walls"));
        let mut local_drawing = base.clone();
        local_drawing.layers.retain(|layer| layer.name != "Walls");
        let mut registry = crate::TableRegistry::new();
        let local = crate::diff_all(&base, &local_drawing, &mut registry, &Default::default()).expect("a diff");
        let rename = Change::TableRename { kind: RecordKind::Layer, id: crate::RecordId(1), from: "Walls".into(), to: "WALLS".into() };
        let mut drawing = base.clone();
        drawing.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer").name = "WALLS".into();
        merge_local(&mut drawing, &[rename], &local).expect("the delete follows the identity");
        assert!(drawing.layer("WALLS").is_none(), "the window deleted that record, whatever the peer named it");
    }

    #[test]
    fn a_local_constraint_on_a_deleted_object_is_left_out() {
        let local = vec![Change::ConstraintCreate {
            constraint: cadcraft_doc::Constraint {
                id: 1,
                kind: cadcraft_doc::ConstraintKind::Fix,
                refs: vec![cadcraft_doc::GeomRef::whole(Handle(7))],
                name: String::new(),
                expr: String::new(),
            },
        }];
        let mut drawing = Drawing::new_metric();
        merge_local(&mut drawing, &[], &local).expect("a dangling constraint is not written");
        assert!(drawing.constraints.is_empty(), "the constraint names an object the history deleted");
    }

    #[test]
    fn a_local_group_keeps_only_the_members_the_merge_holds() {
        let mut drawing = Drawing::new_metric();
        let kept = drawing.add(&Space::Model, Common::default(), point(1.0)).expect("a point");
        let local = vec![Change::TableCreate {
            kind: RecordKind::Group,
            id: crate::RecordId(2),
            name: "Parts".into(),
            properties: Some(serde_json::json!({
                "name": "Parts", "description": "", "selectable": true, "members": [kept.0, 999u64],
            })),
        }];
        merge_local(&mut drawing, &[], &local).expect("the group joins");
        let group = drawing.groups.first().expect("the group");
        assert_eq!(group.members, vec![kept], "the deleted member is pruned");
    }

    #[test]
    fn a_local_object_anchored_to_a_deleted_object_keeps_its_place() {
        let local = vec![Change::EntityCreate {
            space: Space::Model,
            handle: Handle(5),
            order: Anchor::After { handle: Handle(7) },
            entity: Entity { handle: Handle(5), common: Common::default(), kind: point(1.0) },
        }];
        let mut drawing = Drawing::new_metric();
        merge_local(&mut drawing, &[], &local).expect("the anchor is not a reason to lose the point");
        assert_eq!(drawing.space(&Space::Model).expect("model space").len(), 1);
    }
}
