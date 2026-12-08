//! The change set between two states of a drawing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, HVal, Handle, Space};
use serde::Serialize;

use crate::CollabError;
use crate::change::{Anchor, Change, canonical_header, is_shared_header};
use crate::table::{NamedRecord, RecordKind, TableRegistry, TableRenames, explained_by_rename};

/// What a client must apply to turn `before` into `after`, in `space`.
///
/// Returns nothing when the two spaces share every entity and the same draw order. The result is
/// ordered so that applying it in sequence never refers to a missing anchor: deletions first,
/// then creations in draw order (each anchored to an entity already in place), then replacements,
/// then moves in draw order. Moves are correct but not minimal: a rotation may be reported as
/// several moves, which costs a few bytes and no correctness.
pub fn diff(before: &Drawing, after: &Drawing, space: &Space) -> Result<Vec<Change>, CollabError> {
    diff_space(before, after, space, space, &HashSet::new(), &TableRenames::default())
}

/// What a client must apply to turn `before` into `after`, for the whole drawing.
///
/// The order is what `apply` needs, not what `diff_tables` happens to produce: creations, renames
/// and property updates first (an entity may name a new layer, or land in a new layout), then the
/// header and active-layout changes, then the entity changes, then the cascading table deletions.
/// A deletion last means an entity that moved off a deleted layer is replaced before the layer's
/// cascade removes what is left on it, and a transfer between spaces deletes its old copy before
/// creating the new one. Constraints leave before the entity changes (they name objects by handle)
/// and arrive after them, with the parameters their expressions use.
///
/// `registry` hands out session-scoped record identifiers (ADR 0002); `renames` lists the renames
/// the server performed, so a rename is one change and every entity whose layer name followed it is
/// not sent as a replacement.
pub fn diff_all(before: &Drawing, after: &Drawing, registry: &mut TableRegistry, renames: &TableRenames) -> Result<Vec<Change>, CollabError> {
    // A table delete cascades: it removes the record's objects, so it must not overtake a change
    // that keeps one of them alive on another layer or space.
    let (destructive, table_changes): (Vec<Change>, Vec<Change>) = diff_tables(before, after, registry, renames)
        .into_iter()
        .partition(|change| matches!(change, Change::TableDelete { .. } | Change::LayoutDelete { .. }));
    // A constraint that disappears — deleted, or dropped because an object it named is gone —
    // names objects by handle; it leaves before the entity changes do.
    let (constraint_deletes, constraint_writes) = diff_constraints(before, after);
    let mut changes = constraint_deletes;
    changes.extend(table_changes);
    changes.extend(diff_header(before, after));

    let deleted_layers = deleted_layers(before, after, renames);
    let pairs = paired_spaces(before, after, renames);
    let mut entity_changes = Vec::new();
    for (old_space, new_space) in &pairs {
        entity_changes.extend(diff_space(before, after, old_space, new_space, &deleted_layers, renames)?);
    }
    // A layout that disappears takes its objects with it, and its `LayoutDelete` cascades after
    // every entity change. A handle that survives in another space is created there first, so its
    // old copy must be deleted explicitly: the deferred cascade would arrive too late and `apply`
    // would see one handle in two spaces.
    let paired_old: HashSet<String> = pairs
        .iter()
        .filter_map(|(old, _)| match old {
            Space::Paper(name) => Some(name.to_ascii_lowercase()),
            Space::Model => None,
        })
        .collect();
    for layout in &before.layouts {
        if paired_old.contains(&layout.name.to_ascii_lowercase()) {
            continue;
        }
        for entity in layout.entities.iter() {
            // A handle that survives in another space is deleted explicitly even when its old
            // layer is deleted: the layer's cascade is deferred, so the new copy would otherwise
            // be created while the old one still exists and `apply` would reject the duplicate.
            if after.entity(entity.handle).is_some() {
                entity_changes.push(Change::EntityDelete { handle: entity.handle });
            }
        }
    }
    // A layout that `before` does not have has no counterpart to compare, so its objects are sent
    // whole: an undo of a layout deletion must bring the sheet back with what was on it.
    let paired_layouts: HashSet<String> = pairs
        .iter()
        .filter_map(|(_, new)| match new {
            Space::Paper(name) => Some(name.to_ascii_lowercase()),
            Space::Model => None,
        })
        .collect();
    for layout in &after.layouts {
        if paired_layouts.contains(&layout.name.to_ascii_lowercase()) {
            continue;
        }
        let space = Space::Paper(layout.name.clone());
        let mut below: Option<Handle> = None;
        for entity in layout.entities.iter() {
            let order = match below {
                Some(handle) => Anchor::After { handle },
                None => Anchor::Bottom,
            };
            entity_changes.push(Change::EntityCreate { space: space.clone(), handle: entity.handle, order, entity: entity.as_ref().clone() });
            below = Some(entity.handle);
        }
    }
    // A handle that moves between spaces is deleted from the old one and created in the new one
    // with the same handle: the receiver would see a duplicate if the creation came first.
    let (deletes, rest): (Vec<Change>, Vec<Change>) = entity_changes.into_iter().partition(|change| matches!(change, Change::EntityDelete { .. }));
    changes.extend(deletes);
    changes.extend(rest);
    // Constraints and the parameters their expressions name arrive once the objects they refer to
    // exist; the solver itself never runs on a replica, so the moved geometry is already here as
    // entity replacements.
    changes.extend(diff_parametric(before, after));
    changes.extend(constraint_writes);
    changes.extend(destructive);
    Ok(changes)
}

