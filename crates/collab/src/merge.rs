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
//! - A change that no longer fits (the peer deleted the object it names) is left out; a change
//!   that fits is applied as every remote change is, through [`crate::apply`].
//!
//! The result is the drawing the window shows after the join. The replica stays the history the
//! relay handed out, so the first tick reports the local delta and it reaches the peers.

use std::collections::{BTreeMap, BTreeSet};

use cadcraft_doc::{Drawing, Handle};

use crate::CollabError;
use crate::change::{Anchor, Change};
use crate::table::RecordKind;

/// Apply this window's pre-join changes to the replica.
///
/// Handles the replica's history already took are reassigned within `local`; every change that
/// still fits is applied in order. An error is the change set's own: a malformed record or an
/// entity that names a layer the merged drawing lacks.
pub fn merge_local(drawing: &mut Drawing, local: &[Change]) -> Result<(), CollabError> {
    let remap = reassigned_handles(drawing, local);
    for change in local {
        let change = rewritten(change, &remap);
        if let Some(change) = reconciled(drawing, change) {
            crate::apply(drawing, std::slice::from_ref(&change))?;
        }
    }
    Ok(())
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

/// `change`, or what still fits: a create the history already made becomes an update, and a
/// change whose record or object is gone is left out.
fn reconciled(drawing: &Drawing, change: Change) -> Option<Change> {
    match change {
        Change::EntityCreate { handle, .. } if has_object(drawing, handle) => None,
        Change::EntityOrder { handle, .. } | Change::EntityDelete { handle } | Change::EntityReplace { handle, .. }
            if !has_object(drawing, handle) =>
        {
            None
        }
        Change::TableCreate { kind, id, name, properties } => {
            if has_record(drawing, kind, &name) {
                properties.map(|properties| Change::RecordUpdate { kind, id, name, properties: Some(properties) })
            } else {
                Some(Change::TableCreate { kind, id, name, properties })
            }
        }
        Change::TableRename { kind, id, from, to } => {
            (has_record(drawing, kind, &from) && !has_record(drawing, kind, &to)).then_some(Change::TableRename { kind, id, from, to })
        }
        Change::RecordUpdate { kind, id, name, properties } => {
            has_record(drawing, kind, &name).then_some(Change::RecordUpdate { kind, id, name, properties })
        }
        Change::TableDelete { kind, id, name } => has_record(drawing, kind, &name).then_some(Change::TableDelete { kind, id, name }),
        Change::LayoutCreate { id, name, tab_order, properties } => {
            if !has_record(drawing, RecordKind::Layout, &name) {
                return Some(Change::LayoutCreate { id, name, tab_order, properties });
            }
            properties.map(|properties| Change::RecordUpdate { kind: RecordKind::Layout, id, name, properties: Some(properties) })
        }
        Change::LayoutRename { id, from, to } => (has_record(drawing, RecordKind::Layout, &from) && !has_record(drawing, RecordKind::Layout, &to))
            .then_some(Change::LayoutRename { id, from, to }),
        Change::LayoutDelete { id, name } => has_record(drawing, RecordKind::Layout, &name).then_some(Change::LayoutDelete { id, name }),
        Change::ConstraintCreate { constraint } => {
            (!drawing.constraints.iter().any(|existing| existing.id == constraint.id)).then_some(Change::ConstraintCreate { constraint })
        }
        Change::ConstraintUpdate { id, constraint } => {
            drawing.constraints.iter().any(|existing| existing.id == id).then_some(Change::ConstraintUpdate { id, constraint })
        }
        Change::ConstraintDelete { id } => drawing.constraints.iter().any(|existing| existing.id == id).then_some(Change::ConstraintDelete { id }),
        // The window's own tab is presence, not a document edit; a peer's active layout stays.
        Change::ActiveLayout { .. } => None,
        other => Some(other),
    }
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
        merge_local(&mut drawing, &local).expect("the local point joins");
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
        merge_local(&mut drawing, &local).expect("the local edit joins");
        let names: Vec<&str> = drawing.layers.iter().map(|layer| layer.name.as_str()).collect();
        assert_eq!(names, vec!["0", "Defpoints", "Walls"], "one Walls, not two");
        let walls = drawing.layers.iter().find(|layer| layer.name == "Walls").expect("the layer");
        assert_eq!(walls.color, cadcraft_doc::color::Color::Index(1), "the local property wins");
    }

    #[test]
    fn a_local_delete_of_an_object_the_history_also_deleted_is_left_out() {
        let mut drawing = history();
        let local = vec![Change::EntityDelete { handle: Handle(1) }];
        merge_local(&mut drawing, &local).expect("a repeated delete is not an error");
        assert!(drawing.entity(Handle(1)).is_none());
    }
}