/// The constraint changes between the two states, split by where `diff_all` puts them.
///
/// A constraint is identified by its own `id`, as in the file and in the drawing's commands; the
/// identifier is never reused within a session, but a deletion and a creation in one set may carry
/// the same one (the next id is the highest plus one), so the deletions come first. `Constraint`
/// compares whole: a parameter edit is an update, and a constraint whose objects went away is a
/// deletion, as the engine's own purge leaves it.
fn diff_constraints(before: &Drawing, after: &Drawing) -> (Vec<Change>, Vec<Change>) {
    let old: HashMap<u32, &cadcraft_doc::Constraint> = before.constraints.iter().map(|c| (c.id, c)).collect();
    let new: HashMap<u32, &cadcraft_doc::Constraint> = after.constraints.iter().map(|c| (c.id, c)).collect();
    let mut removed = Vec::new();
    let mut written = Vec::new();
    for constraint in &before.constraints {
        if !new.contains_key(&constraint.id) {
            removed.push(Change::ConstraintDelete { id: constraint.id });
        }
    }
    for constraint in &after.constraints {
        match old.get(&constraint.id) {
            None => written.push(Change::ConstraintCreate { constraint: constraint.clone() }),
            Some(previous) if *previous != constraint => written.push(Change::ConstraintUpdate { id: constraint.id, constraint: constraint.clone() }),
            Some(_) => {}
        }
    }
    (removed, written)
}

/// The user parameters and parametric settings, when they differ: one change carrying both.
///
/// They are the drawing's own data, saved with the file, so nothing here stays with a participant.
fn diff_parametric(before: &Drawing, after: &Drawing) -> Option<Change> {
    if before.parametric == after.parametric {
        return None;
    }
    Some(Change::ParametricSet { parametric: after.parametric.clone() })
}

/// Header variables and the active layout that changed between the two states.
///
/// Only the drawing's settings are compared: see `is_shared_header` for what stays with the
/// participant. A variable that disappeared is removed, so an undo of a `setvar` converges. The
/// active layout is part of the file, so a file round-trip keeps it and a replica follows it; a
/// participant's own tab is presence, not this field.
pub fn diff_header(before: &Drawing, after: &Drawing) -> Vec<Change> {
    let mut changes = Vec::new();
    let old: BTreeMap<String, &HVal> = before.header.vars.iter().map(|(name, value)| (canonical_header(name), value)).collect();
    let new: BTreeMap<String, &HVal> = after.header.vars.iter().map(|(name, value)| (canonical_header(name), value)).collect();
    for (name, value) in &new {
        if !is_shared_header(name) {
            continue;
        }
        if old.get(name).copied() != Some(*value) {
            changes.push(Change::HeaderSet { name: name.clone(), value: Some((**value).clone()) });
        }
    }
    for name in old.keys() {
        if is_shared_header(name) && !new.contains_key(name) {
            changes.push(Change::HeaderSet { name: name.clone(), value: None });
        }
    }
    let same_active = match (before.active_layout.as_deref(), after.active_layout.as_deref()) {
        (None, None) => true,
        (Some(old), Some(new)) => old.eq_ignore_ascii_case(new),
        _ => false,
    };
    if !same_active {
        changes.push(Change::ActiveLayout { name: after.active_layout.clone() });
    }
    changes
}

/// Named records created or deleted between the two states, plus the renames the server declared.
pub fn diff_tables(before: &Drawing, after: &Drawing, registry: &mut TableRegistry, renames: &TableRenames) -> Vec<Change> {
    // The annotation scales come first: a scale list reset brings records back and drops others,
    // and the current scale travels as a `HeaderSet` that follows every table change. No command
    // renames a scale (`SCALELISTEDIT` adds and deletes), so there is no rename list to follow.
    let mut changes = diff_records(RecordKind::Scale, &before.scales, &after.scales, &[], registry);
    // Plot style tables come next: a layout's page setup names one, and the layout changes
    // follow. No command renames a table — `STYLESMANAGER load` under a new name creates one —
    // so there is no rename list to follow.
    changes.extend(diff_records(RecordKind::PlotStyle, &before.plot_style_tables, &after.plot_style_tables, &[], registry));
    // Linetypes and text styles come next: a layer, a style, an entity or a block definition
    // created or edited in the same set may name one of them. The dimension, multileader and
    // table styles follow the text styles they reference and still precede every entity change.
    changes.extend(diff_records(RecordKind::Linetype, &before.linetypes, &after.linetypes, &renames.linetypes, registry));
    changes.extend(diff_records(RecordKind::TextStyle, &before.text_styles, &after.text_styles, &renames.text_styles, registry));
    changes.extend(diff_records(RecordKind::DimStyle, &before.dim_styles, &after.dim_styles, &renames.dim_styles, registry));
    changes.extend(diff_records(RecordKind::MLeaderStyle, &before.mleader_styles, &after.mleader_styles, &renames.mleader_styles, registry));
    changes.extend(diff_records(RecordKind::TableStyle, &before.table_styles, &after.table_styles, &renames.table_styles, registry));
    // The remaining named tables travel the same way. A layer state comes before the view that
    // may restore it; a group's members are handles, carried as data and applied before the
    // entity changes that may create them (nothing in the record names an object for validation).
    changes.extend(diff_records(RecordKind::Ucs, &before.ucss, &after.ucss, &renames.ucss, registry));
    changes.extend(diff_records(RecordKind::Vport, &before.vports, &after.vports, &renames.vports, registry));
    changes.extend(diff_records(RecordKind::LayerState, &before.layer_states, &after.layer_states, &renames.layer_states, registry));
    changes.extend(diff_records(RecordKind::View, &before.views, &after.views, &renames.views, registry));
    changes.extend(diff_records(RecordKind::Group, &before.groups, &after.groups, &renames.groups, registry));
    let renamed_from: HashSet<String> = renames.layers.iter().map(|(from, _)| from.to_ascii_lowercase()).collect();
    let renamed_to: HashSet<String> = renames.layers.iter().map(|(_, to)| to.to_ascii_lowercase()).collect();
    let old_layers: HashMap<String, &cadcraft_doc::Layer> = before.layers.iter().map(|l| (l.name.to_ascii_lowercase(), l)).collect();
    let new_layers: HashMap<String, &cadcraft_doc::Layer> = after.layers.iter().map(|l| (l.name.to_ascii_lowercase(), l)).collect();
    for layer in &before.layers {
        let key = layer.name.to_ascii_lowercase();
        if !new_layers.contains_key(&key) && !renamed_from.contains(&key) {
            let id = forgotten(registry, RecordKind::Layer, &layer.name);
            changes.push(Change::TableDelete { kind: RecordKind::Layer, id, name: layer.name.clone() });
        }
    }
    for layer in &after.layers {
        let key = layer.name.to_ascii_lowercase();
        if !old_layers.contains_key(&key) && !renamed_to.contains(&key) {
            let id = registry.id(RecordKind::Layer, &layer.name);
            let properties = serde_json::to_value(layer).ok();
            changes.push(Change::TableCreate { kind: RecordKind::Layer, id, name: layer.name.clone(), properties });
        }
    }
    for (from, to) in &renames.layers {
        let id = registry.renamed(RecordKind::Layer, from, to);
        changes.push(Change::TableRename { kind: RecordKind::Layer, id, from: from.clone(), to: to.clone() });
    }
    // A record that exists in both states may still have changed a property (colour, frozen flag,
    // page setup). It is not re-created: the replica replaces only its properties, so its objects
    // stay where they are. A rename and a property edit of the same record are two changes, and
    // the update names the record by its post-rename name.
    for layer in &after.layers {
        let Some(old) = matching_layer(before, renames, &layer.name) else { continue };
        if same_layer_properties(old, layer) {
            continue;
        }
        let id = registry.id(RecordKind::Layer, &layer.name);
        changes.push(Change::RecordUpdate { kind: RecordKind::Layer, id, name: layer.name.clone(), properties: serde_json::to_value(layer).ok() });
    }

    let renamed_from: HashSet<String> = renames.layouts.iter().map(|(from, _)| from.to_ascii_lowercase()).collect();
    let renamed_to: HashSet<String> = renames.layouts.iter().map(|(_, to)| to.to_ascii_lowercase()).collect();
    let old_layouts: HashMap<String, &cadcraft_doc::Layout> = before.layouts.iter().map(|l| (l.name.to_ascii_lowercase(), l)).collect();
    let new_layouts: HashMap<String, &cadcraft_doc::Layout> = after.layouts.iter().map(|l| (l.name.to_ascii_lowercase(), l)).collect();
    for layout in &before.layouts {
        let key = layout.name.to_ascii_lowercase();
        if !new_layouts.contains_key(&key) && !renamed_from.contains(&key) {
            let id = forgotten(registry, RecordKind::Layout, &layout.name);
            changes.push(Change::LayoutDelete { id, name: layout.name.clone() });
        }
    }
    for layout in &after.layouts {
        let key = layout.name.to_ascii_lowercase();
        if !old_layouts.contains_key(&key) && !renamed_to.contains(&key) {
            let id = registry.id(RecordKind::Layout, &layout.name);
            let properties = serde_json::to_value(layout).ok();
            changes.push(Change::LayoutCreate { id, name: layout.name.clone(), tab_order: layout.tab_order, properties });
        }
    }
    for (from, to) in &renames.layouts {
        let id = registry.renamed(RecordKind::Layout, from, to);
        changes.push(Change::LayoutRename { id, from: from.clone(), to: to.clone() });
    }
    for layout in &after.layouts {
        let Some(old) = matching_layout(before, renames, &layout.name) else { continue };
        if same_layout_properties(old, layout) {
            continue;
        }
        let id = registry.id(RecordKind::Layout, &layout.name);
        changes.push(Change::RecordUpdate { kind: RecordKind::Layout, id, name: layout.name.clone(), properties: serde_json::to_value(layout).ok() });
    }

    // Blocks carry their own objects, so an unchanged definition is skipped by its `Arc` and a
    // changed one travels whole. They are last in the table changes and therefore before every
    // entity change: a replica that creates a reference after this set already has the block.
    let old_blocks: HashMap<String, &Arc<cadcraft_doc::Block>> = before.blocks.iter().map(|(k, b)| (k.to_ascii_lowercase(), b)).collect();
    let new_blocks: HashMap<String, &Arc<cadcraft_doc::Block>> = after.blocks.iter().map(|(k, b)| (k.to_ascii_lowercase(), b)).collect();
    for old in before.blocks.values() {
        match new_blocks.get(&old.name.to_ascii_lowercase()) {
            None => changes.push(Change::BlockDelete { name: old.name.clone() }),
            Some(new) if !Arc::ptr_eq(old, new) && **old != ***new => changes.push(block_change(new)),
            Some(_) => {}
        }
    }
    for block in after.blocks.values() {
        if !old_blocks.contains_key(&block.name.to_ascii_lowercase()) {
            changes.push(block_change(block));
        }
    }
    changes
}

/// The changes to a plain named table: creations, renames, property updates and deletions.
///
/// None of these records (an annotation scale, a plot style table, a linetype, a text style, a
/// dimension, multileader or table style) has objects of its own, so its deletion has no cascade
/// to sequence: `diff_all` still puts it among the table deletions at the end, where nothing in
/// the set can still name it.
fn diff_records<T: NamedRecord + Serialize>(
    kind: RecordKind,
    before: &[T],
    after: &[T],
    renames: &[(String, String)],
    registry: &mut TableRegistry,
) -> Vec<Change> {
    let mut changes = Vec::new();
    let renamed_from: HashSet<String> = renames.iter().map(|(from, _)| from.to_ascii_lowercase()).collect();
    let renamed_to: HashSet<String> = renames.iter().map(|(_, to)| to.to_ascii_lowercase()).collect();
    let old: HashMap<String, &T> = before.iter().map(|record| (record.name().to_ascii_lowercase(), record)).collect();
    let new: HashMap<String, &T> = after.iter().map(|record| (record.name().to_ascii_lowercase(), record)).collect();
    for record in before {
        let key = record.name().to_ascii_lowercase();
        if !new.contains_key(&key) && !renamed_from.contains(&key) {
            let id = forgotten(registry, kind, record.name());
            changes.push(Change::TableDelete { kind, id, name: record.name().into() });
        }
    }
    for record in after {
        let key = record.name().to_ascii_lowercase();
        if !old.contains_key(&key) && !renamed_to.contains(&key) {
            let id = registry.id(kind, record.name());
            changes.push(Change::TableCreate { kind, id, name: record.name().into(), properties: serde_json::to_value(record).ok() });
        }
    }
    for (from, to) in renames {
        let id = registry.renamed(kind, from, to);
        changes.push(Change::TableRename { kind, id, from: from.clone(), to: to.clone() });
    }
    // A rename carries the two names only; a property edit in the same step is its own change,
    // named by the post-rename name, as for layers.
    for record in after {
        let Some(previous) = matching_record(before, renames, record.name()) else { continue };
        let mut probe = previous.clone();
        probe.set_name(record.name().into());
        if probe == *record {
            continue;
        }
        let id = registry.id(kind, record.name());
        changes.push(Change::RecordUpdate { kind, id, name: record.name().into(), properties: serde_json::to_value(record).ok() });
    }
    changes
}

/// The record of `before` that `name` in `after` stands for, following a rename when there is one.
fn matching_record<'a, T: NamedRecord>(before: &'a [T], renames: &[(String, String)], name: &str) -> Option<&'a T> {
    if let Some(record) = before.iter().find(|record| record.name().eq_ignore_ascii_case(name)) {
        return Some(record);
    }
    let from = renames.iter().find(|(_, to)| to.eq_ignore_ascii_case(name)).map(|(from, _)| from)?;
    before.iter().find(|record| record.name().eq_ignore_ascii_case(from))
}

/// The change that carries `block` whole: its properties (`Block` serializes without its
/// entities) and its objects in draw order.
fn block_change(block: &cadcraft_doc::Block) -> Change {
    Change::BlockCreate {
        name: block.name.clone(),
        properties: serde_json::to_value(block).unwrap_or(serde_json::Value::Null),
        entities: block.entities.iter().map(|entity| (**entity).clone()).collect(),
    }
}

/// Forget a deleted record, or give it an identifier and a tombstone when the registry had not
/// seen it: a name deleted on first sight must not hand the same identifier to a later record.
fn forgotten(registry: &mut TableRegistry, kind: RecordKind, name: &str) -> crate::table::RecordId {
    if let Some(id) = registry.forget(kind, name) {
        return id;
    }
    let id = registry.id(kind, name);
    let _ = registry.forget(kind, name);
    id
}

/// The record of `before` that `name` in `after` stands for, following a rename when there is one.
fn matching_layer<'a>(before: &'a Drawing, renames: &TableRenames, name: &str) -> Option<&'a cadcraft_doc::Layer> {
    if let Some(layer) = before.layers.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
        return Some(layer);
    }
    let from = renames.layers.iter().find(|(_, to)| to.eq_ignore_ascii_case(name)).map(|(from, _)| from)?;
    before.layers.iter().find(|l| l.name.eq_ignore_ascii_case(from))
}

/// The layout of `before` that `name` in `after` stands for, following a rename when there is one.
fn matching_layout<'a>(before: &'a Drawing, renames: &TableRenames, name: &str) -> Option<&'a cadcraft_doc::Layout> {
    if let Some(layout) = before.layouts.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
        return Some(layout);
    }
    let from = renames.layouts.iter().find(|(_, to)| to.eq_ignore_ascii_case(name)).map(|(from, _)| from)?;
    before.layouts.iter().find(|l| l.name.eq_ignore_ascii_case(from))
}

/// Whether `after` changed only the name of `before` (which a rename carries) or nothing at all.
fn same_layer_properties(before: &cadcraft_doc::Layer, after: &cadcraft_doc::Layer) -> bool {
    let mut probe = before.clone();
    probe.name = after.name.clone();
    probe == *after
}

/// Whether `after` changed only the name or objects of `before`: the properties are what a
/// `RecordUpdate` carries, so they are what this compares.
fn same_layout_properties(before: &cadcraft_doc::Layout, after: &cadcraft_doc::Layout) -> bool {
    before.tab_order == after.tab_order
        && before.page == after.page
        && before.view == after.view
        && before.ucs == after.ucs
        && before.limits == after.limits
}

/// The layers that exist in `before` and not in `after` and were not renamed: their objects are
/// removed by the layer's own change, so they must not be sent as entity deletions as well.
fn deleted_layers(before: &Drawing, after: &Drawing, renames: &TableRenames) -> HashSet<String> {
    let kept: HashSet<String> = after.layers.iter().map(|l| l.name.to_ascii_lowercase()).collect();
    let renamed: HashSet<String> = renames.layers.iter().map(|(from, _)| from.to_ascii_lowercase()).collect();
    before.layers.iter().map(|l| l.name.to_ascii_lowercase()).filter(|name| !kept.contains(name) && !renamed.contains(name)).collect()
}

/// The spaces to compare, paired across a layout rename.
fn paired_spaces(before: &Drawing, after: &Drawing, renames: &TableRenames) -> Vec<(Space, Space)> {
    let mut pairs = vec![(Space::Model, Space::Model)];
    for layout in &after.layouts {
        let old_name = renames
            .layouts
            .iter()
            .find(|(_, to)| to.eq_ignore_ascii_case(&layout.name))
            .map(|(from, _)| from.clone())
            .unwrap_or_else(|| layout.name.clone());
        // The rename's own spelling is only a hint: every other layout lookup is case-insensitive,
        // so the space is paired with the layout the drawing actually holds (CodeRabbit on #2937).
        if let Some(old) = before.layouts.iter().find(|l| l.name.eq_ignore_ascii_case(&old_name)) {
            pairs.push((Space::Paper(old.name.clone()), Space::Paper(layout.name.clone())));
        }
    }
    pairs
}

/// The entities of one space, with table cascades already accounted for.
fn diff_space(
    before: &Drawing,
    after: &Drawing,
    old_space: &Space,
    new_space: &Space,
    deleted_layers: &HashSet<String>,
    renames: &TableRenames,
) -> Result<Vec<Change>, CollabError> {
    let old = before.space(old_space).ok_or_else(|| CollabError::NoSpace(old_space.clone()))?;
    let new = after.space(new_space).ok_or_else(|| CollabError::NoSpace(new_space.clone()))?;
    if old_space == new_space && old.same_as(new) {
        return Ok(Vec::new());
    }
    let gone = |entity: &Entity| deleted_layers.contains(&entity.common.layer.to_ascii_lowercase());

    let old_order: Vec<&Arc<Entity>> = old.iter().collect();
    let new_order: Vec<&Arc<Entity>> = new.iter().collect();
    let old_by_handle: HashMap<Handle, &Arc<Entity>> = old_order.iter().map(|e| (e.handle, *e)).collect();
    let new_by_handle: HashMap<Handle, &Arc<Entity>> = new_order.iter().map(|e| (e.handle, *e)).collect();

    let mut changes = Vec::new();
    let mut order = OrderSim::with_order(old_order.iter().map(|e| e.handle));
    for e in &old_order {
        // An entity that leaves this space is deleted from here even when its old layer is
        // deleted: the layer's cascade is deferred, so a survivor that moved elsewhere would
        // otherwise be created while its old copy still exists, and `apply` rejects the duplicate.
        let survives = after.entity(e.handle).is_some();
        if !new_by_handle.contains_key(&e.handle) && (!gone(e) || survives) {
            changes.push(Change::EntityDelete { handle: e.handle });
            order.remove(e.handle);
        }
    }

    // Creations, in draw order: each is anchored to the entity drawn just below it in the new
    // order, which is either one that already exists or one created earlier in this loop.
    let mut below: Option<Handle> = None;
    for e in &new_order {
        if !old_by_handle.contains_key(&e.handle) {
            let anchor = match below {
                Some(handle) => Anchor::After { handle },
                None => Anchor::Bottom,
            };
            changes.push(Change::EntityCreate { space: new_space.clone(), handle: e.handle, order: anchor, entity: e.as_ref().clone() });
            match below {
                Some(handle) => order.insert_after(handle, e.handle),
                None => order.insert_bottom(e.handle),
            }
        }
        below = Some(e.handle);
    }

    for e in &new_order {
        let Some(previous) = old_by_handle.get(&e.handle) else { continue };
        if gone(e) || explained_by_rename(previous, e, renames) {
            continue;
        }
        changes.push(Change::EntityReplace { handle: e.handle, entity: e.as_ref().clone() });
    }

    // Moves, from the bottom of the new order upwards: each entity is placed directly above its
    // predecessor there unless the simulated order already has it there. Processing the new order
    // (not a set of changed predecessors) is what carries an entity along when the one below it
    // moves, and what puts a creation above its anchor's final position rather than its position
    // at creation time.
    let mut placed: Option<Handle> = None;
    for e in &new_order {
        let already = match placed {
            Some(previous) => order.follows(previous, e.handle),
            None => order.is_bottom(e.handle),
        };
        if !already {
            let anchor = match placed {
                Some(previous) => Anchor::After { handle: previous },
                None => Anchor::Bottom,
            };
            changes.push(Change::EntityOrder { handle: e.handle, order: anchor });
            order.remove(e.handle);
            match placed {
                Some(previous) => order.insert_after(previous, e.handle),
                None => order.insert_bottom(e.handle),
            }
        }
        placed = Some(e.handle);
    }
    Ok(changes)
}

/// The draw order being built, as the applied changes will leave it.
///
/// A doubly linked list over the space's handles: inserting or removing a handle costs nothing
/// beyond its neighbours, and "is `e` directly above `previous`?" is one lookup, so a diff stays
/// linear in the number of entities instead of searching a `Vec` for every move.
#[derive(Default)]
struct OrderSim {
    next: HashMap<Handle, Option<Handle>>,
    previous: HashMap<Handle, Option<Handle>>,
    bottom: Option<Handle>,
}

impl OrderSim {
    fn with_order(order: impl Iterator<Item = Handle>) -> Self {
        let handles: Vec<Handle> = order.collect();
        let mut sim = OrderSim::default();
        for (i, handle) in handles.iter().enumerate() {
            sim.previous.insert(*handle, i.checked_sub(1).map(|j| handles[j]));
            sim.next.insert(*handle, handles.get(i + 1).copied());
        }
        sim.bottom = handles.first().copied();
        sim
    }

    fn remove(&mut self, handle: Handle) {
        if !self.previous.contains_key(&handle) {
            return;
        }
        let previous = self.previous.remove(&handle).flatten();
        let next = self.next.remove(&handle).flatten();
        match previous {
            Some(previous) => {
                self.next.insert(previous, next);
            }
            None => self.bottom = next,
        }
        if let Some(next) = next {
            self.previous.insert(next, previous);
        }
    }

    fn insert_after(&mut self, below: Handle, handle: Handle) {
        let next = self.next.get(&below).copied().flatten();
        self.previous.insert(handle, Some(below));
        self.next.insert(handle, next);
        self.next.insert(below, Some(handle));
        if let Some(next) = next {
            self.previous.insert(next, Some(handle));
        }
    }

    fn insert_bottom(&mut self, handle: Handle) {
        let old_bottom = self.bottom;
        self.bottom = Some(handle);
        self.previous.insert(handle, None);
        self.next.insert(handle, old_bottom);
        if let Some(old_bottom) = old_bottom {
            self.previous.insert(old_bottom, Some(handle));
        }
    }

    fn follows(&self, below: Handle, handle: Handle) -> bool {
        self.next.get(&below).copied().flatten() == Some(handle)
    }

    fn is_bottom(&self, handle: Handle) -> bool {
        self.bottom == Some(handle)
    }
}
