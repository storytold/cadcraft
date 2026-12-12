use cadcraft_doc::color::Color;
use cadcraft_doc::geom::{Vec2, Vec3};
use cadcraft_doc::{
    Common, Constraint, ConstraintKind, DistAxis, Drawing, Entity, EntityKind, GeomRef, HVal, Handle, Layer, Layout, Linetype, Parameter, Parametric,
    PlotStyle, PlotStyleTable, Point, Space, Sub, Text, TextStyle, Ucs,
};

use crate::{Anchor, Change, CollabError, RecordId, RecordKind, TableRegistry, TableRenames, apply, diff, diff_tables};

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn add(drawing: &mut Drawing, space: &Space, x: f64) -> Handle {
    drawing.add(space, Common::default(), point(x)).unwrap()
}

/// `before` with three points, `after` with one edited, one created between the others and one
/// deleted.
fn sample() -> (Drawing, Drawing) {
    let mut before = Drawing::new_metric();
    let a = add(&mut before, &Space::Model, 1.0);
    let b = add(&mut before, &Space::Model, 2.0);
    let _c = add(&mut before, &Space::Model, 3.0);
    let mut after = before.clone();
    after.modify_entity(a, |e| e.common.color = Color::Index(4)).unwrap();
    let d = add(&mut after, &Space::Model, 4.0);
    assert!(after.model.move_next_to(d, b, true));
    after.remove_entity(b).unwrap();
    (before, after)
}

#[test]
fn diff_and_apply_round_trip() {
    let (before, after) = sample();
    let changes = diff(&before, &after, &Space::Model).unwrap();
    assert!(!changes.is_empty());
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert_eq!(applied.entity_count(), after.entity_count());
}

#[test]
fn a_block_definition_travels_with_its_objects() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    let mut block = cadcraft_doc::Block::new("DOOR");
    let line = after.new_handle();
    block.entities.push(Entity::new(line, point(1.0)));
    after.blocks.insert("DOOR".into(), std::sync::Arc::new(block));

    let mut registry = crate::TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &crate::TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::BlockCreate { name, entities, .. } if name == "DOOR" && entities.len() == 1)), "{changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.blocks, after.blocks, "the definition and its objects arrived");
    assert!(applied.handseed > line.0, "a later allocation cannot reuse the block's handle");

    // Removing it travels too: an undo of the creation would otherwise leave it behind.
    let changes = crate::diff_all(&applied, &before, &mut registry, &crate::TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::BlockDelete { name } if name == "DOOR")), "{changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert!(applied.blocks.is_empty());
}

#[test]
fn a_change_set_round_trips_through_json() {
    let (before, after) = sample();
    let changes = diff(&before, &after, &Space::Model).unwrap();
    let json = serde_json::to_string(&changes).unwrap();
    let decoded: Vec<Change> = serde_json::from_str(&json).unwrap();
    assert_eq!(changes, decoded);
    let mut applied = before.clone();
    apply(&mut applied, &decoded).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
}

#[test]
fn a_new_draw_order_is_a_move_not_a_rebuild() {
    let mut before = Drawing::new_metric();
    let a = add(&mut before, &Space::Model, 1.0);
    let b = add(&mut before, &Space::Model, 2.0);
    let _c = add(&mut before, &Space::Model, 3.0);
    let mut after = before.clone();
    assert!(after.model.bring_to_front(a));
    let changes = diff(&before, &after, &Space::Model).unwrap();
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|c| matches!(c, Change::EntityOrder { .. })), "a move must not be a rebuild: {changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert_eq!(applied.model.last().map(|e| e.handle), Some(a));
    assert_eq!(applied.model.iter().next().map(|e| e.handle), Some(b));
}

#[test]
fn paper_space_changes_are_separate_from_model_space() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Sheet1", 1));
    let sheet = Space::Paper("Sheet1".into());
    let a = add(&mut before, &sheet, 1.0);
    let mut after = before.clone();
    after.modify_entity(a, |e| e.common.color = Color::Index(5)).unwrap();
    let b = add(&mut after, &sheet, 2.0);

    assert!(diff(&before, &after, &Space::Model).unwrap().is_empty());
    let changes = diff(&before, &after, &sheet).unwrap();
    assert_eq!(changes.len(), 2);
    match changes.iter().find(|c| matches!(c, Change::EntityCreate { .. })) {
        Some(Change::EntityCreate { space, handle, .. }) => {
            assert_eq!(space, &sheet);
            assert_eq!(*handle, b);
        }
        other => panic!("expected a creation in the sheet, got {other:?}"),
    }
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&sheet), after.space(&sheet));
}

#[test]
fn a_missing_anchor_is_refused() {
    let mut drawing = Drawing::new_metric();
    let h = add(&mut drawing, &Space::Model, 1.0);
    let change = Change::EntityOrder { handle: h, order: Anchor::After { handle: Handle(999) } };
    assert_eq!(apply(&mut drawing, &[change]), Err(CollabError::NoAnchor(Handle(999))));
}

#[test]
fn an_operation_context_round_trips_through_json() {
    let context = crate::OpContext::in_space(Space::Paper("Sheet1".into()));
    let json = serde_json::to_string(&context).unwrap();
    assert_eq!(json, r#"{"space":{"paper":"Sheet1"}}"#);
    let decoded: crate::OpContext = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, context);

    let model: crate::OpContext = serde_json::from_str(r#"{"space":"model","selection":[42]}"#).unwrap();
    assert_eq!(model.space, Space::Model);
    assert_eq!(model.selection, Some(vec![Handle(42)]));

    // The author's layer travels with the operation, and an operation without one stays short.
    let on_layer = crate::OpContext::in_space(Space::Model).on_layer("WALLS");
    let json = serde_json::to_string(&on_layer).unwrap();
    assert_eq!(json, r#"{"space":"model","clay":"WALLS"}"#);
    assert_eq!(serde_json::from_str::<crate::OpContext>(&json).unwrap(), on_layer);
    assert!(!json.contains("selection"));
}

#[test]
fn renaming_a_layer_is_one_change_without_replacing_its_objects() {
    let mut before = Drawing::new_metric();
    before.layers.push(cadcraft_doc::Layer::new("WALLS"));
    for i in 0..5 {
        before.add(&Space::Model, Common { layer: "WALLS".into(), ..Default::default() }, point(f64::from(i))).unwrap();
    }
    let mut renamed = before.clone();
    crate::table::rename_layer(&mut renamed, "WALLS", "WALLS-2").unwrap();

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let renames = crate::TableRenames { layers: vec![("WALLS".into(), "WALLS-2".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();

    assert_eq!(changes.len(), 1, "a rename is one change, not five replacements: {changes:?}");
    assert!(matches!(&changes[0], Change::TableRename { from, to, .. } if from == "WALLS" && to == "WALLS-2"));

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), renamed.space(&Space::Model));
    assert_eq!(applied.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>(), renamed.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>());
}

#[test]
fn deleting_a_layer_takes_its_objects_in_one_change() {
    let mut before = Drawing::new_metric();
    before.layers.push(cadcraft_doc::Layer::new("TEMP"));
    let h = before.add(&Space::Model, Common { layer: "TEMP".into(), ..Default::default() }, point(1.0)).unwrap();
    let mut after = before.clone();
    crate::table::delete_layer(&mut after, "TEMP").unwrap();

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &crate::TableRenames::default()).unwrap();

    assert!(
        matches!(changes.as_slice(), [Change::TableDelete { name, .. }] if name == "TEMP"),
        "one layer deletion, no entity deletions: {changes:?}"
    );
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert!(applied.entity(h).is_none());
    assert!(applied.layers.iter().all(|l| l.name != "TEMP"));
}

#[test]
fn a_new_layer_is_created_before_the_objects_on_it() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.layers.push(cadcraft_doc::Layer::new("NEW"));
    after.add(&Space::Model, Common { layer: "NEW".into(), ..Default::default() }, point(1.0)).unwrap();

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &crate::TableRenames::default()).unwrap();
    match changes.first() {
        Some(Change::TableCreate { name, .. }) => assert_eq!(name, "NEW"),
        other => panic!("the layer must come first, got {other:?}"),
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert!(applied.layers.iter().any(|l| l.name == "NEW"));
}

#[test]
fn renaming_a_layout_keeps_its_entities() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Plan", 1));
    before.add(&Space::Paper("Plan".into()), Common::default(), point(1.0)).unwrap();
    let mut after = before.clone();
    let layout = after.layouts.iter_mut().find(|l| l.name == "Plan").unwrap();
    layout.name = "Sheet".into();

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let renames = crate::TableRenames { layouts: vec![("Plan".into(), "Sheet".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &after, &mut registry, &renames).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::LayoutRename { from, to, .. } if from == "Plan" && to == "Sheet")));
    assert!(!changes.iter().any(|c| matches!(c, Change::EntityDelete { .. })), "a layout rename keeps its objects: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Paper("Sheet".into())), after.space(&Space::Paper("Sheet".into())));
}

/// A rename that only changes the casing is one rename, not a collision with the layout it
/// renames: the duplicate check must skip the layout being renamed, as the layer's check does
/// (CodeRabbit on #2935).
#[test]
fn a_case_only_layout_rename_is_one_rename() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Plan", 1));
    before.add(&Space::Paper("Plan".into()), Common::default(), point(1.0)).unwrap();
    let mut after = before.clone();
    after.layouts.iter_mut().find(|l| l.name == "Plan").unwrap().name = "PLAN".into();

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let renames = crate::TableRenames { layouts: vec![("Plan".into(), "PLAN".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &after, &mut registry, &renames).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::LayoutRename { from, to, .. } if from == "Plan" && to == "PLAN")), "{changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    let names: Vec<&str> = applied.layouts.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names.iter().filter(|name| name.eq_ignore_ascii_case("plan")).count(), 1, "the layout is renamed, not duplicated: {names:?}");
    assert!(names.contains(&"PLAN"), "the drawing's spelling of the new name: {names:?}");
    assert_eq!(applied.space(&Space::Paper("PLAN".into())), after.space(&Space::Paper("PLAN".into())));
}

#[test]
fn deleting_a_layout_removes_its_space_and_its_objects() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Old", 1));
    let h = before.add(&Space::Paper("Old".into()), Common::default(), point(1.0)).unwrap();
    let mut after = before.clone();
    after.layouts.retain(|l| l.name != "Old");

    let mut registry = crate::TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &crate::TableRenames::default()).unwrap();
    assert!(matches!(changes.as_slice(), [Change::LayoutDelete { name, .. }] if name == "Old"), "{changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert!(applied.layouts.iter().all(|l| l.name != "Old"));
    assert!(applied.entity(h).is_none());
}

/// Surface 4: a change set never recodes a part of the file the model does not cover, so the
/// drawing's `foreign` record of those parts is left exactly as it was.
#[test]
fn a_change_set_leaves_foreign_file_data_alone() {
    let mut before = Drawing::new_metric();
    let mut foreign = cadcraft_doc::foreign::Foreign::default();
    foreign.objects.push(cadcraft_doc::foreign::ForeignObject { handle: Handle(0x7FFF), kind: "XRECORD".into(), tags: Vec::new() });
    before.foreign = std::sync::Arc::new(foreign);
    let a = add(&mut before, &Space::Model, 1.0);
    let mut after = before.clone();
    after.modify_entity(a, |e| e.common.color = Color::Index(2)).unwrap();

    let changes = diff(&before, &after, &Space::Model).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert!(std::sync::Arc::ptr_eq(&applied.foreign, &before.foreign), "the unmodelled file data is not rebuilt");
    assert_eq!(applied.foreign, after.foreign);
}

#[test]
fn a_layer_with_an_empty_name_is_refused() {
    let mut drawing = Drawing::new_metric();
    let before = drawing.layers.len();
    let create = Change::TableCreate { kind: crate::RecordKind::Layer, id: crate::RecordId(1), name: "  ".into(), properties: None };

    assert!(matches!(apply(&mut drawing, &[create]), Err(CollabError::InvalidName(_))));
    assert_eq!(drawing.layers.len(), before, "a change that does not fit changes nothing after it");
}

#[test]
fn an_empty_context_names_model_space() {
    let context: crate::OpContext = serde_json::from_str("{}").unwrap();
    assert_eq!(context.space, Space::Model, "a client that names no space draws in model space");
    assert_eq!(context.clay, None);
}

#[test]
fn created_layers_follow_the_drawing_order() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.layers.push(Layer { name: "Zed".into(), ..Layer::default() });
    after.layers.push(Layer { name: "Able".into(), ..Layer::default() });

    let changes = diff_tables(&before, &after, &mut TableRegistry::new(), &TableRenames::default());
    let created: Vec<&str> = changes
        .iter()
        .filter_map(|change| match change {
            Change::TableCreate { kind: RecordKind::Layer, name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(created, ["Zed", "Able"], "a change list is stable between runs");
}

#[test]
fn a_layer_deleted_on_first_sight_leaves_a_tombstone() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.layers.retain(|layer| layer.name != "Defpoints");

    let mut registry = TableRegistry::new();
    let changes = diff_tables(&before, &after, &mut registry, &TableRenames::default());
    assert!(changes.iter().any(|change| matches!(change, Change::TableDelete { name, .. } if name == "Defpoints")));
    assert!(registry.tombstone(RecordKind::Layer, "Defpoints").is_some(), "a deletion the registry had not seen is remembered");
}

#[test]
fn a_remote_layer_delete_moves_the_current_layer_to_zero() {
    let mut drawing = Drawing::new_metric();
    drawing.layers.push(Layer { name: "TEMP".into(), ..Layer::default() });
    drawing.header.set_str("CLAYER", "TEMP");
    let delete = Change::TableDelete { kind: RecordKind::Layer, id: RecordId(99), name: "TEMP".into() };

    apply(&mut drawing, &[delete]).unwrap();
    assert_eq!(drawing.header.str("CLAYER", "0"), "0");
    assert!(drawing.layers.iter().all(|layer| !layer.name.eq_ignore_ascii_case("TEMP")));
}

/// A record's objects go with it, and so does every reference to them: the cascade follows the
/// removed handles, not their positions in a table.
#[test]
fn deleting_a_layer_cascades_objects_constraints_groups_and_clips() {
    let mut drawing = Drawing::new_metric();
    drawing.layers.push(Layer { name: "TEMP".into(), ..Layer::default() });
    let a = drawing.add(&Space::Model, Common { layer: "TEMP".into(), ..Common::default() }, point(1.0)).unwrap();
    let b = drawing.add(&Space::Model, Common { layer: "TEMP".into(), ..Common::default() }, point(2.0)).unwrap();
    let kept = add(&mut drawing, &Space::Model, 3.0);
    drawing.constraints.push(Constraint {
        id: 7,
        kind: ConstraintKind::Fix,
        refs: vec![GeomRef::whole(a)],
        name: String::new(),
        expr: String::new(),
    });
    drawing.groups.push(cadcraft_doc::Group {
        name: "Parts".into(),
        description: String::new(),
        selectable: true,
        members: vec![a, b, kept],
    });
    let mut viewport = cadcraft_doc::Viewport::default();
    viewport.clip = Some(a);
    let layout = drawing.layouts.first_mut().expect("a layout");
    layout.entities.push(Entity::new(Handle(900), EntityKind::Viewport(viewport)));

    let delete = Change::TableDelete { kind: RecordKind::Layer, id: RecordId(99), name: "TEMP".into() };
    apply(&mut drawing, &[delete]).unwrap();

    assert!(drawing.constraints.is_empty(), "the constraint named a removed object");
    assert_eq!(drawing.groups[0].members, vec![kept], "only the surviving member stays");
    let clipped = drawing.layouts[0].entities.iter().find_map(|entity| match &entity.kind {
        EntityKind::Viewport(viewport) => Some(viewport.clip),
        _ => None,
    });
    assert_eq!(clipped, Some(None), "the clip boundary went with its object");
    assert!(drawing.entity(a).is_none() && drawing.entity(b).is_none());
    assert!(drawing.entity(kept).is_some());
}

#[test]
fn deleting_a_layout_cascades_references_to_its_objects() {
    let mut drawing = Drawing::new_metric();
    let survivor = add(&mut drawing, &Space::Model, 1.0);
    let mut layout = Layout::new("Sheet", 2);
    layout.entities.push(Entity::new(Handle(910), point(2.0)));
    drawing.layouts.push(layout);
    drawing.constraints.push(Constraint {
        id: 8,
        kind: ConstraintKind::Fix,
        refs: vec![GeomRef::whole(Handle(910))],
        name: String::new(),
        expr: String::new(),
    });
    drawing.groups.push(cadcraft_doc::Group {
        name: "Parts".into(),
        description: String::new(),
        selectable: true,
        members: vec![Handle(910), survivor],
    });

    apply(&mut drawing, &[Change::LayoutDelete { id: RecordId(3), name: "Sheet".into() }]).unwrap();

    assert!(drawing.layouts.iter().all(|layout| layout.name != "Sheet"));
    assert!(drawing.constraints.is_empty(), "the constraint named a removed object");
    assert_eq!(drawing.groups[0].members, vec![survivor]);
}

/// A name that leaves the drawing keeps its identity as a tombstone, so a record later created
/// under the same name is a different record (ADR 0002).
#[test]
fn a_deleted_name_does_not_lend_its_identity_to_a_later_record() {
    let mut drawing = Drawing::new_metric();
    drawing.layers.push(Layer { name: "TEMP".into(), ..Layer::default() });
    let mut registry = TableRegistry::new();
    registry.reconcile(&drawing);
    let first = registry.id(RecordKind::Layer, "TEMP");
    drawing.layers.retain(|layer| !layer.name.eq_ignore_ascii_case("TEMP"));
    registry.prune(&drawing);
    drawing.layers.push(Layer { name: "TEMP".into(), ..Layer::default() });
    assert_ne!(registry.id(RecordKind::Layer, "TEMP"), first);
}

#[test]
fn a_created_layout_keeps_its_saved_ucs() {
    let mut drawing = Drawing::new_metric();
    let mut layout = Layout::new("Sheet", 2);
    layout.ucs =
        Some(Ucs { name: "UCS1".into(), origin: Vec3::new(1.0, 2.0, 0.0), x_axis: Vec3::new(1.0, 0.0, 0.0), y_axis: Vec3::new(0.0, 1.0, 0.0) });
    let properties = serde_json::to_value(&layout).unwrap();
    let create = Change::LayoutCreate { id: RecordId(1), name: "Sheet".into(), tab_order: 2, properties: Some(properties) };

    apply(&mut drawing, &[create]).unwrap();
    let created = drawing.layouts.iter().find(|l| l.name == "Sheet").unwrap();
    assert_eq!(created.ucs, layout.ucs);
}

/// A property edit of a layer that exists in both states travels as one update, not as a
/// delete-and-create: the layer's objects must stay where they are.
#[test]
fn a_layer_property_edit_reaches_the_replica() {
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("WALLS"));
    let mut after = before.clone();
    let layer = after.layers.iter_mut().find(|l| l.name == "WALLS").unwrap();
    layer.color = Color::Index(3);
    layer.frozen = true;

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::RecordUpdate { kind: RecordKind::Layer, name, .. } if name == "WALLS")), "{changes:?}");
    assert!(
        !changes.iter().any(|c| matches!(c, Change::TableCreate { .. } | Change::TableDelete { .. })),
        "a property edit is not a recreate: {changes:?}"
    );

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.layers, after.layers);
}

/// A layout's page setup is part of the change set too.
#[test]
fn a_layout_property_edit_reaches_the_replica() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Sheet", 1));
    let mut after = before.clone();
    let layout = after.layouts.iter_mut().find(|l| l.name == "Sheet").unwrap();
    layout.tab_order = 4;
    layout.limits = Some((cadcraft_doc::geom::Vec2::new(0.0, 0.0), cadcraft_doc::geom::Vec2::new(100.0, 50.0)));

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::RecordUpdate { kind: RecordKind::Layout, name, .. } if name == "Sheet")), "{changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.layouts, after.layouts);
}

/// A rename carries only the two names, so a property edit in the same step needs its own change
/// after the rename.
#[test]
fn a_renamed_layer_keeps_its_property_edit() {
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("WALLS"));
    let mut after = before.clone();
    crate::table::rename_layer(&mut after, "WALLS", "WALLS-2").unwrap();
    after.layers.iter_mut().find(|l| l.name == "WALLS-2").unwrap().color = Color::Index(5);

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let renames = TableRenames { layers: vec![("WALLS".into(), "WALLS-2".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &after, &mut registry, &renames).unwrap();

    let rename = changes.iter().position(|c| matches!(c, Change::TableRename { .. })).unwrap();
    let update = changes.iter().position(|c| matches!(c, Change::RecordUpdate { .. })).unwrap();
    assert!(rename < update, "the update names the record by its new name: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.layers.iter().find(|l| l.name == "WALLS-2").map(|l| l.color), Some(Color::Index(5)));
}

/// `laymrg` moves a survivor off TEMP and deletes TEMP: the survivor's replacement must land
/// before the layer's cascade, or the replica loses it.
#[test]
fn a_layer_merge_keeps_the_entities_it_moved() {
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("TEMP"));
    let moved = before.add(&Space::Model, Common { layer: "TEMP".into(), ..Default::default() }, point(1.0)).unwrap();
    let removed = before.add(&Space::Model, Common { layer: "TEMP".into(), ..Default::default() }, point(2.0)).unwrap();

    let mut after = before.clone();
    after.modify_entity(moved, |e| e.common.layer = "0".into()).unwrap();
    after.remove_entity(removed).unwrap();
    after.layers.retain(|l| l.name != "TEMP");

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();

    let replace = changes.iter().position(|c| matches!(c, Change::EntityReplace { handle, .. } if *handle == moved)).unwrap();
    let delete = changes.iter().position(|c| matches!(c, Change::TableDelete { .. })).unwrap();
    assert!(replace < delete, "the survivor moves before the cascade: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.entity(moved).map(|e| e.common.layer.clone()), Some("0".into()));
    assert!(applied.entity(removed).is_none());
    assert!(applied.layers.iter().all(|l| !l.name.eq_ignore_ascii_case("TEMP")));
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
}

/// `chspace` keeps the handle: the old-span copy must be deleted before the new span creates it,
/// in either direction.
#[test]
fn a_cross_space_transfer_deletes_before_it_creates() {
    let sheet = Space::Paper("Sheet".into());
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Sheet", 1));
    let to_model = add(&mut before, &sheet, 1.0);
    let to_paper = add(&mut before, &Space::Model, 2.0);

    let mut after = before.clone();
    for (handle, from, to) in [(to_model, sheet.clone(), Space::Model), (to_paper, Space::Model, sheet.clone())] {
        let entity = after.space(&from).unwrap().get(handle).unwrap().as_ref().clone();
        after.remove_entity(handle).unwrap();
        after.space_mut(&to).unwrap().push(entity);
    }

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    for handle in [to_model, to_paper] {
        let delete = changes.iter().position(|c| matches!(c, Change::EntityDelete { handle: h } if *h == handle)).unwrap();
        let create = changes.iter().position(|c| matches!(c, Change::EntityCreate { handle: h, .. } if *h == handle)).unwrap();
        assert!(delete < create, "the old copy goes first: {changes:?}");
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert_eq!(applied.space(&sheet), after.space(&sheet));
}

/// H moves out of a layout that is deleted: the old copy must be deleted explicitly, because the
/// layout's cascade is deferred to the end and the new copy is created before it.
#[test]
fn a_transfer_out_of_a_deleted_layout_deletes_before_it_creates() {
    let sheet = Space::Paper("Sheet".into());
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Sheet", 1));
    let h = add(&mut before, &sheet, 1.0);

    let mut after = before.clone();
    after.layouts.retain(|l| l.name != "Sheet");
    let entity = before.space(&sheet).unwrap().get(h).unwrap().as_ref().clone();
    after.model.push(entity);

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let delete = changes.iter().position(|c| matches!(c, Change::EntityDelete { handle } if *handle == h));
    let create = changes.iter().position(|c| matches!(c, Change::EntityCreate { handle, .. } if *handle == h));
    assert!(delete.is_some(), "the old copy goes explicitly, not only through the cascade: {changes:?}");
    assert!(create.is_some(), "{changes:?}");
    assert!(delete < create, "the old copy goes before the new one: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert!(applied.layouts.iter().all(|l| l.name != "Sheet"));
}

/// A survivor leaves its space *and* its layer disappears: the layer's cascade is deferred to the
/// end, so the old copy must be deleted explicitly or the new copy meets its old handle in
/// `apply`.
#[test]
fn a_transfer_off_a_deleted_layer_deletes_before_it_creates() {
    let sheet = Space::Paper("Sheet".into());
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("TEMP"));
    before.layouts.push(Layout::new("Sheet", 1));
    let h = before.add(&sheet, Common { layer: "TEMP".into(), ..Default::default() }, point(1.0)).unwrap();

    let mut after = before.clone();
    let mut entity = before.space(&sheet).unwrap().get(h).unwrap().as_ref().clone();
    entity.common.layer = "0".into();
    after.remove_entity(h).unwrap();
    after.model.push(entity);
    after.layers.retain(|l| !l.name.eq_ignore_ascii_case("TEMP"));

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let delete = changes.iter().position(|c| matches!(c, Change::EntityDelete { handle } if *handle == h));
    let create = changes.iter().position(|c| matches!(c, Change::EntityCreate { handle, .. } if *handle == h));
    assert!(delete.is_some(), "the old copy goes explicitly, not only through the layer's cascade: {changes:?}");
    assert!(create.is_some(), "{changes:?}");
    assert!(delete < create, "the old copy goes before the new one: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.entity(h).map(|e| e.common.layer.clone()), Some("0".into()));
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert!(applied.layers.iter().all(|l| !l.name.eq_ignore_ascii_case("TEMP")));
}

/// The same survivor crossing a deleted layout *and* a deleted layer: the deferred cascades do
/// not stand in for the explicit delete here either.
#[test]
fn a_transfer_out_of_a_deleted_layout_and_layer_deletes_before_it_creates() {
    let sheet = Space::Paper("Sheet".into());
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("TEMP"));
    before.layouts.push(Layout::new("Sheet", 1));
    let h = before.add(&sheet, Common { layer: "TEMP".into(), ..Default::default() }, point(1.0)).unwrap();

    let mut after = before.clone();
    after.layouts.retain(|l| l.name != "Sheet");
    let mut entity = before.space(&sheet).unwrap().get(h).unwrap().as_ref().clone();
    entity.common.layer = "0".into();
    after.model.push(entity);
    after.layers.retain(|l| !l.name.eq_ignore_ascii_case("TEMP"));

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let delete = changes.iter().position(|c| matches!(c, Change::EntityDelete { handle } if *handle == h));
    let create = changes.iter().position(|c| matches!(c, Change::EntityCreate { handle, .. } if *handle == h));
    assert!(delete.is_some(), "the old copy goes explicitly, not only through the cascades: {changes:?}");
    assert!(create.is_some(), "{changes:?}");
    assert!(delete < create, "the old copy goes before the new one: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.entity(h).map(|e| e.common.layer.clone()), Some("0".into()));
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
    assert!(applied.layouts.iter().all(|l| l.name != "Sheet"));
}

/// An undo of a layout deletion recreates the sheet and the objects that were on it.
#[test]
fn a_recreated_layout_carries_its_objects() {
    let sheet = Space::Paper("Sheet".into());
    let mut with_sheet = Drawing::new_metric();
    with_sheet.layouts.push(Layout::new("Sheet", 1));
    add(&mut with_sheet, &sheet, 1.0);
    let mut deleted = with_sheet.clone();
    deleted.layouts.retain(|l| l.name != "Sheet");

    let mut registry = TableRegistry::new();
    registry.reconcile(&deleted);
    let changes = crate::diff_all(&deleted, &with_sheet, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::LayoutCreate { .. })), "{changes:?}");
    assert!(
        changes.iter().any(|c| matches!(c, Change::EntityCreate { space, .. } if space == &sheet)),
        "the sheet's objects travel with it: {changes:?}"
    );

    let mut applied = deleted.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.space(&sheet), with_sheet.space(&sheet));
}

/// "Bring P and U to front" over a two-entity selection: U moves because P below it moves, even
/// though U's predecessor among common entities did not change.
#[test]
fn moves_carry_the_entities_above_a_moved_one() {
    let mut before = Drawing::new_metric();
    let p = add(&mut before, &Space::Model, 1.0);
    let u = add(&mut before, &Space::Model, 2.0);
    let q = add(&mut before, &Space::Model, 3.0);
    let r = add(&mut before, &Space::Model, 4.0);
    let mut after = before.clone();
    for handle in [u, p, r, q] {
        assert!(after.model.send_to_back(handle));
    }

    let changes = diff(&before, &after, &Space::Model).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    let order: Vec<Handle> = applied.model.iter().map(|e| e.handle).collect();
    assert_eq!(order, [q, r, p, u]);
}

/// A creation anchored below an entity that moves later must end at the anchor's final position.
#[test]
fn a_created_entity_follows_its_final_anchor() {
    let mut before = Drawing::new_metric();
    let zero = add(&mut before, &Space::Model, 1.0);
    let one = add(&mut before, &Space::Model, 2.0);
    let mut after = before.clone();
    let two = add(&mut after, &Space::Model, 3.0);
    let three = add(&mut after, &Space::Model, 4.0);
    assert!(after.model.send_to_back(one));
    assert!(after.model.move_next_to(two, one, true));

    let changes = diff(&before, &after, &Space::Model).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    let order: Vec<Handle> = applied.model.iter().map(|e| e.handle).collect();
    assert_eq!(order, [one, two, zero, three]);
}

/// A layer name is the drawing's own spelling, including spaces: the change set must create it
/// under that exact name so property lookup and later entities find it.
#[test]
fn a_layer_name_keeps_the_drawing_spelling() {
    let mut drawing = Drawing::new_metric();
    let mut layer = Layer::new(" WALLS ");
    layer.color = Color::Index(2);
    let properties = serde_json::to_value(&layer).unwrap();
    let create = Change::TableCreate { kind: RecordKind::Layer, id: RecordId(7), name: " WALLS ".into(), properties: Some(properties) };

    apply(&mut drawing, &[create]).unwrap();
    let stored = drawing.layers.iter().find(|l| l.name == " WALLS ").unwrap();
    assert_eq!(stored.color, Color::Index(2), "the properties find the layer by the name it was created with");
}

/// A header setting travels as one change, a new variable arrives, and an undo removes it again.
#[test]
fn header_settings_travel_and_an_undo_removes_them() {
    let mut before = Drawing::new_metric();
    before.header.set_f64("LTSCALE", 1.0);
    let mut after = before.clone();
    after.header.set_f64("LTSCALE", 2.0);
    after.header.set_str("CUSTOMVAR", "on");

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(
        changes.iter().any(|c| matches!(c, Change::HeaderSet { name, value: Some(HVal::Real(v)) } if name == "LTSCALE" && *v == 2.0)),
        "{changes:?}"
    );
    assert!(
        changes.iter().any(|c| matches!(c, Change::HeaderSet { name, value: Some(HVal::Str(v)) } if name == "CUSTOMVAR" && v == "on")),
        "{changes:?}"
    );

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.header, after.header);

    // The undo removes the variable that did not exist before, rather than leaving it behind.
    let changes = crate::diff_all(&applied, &before, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::HeaderSet { name, value: None } if name == "CUSTOMVAR")), "{changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.header, before.header);
}

/// The saved view, the derived extents, the handle seed and the participant's current settings
/// stay local: syncing them would move another participant's camera, reuse handles or change the
/// layer and colour they draw with.
#[test]
fn the_view_extents_handles_and_current_settings_do_not_travel() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.header.set_saved_view(cadcraft_doc::geom::Vec2::new(5.0, 5.0), 10.0);
    after.header.set("EXTMIN", HVal::Point(cadcraft_doc::geom::Vec3::new(1.0, 2.0, 0.0)));
    after.header.set_str("CLAYER", "Walls");
    after.header.set_str("CECOLOR", "1");
    after.handseed += 100;

    let changes = crate::diff_all(&before, &after, &mut TableRegistry::new(), &TableRenames::default()).unwrap();
    assert!(!changes.iter().any(|c| matches!(c, Change::HeaderSet { .. })), "{changes:?}");
    assert!(!changes.iter().any(|c| matches!(c, Change::ActiveLayout { .. })), "{changes:?}");
}

/// The active layout is part of the file, so a replica follows it; a switch back to model space
/// travels as `None`.
#[test]
fn the_active_layout_travels_with_the_file() {
    let mut before = Drawing::new_metric();
    before.layouts.push(Layout::new("Sheet", 1));
    before.layouts.push(Layout::new("Plan", 2));
    let mut after = before.clone();
    after.active_layout = Some("SHEET".into());

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::ActiveLayout { name: Some(name) } if name == "SHEET")), "{changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.active_layout.as_deref(), Some("Sheet"), "the drawing's spelling wins");

    applied.active_layout = None;
    let changes = crate::diff_all(&after, &applied, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.as_slice(), [Change::ActiveLayout { name: None }]);
    let mut back = before.clone();
    apply(&mut back, &changes).unwrap();
    assert_eq!(back.active_layout, None);
}

/// A change that names a local variable or a missing layout is a protocol error: applying it
/// would desynchronise the replica, so the caller resynchronises instead.
#[test]
fn a_local_header_variable_and_a_missing_layout_are_refused() {
    let mut drawing = Drawing::new_metric();
    let local = Change::HeaderSet { name: "HANDSEED".into(), value: Some(HVal::Int(5)) };
    assert!(matches!(apply(&mut drawing, &[local]), Err(CollabError::InvalidName(_))));

    let missing = Change::ActiveLayout { name: Some("NoSuchLayout".into()) };
    assert!(matches!(apply(&mut drawing, &[missing]), Err(CollabError::NoRecord(RecordKind::Layout, _))));
}

/// A linetype loaded in the same step as the layer that names it: the creation must come before
/// the property edit that refers to it, and both must land on the replica.
#[test]
fn a_new_linetype_travels_before_the_layer_that_names_it() {
    let mut before = Drawing::new_metric();
    before.layers.push(Layer::new("WALLS"));
    let mut after = before.clone();
    after.linetypes.push(Linetype::simple("DASHED", "Dashed __ __ __", &[0.5, -0.25]));
    after.layers.iter_mut().find(|l| l.name == "WALLS").unwrap().linetype = "DASHED".into();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let created = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::Linetype, name, .. } if name == "DASHED"));
    let edited = changes.iter().position(|c| matches!(c, Change::RecordUpdate { kind: RecordKind::Layer, name, .. } if name == "WALLS"));
    assert!(matches!((created, edited), (Some(created), Some(edited)) if created < edited), "the record comes first: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.linetypes, after.linetypes);
    assert_eq!(applied.layers, after.layers);
}

/// A linetype rename is one change; every layer and entity that named it follows, on the replica
/// as it did on the authoritative drawing.
#[test]
fn renaming_a_linetype_is_one_change_and_the_references_follow() {
    let mut before = Drawing::new_metric();
    before.linetypes.push(Linetype::simple("DASHED", "Dashed", &[0.5, -0.25]));
    before.layers.push(Layer { linetype: "DASHED".into(), ..Layer::new("WALLS") });
    let handle = before.add(&Space::Model, Common { layer: "WALLS".into(), linetype: "DASHED".into(), ..Default::default() }, point(1.0)).unwrap();
    before.header.set_str("CELTYPE", "DASHED");
    let mut renamed = before.clone();
    crate::table::rename_linetype(&mut renamed, "DASHED", "DASH").unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let renames = TableRenames { linetypes: vec![("DASHED".into(), "DASH".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    assert!(
        changes.iter().any(|c| matches!(c, Change::TableRename { kind: RecordKind::Linetype, from, to, .. } if from == "DASHED" && to == "DASH")),
        "{changes:?}"
    );
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, Change::TableCreate { kind: RecordKind::Linetype, .. } | Change::TableDelete { kind: RecordKind::Linetype, .. })),
        "a rename is not a recreate: {changes:?}"
    );

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.linetypes, renamed.linetypes);
    assert_eq!(applied.layers, renamed.layers);
    assert_eq!(applied.entity(handle).map(|e| e.common.linetype.as_str()), renamed.entity(handle).map(|e| e.common.linetype.as_str()));
    assert_eq!(applied.header.str("CELTYPE", "ByLayer"), "DASH", "the participant's current linetype follows the rename");
}

/// A text style rename reaches the text, the dimension style that names it and the local current
/// style, as the engine's `RENAME` does.
#[test]
fn renaming_a_text_style_carries_every_reference() {
    let mut before = Drawing::new_metric();
    before.text_styles.push(TextStyle { name: "Notes".into(), ..Default::default() });
    before.dim_styles[0].text_style = "Notes".into();
    before.header.set_str("TEXTSTYLE", "Notes");
    let text = EntityKind::Text(Text {
        insert: Vec3::new(0.0, 0.0, 0.0),
        align_pt: None,
        height: 2.5,
        value: "note".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Notes".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    });
    let handle = before.add(&Space::Model, Common::default(), text).unwrap();
    let mut renamed = before.clone();
    crate::table::rename_text_style(&mut renamed, "Notes", "Comments").unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let renames = TableRenames { text_styles: vec![("Notes".into(), "Comments".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    assert!(
        changes.iter().any(|c| matches!(c, Change::TableRename { kind: RecordKind::TextStyle, from, to, .. } if from == "Notes" && to == "Comments")),
        "{changes:?}"
    );
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, Change::TableCreate { kind: RecordKind::TextStyle, .. } | Change::TableDelete { kind: RecordKind::TextStyle, .. })),
        "a rename is not a recreate: {changes:?}"
    );

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.text_styles, renamed.text_styles);
    assert_eq!(applied.dim_styles, renamed.dim_styles, "the dimension style that named the text style follows");
    match applied.entity(handle).map(|e| &e.kind) {
        Some(EntityKind::Text(text)) => assert_eq!(text.style, "Comments"),
        other => panic!("the text must still be there: {other:?}"),
    }
    assert_eq!(applied.header.str("TEXTSTYLE", ""), "Comments", "the current text style follows the rename");
}

/// A rename inside a block definition follows too: the definition's text keeps resolving to the
/// style the drawing now has.
#[test]
fn a_text_style_rename_in_a_block_definition_follows() {
    let mut before = Drawing::new_metric();
    before.text_styles.push(TextStyle { name: "Label".into(), ..Default::default() });
    let text = EntityKind::Text(Text {
        insert: Vec3::new(0.0, 0.0, 0.0),
        align_pt: None,
        height: 1.0,
        value: "label".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Label".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    });
    let mut block = cadcraft_doc::Block::new("TAG");
    block.entities.push(Entity::new(Handle(900), text));
    before.blocks.insert("TAG".into(), std::sync::Arc::new(block));
    let mut renamed = before.clone();
    crate::table::rename_text_style(&mut renamed, "Label", "Caption").unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let renames = TableRenames { text_styles: vec![("Label".into(), "Caption".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    let style = |drawing: &Drawing| match drawing.blocks.get("TAG").map(|b| b.entities.iter().next().map(|e| e.kind.clone())) {
        Some(Some(EntityKind::Text(text))) => Some(text.style),
        _ => None,
    };
    assert_eq!(style(&applied), style(&renamed));
    assert_eq!(style(&applied).as_deref(), Some("Caption"));
}

/// A property edit of a linetype or a text style is an update, not a recreate, and reaches the
/// replica.
#[test]
fn a_style_property_edit_reaches_the_replica() {
    let mut before = Drawing::new_metric();
    before.linetypes.push(Linetype::simple("DASHED", "Dashed", &[0.5, -0.25]));
    before.text_styles.push(TextStyle { name: "Notes".into(), ..Default::default() });
    let mut after = before.clone();
    after.linetypes.iter_mut().find(|l| l.name == "DASHED").unwrap().pattern =
        vec![cadcraft_doc::DashElement::dash(0.75), cadcraft_doc::DashElement::dash(-0.125)];
    after.text_styles.iter_mut().find(|s| s.name == "Notes").unwrap().width_factor = 0.8;

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    for kind in [RecordKind::Linetype, RecordKind::TextStyle] {
        assert!(
            changes.iter().any(|c| matches!(c, Change::RecordUpdate { kind: k, .. } if *k == kind)),
            "the {kind:?} edit travels as an update: {changes:?}"
        );
        assert!(
            !changes.iter().any(|c| matches!(c, Change::TableCreate { kind: k, .. } | Change::TableDelete { kind: k, .. } if *k == kind)),
            "a property edit is not a recreate: {changes:?}"
        );
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.linetypes, after.linetypes);
    assert_eq!(applied.text_styles, after.text_styles);
}

/// Deleting a linetype or a text style is one record change; the built-in ones are refused.
#[test]
fn deleting_a_linetype_or_a_text_style_is_one_change() {
    let mut before = Drawing::new_metric();
    before.linetypes.push(Linetype::simple("DASHED", "Dashed", &[0.5, -0.25]));
    before.text_styles.push(TextStyle { name: "Notes".into(), ..Default::default() });
    before.header.set_str("CELTYPE", "DASHED");
    let mut after = before.clone();
    crate::table::delete_linetype(&mut after, "DASHED").unwrap();
    crate::table::delete_text_style(&mut after, "Notes").unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::TableDelete { kind: RecordKind::Linetype, name, .. } if name == "DASHED")), "{changes:?}");
    assert!(changes.iter().any(|c| matches!(c, Change::TableDelete { kind: RecordKind::TextStyle, name, .. } if name == "Notes")), "{changes:?}");
    assert!(!changes.iter().any(|c| matches!(c, Change::EntityDelete { .. })), "neither record has objects: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.linetypes, after.linetypes);
    assert_eq!(applied.text_styles, after.text_styles);
    assert_eq!(applied.header.str("CELTYPE", ""), "ByLayer", "a local current linetype does not outlive its record");

    let mut drawing = Drawing::new_metric();
    assert!(matches!(crate::table::delete_linetype(&mut drawing, "Continuous"), Err(CollabError::InvalidName(_))));
    assert!(matches!(crate::table::delete_text_style(&mut drawing, "Standard"), Err(CollabError::InvalidName(_))));
}

/// A deleted record comes back with its properties when an undo recreates it: the change carries
/// the pattern of a linetype and the font of a text style.
#[test]
fn a_recreated_style_keeps_its_properties() {
    let mut before = Drawing::new_metric();
    let dashed = Linetype::simple("DASHED", "Dashed", &[0.5, -0.25]);
    before.linetypes.retain(|l| !l.name.eq_ignore_ascii_case("DASHED"));
    let mut after = before.clone();
    after.linetypes.push(dashed.clone());
    after.text_styles.push(TextStyle { name: "Notes".into(), font: "DejaVu Sans".into(), height: 2.0, ..Default::default() });

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.linetype("DASHED").map(|l| l.pattern.clone()), Some(dashed.pattern.clone()));
    assert_eq!(applied.text_style("Notes").map(|s| (s.font.as_str(), s.height)), Some(("DejaVu Sans", 2.0)));
}

/// The new record changes are part of the wire format: they round-trip through JSON with their
/// kind.
#[test]
fn a_linetype_change_round_trips_through_json() {
    let changes = vec![
        Change::TableRename { kind: RecordKind::Linetype, id: RecordId(3), from: "DASHED".into(), to: "DASH".into() },
        Change::TableDelete { kind: RecordKind::TextStyle, id: RecordId(4), name: "Notes".into() },
    ];
    let text = serde_json::to_string(&changes).unwrap();
    let back: Vec<Change> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, changes);
    assert!(text.contains("\"linetype\""), "the kind keeps its wire spelling: {text}");
    assert!(text.contains("\"textStyle\""), "the kind keeps its wire spelling: {text}");
}

/// A dimension naming `style`, with the fields a collision test does not care about at rest.
fn dimension_using(style: &str) -> EntityKind {
    EntityKind::Dimension(cadcraft_doc::Dimension {
        kind: cadcraft_doc::DimKind::Aligned,
        defpt: Vec3::new(0.0, 0.0, 0.0),
        text_mid: Vec3::new(1.0, 0.0, 0.0),
        p13: Vec3::default(),
        p14: Vec3::default(),
        p15: Vec3::default(),
        p16: Vec3::default(),
        text: String::new(),
        style: style.into(),
        measurement: 1.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::default(),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    })
}

fn leader_using(style: &str) -> EntityKind {
    EntityKind::Leader(cadcraft_doc::Leader {
        vertices: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
        arrow: true,
        spline: false,
        style: style.into(),
        overrides: Default::default(),
    })
}

fn tolerance_using(style: &str) -> EntityKind {
    EntityKind::Tolerance(cadcraft_doc::Tolerance {
        insert: Vec3::default(),
        dir: Vec3::new(1.0, 0.0, 0.0),
        style: style.into(),
        text: "%%v0.1".into(),
    })
}

fn mleader_using(style: &str) -> EntityKind {
    EntityKind::MLeader(cadcraft_doc::MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)]],
        landing: Vec3::new(2.0, 0.0, 0.0),
        dogleg: 0.5,
        text: None,
        style: style.into(),
        arrow_size: 1.0,
        spline: false,
        block: None,
    })
}

fn table_using(style: &str) -> EntityKind {
    EntityKind::Table(cadcraft_doc::Table {
        insert: Vec3::default(),
        col_widths: vec![10.0],
        row_heights: vec![2.0],
        cells: Vec::new(),
        style: style.into(),
        text_height: 0.18,
        title: false,
        header: false,
        row_styles: Vec::new(),
        breaks: None,
        data_link: None,
    })
}

/// A new dimension style reaches the replica before the dimension that names it.
#[test]
fn a_new_dimension_style_travels_before_the_dimension_that_names_it() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    crate::table::create_dim_style(&mut after, "TIGHT").unwrap();
    after.add(&Space::Model, Common::default(), dimension_using("TIGHT")).unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let create = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::DimStyle, name, .. } if name == "TIGHT"));
    let entity = changes.iter().position(|c| matches!(c, Change::EntityCreate { .. }));
    assert!(create.is_some(), "the style is created: {changes:?}");
    assert!(create < entity, "the style precedes the dimension that names it: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.dim_styles, after.dim_styles);
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
}

/// Renaming a dimension style is one record change; dimensions, leaders, tolerances and the
/// current-style header variable follow it.
#[test]
fn renaming_a_dimension_style_is_one_change_and_the_references_follow() {
    let mut before = Drawing::new_metric();
    crate::table::create_dim_style(&mut before, "TIGHT").unwrap();
    before.header.set_str("DIMSTYLE", "TIGHT");
    for kind in [dimension_using("TIGHT"), leader_using("TIGHT"), tolerance_using("TIGHT")] {
        before.add(&Space::Model, Common::default(), kind).unwrap();
    }
    let mut renamed = before.clone();
    crate::table::rename_dim_style(&mut renamed, "TIGHT", "SNUG").unwrap();

    let renames = TableRenames { dim_styles: vec![("TIGHT".into(), "SNUG".into())], ..Default::default() };
    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    assert_eq!(changes.iter().filter(|c| matches!(c, Change::TableRename { kind: RecordKind::DimStyle, .. })).count(), 1, "{changes:?}");
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, Change::TableCreate { kind: RecordKind::DimStyle, .. } | Change::TableDelete { kind: RecordKind::DimStyle, .. })),
        "a rename is not a recreate: {changes:?}"
    );

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.dim_styles, renamed.dim_styles);
    assert_eq!(applied.header.str("DIMSTYLE", ""), "SNUG");
    for entity in applied.space(&Space::Model).unwrap().iter() {
        let style = match &entity.kind {
            EntityKind::Dimension(dimension) => &dimension.style,
            EntityKind::Leader(leader) => &leader.style,
            EntityKind::Tolerance(tolerance) => &tolerance.style,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(style, "SNUG", "every reference follows the rename");
    }
    assert_eq!(applied.space(&Space::Model), renamed.space(&Space::Model));
}

/// Inside a block the engine's `dimstyle.rename` repoints dimensions and leaders but not
/// tolerances; the replica lands on the same drawing rather than a tidier one.
#[test]
fn a_dimension_style_rename_in_a_block_follows_the_engine_exactly() {
    let mut before = Drawing::new_metric();
    crate::table::create_dim_style(&mut before, "TIGHT").unwrap();
    let mut block = cadcraft_doc::Block::new("FRAME");
    block.entities.push(Entity::new(Handle(901), dimension_using("TIGHT")));
    block.entities.push(Entity::new(Handle(902), leader_using("TIGHT")));
    block.entities.push(Entity::new(Handle(903), tolerance_using("TIGHT")));
    before.blocks.insert("FRAME".into(), std::sync::Arc::new(block));
    let mut renamed = before.clone();
    crate::table::rename_dim_style(&mut renamed, "TIGHT", "SNUG").unwrap();

    let renames = TableRenames { dim_styles: vec![("TIGHT".into(), "SNUG".into())], ..Default::default() };
    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    let styles = |drawing: &Drawing| -> Vec<String> {
        let block = match drawing.blocks.get("FRAME") {
            Some(block) => block,
            None => panic!("the block is still there"),
        };
        block
            .entities
            .iter()
            .map(|e| match &e.kind {
                EntityKind::Dimension(dimension) => dimension.style.clone(),
                EntityKind::Leader(leader) => leader.style.clone(),
                EntityKind::Tolerance(tolerance) => tolerance.style.clone(),
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    };
    assert_eq!(styles(&applied), styles(&renamed));
    assert_eq!(styles(&applied), vec!["SNUG".to_string(), "SNUG".to_string(), "TIGHT".to_string()], "the engine leaves a block tolerance alone");
}

/// New multileader and table styles are created before the entities that name them.
#[test]
fn new_multileader_and_table_styles_precede_their_entities() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    crate::table::create_mleader_style(&mut after, "NOTE").unwrap();
    crate::table::create_table_style(&mut after, "SCHEDULE").unwrap();
    after.add(&Space::Model, Common::default(), mleader_using("NOTE")).unwrap();
    after.add(&Space::Model, Common::default(), table_using("SCHEDULE")).unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    for kind in [RecordKind::MLeaderStyle, RecordKind::TableStyle] {
        let create = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: k, .. } if *k == kind));
        let entity = changes.iter().position(|c| matches!(c, Change::EntityCreate { .. }));
        assert!(create.is_some(), "the {kind:?} is created: {changes:?}");
        assert!(create < entity, "the {kind:?} precedes the entity that names it: {changes:?}");
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.mleader_styles, after.mleader_styles);
    assert_eq!(applied.table_styles, after.table_styles);
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
}

/// Renaming a multileader or table style is one record change; references in model space, the
/// layouts, block definitions and the current-style header variable follow it.
#[test]
fn renaming_multileader_and_table_styles_carries_every_reference() {
    let mut before = Drawing::new_metric();
    crate::table::create_mleader_style(&mut before, "NOTE").unwrap();
    crate::table::create_table_style(&mut before, "SCHEDULE").unwrap();
    before.header.set_str("CMLEADERSTYLE", "NOTE");
    before.header.set_str("CTABLESTYLE", "SCHEDULE");
    before.add(&Space::Model, Common::default(), mleader_using("NOTE")).unwrap();
    before.add(&Space::Model, Common::default(), table_using("SCHEDULE")).unwrap();
    let sheet = Space::Paper(before.layouts[0].name.clone());
    before.add(&sheet, Common::default(), mleader_using("NOTE")).unwrap();
    let mut block = cadcraft_doc::Block::new("SCHED");
    block.entities.push(Entity::new(Handle(904), table_using("SCHEDULE")));
    before.blocks.insert("SCHED".into(), std::sync::Arc::new(block));

    let mut renamed = before.clone();
    crate::table::rename_mleader_style(&mut renamed, "NOTE", "CALLOUT").unwrap();
    crate::table::rename_table_style(&mut renamed, "SCHEDULE", "BOM").unwrap();
    let renames = TableRenames {
        mleader_styles: vec![("NOTE".into(), "CALLOUT".into())],
        table_styles: vec![("SCHEDULE".into(), "BOM".into())],
        ..Default::default()
    };
    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    for kind in [RecordKind::MLeaderStyle, RecordKind::TableStyle] {
        assert_eq!(changes.iter().filter(|c| matches!(c, Change::TableRename { kind: k, .. } if *k == kind)).count(), 1, "{changes:?}");
        assert!(
            !changes.iter().any(|c| matches!(c, Change::TableCreate { kind: k, .. } | Change::TableDelete { kind: k, .. } if *k == kind)),
            "a rename is not a recreate: {changes:?}"
        );
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.mleader_styles, renamed.mleader_styles);
    assert_eq!(applied.table_styles, renamed.table_styles);
    assert_eq!(applied.header.str("CMLEADERSTYLE", ""), "CALLOUT");
    assert_eq!(applied.header.str("CTABLESTYLE", ""), "BOM");
    let style_of = |drawing: &Drawing| -> Vec<(String, String)> {
        let mut out = Vec::new();
        for store in std::iter::once(&drawing.model).chain(drawing.layouts.iter().map(|l| &l.entities)) {
            for entity in store.iter() {
                match &entity.kind {
                    EntityKind::MLeader(mleader) => out.push(("mleader".into(), mleader.style.clone())),
                    EntityKind::Table(table) => out.push(("table".into(), table.style.clone())),
                    _ => {}
                }
            }
        }
        for block in drawing.blocks.values() {
            for entity in block.entities.iter() {
                if let EntityKind::Table(table) = &entity.kind {
                    out.push(("block".into(), table.style.clone()));
                }
            }
        }
        out
    };
    assert_eq!(style_of(&applied), style_of(&renamed));
    assert!(style_of(&applied).iter().all(|(_, style)| style == "CALLOUT" || style == "BOM"), "every reference follows: {:?}", style_of(&applied));
}

/// A property edit of a dimension, multileader or table style is an update, not a recreate.
#[test]
fn dimension_multileader_and_table_style_property_edits_reach_the_replica() {
    let mut before = Drawing::new_metric();
    crate::table::create_dim_style(&mut before, "TIGHT").unwrap();
    crate::table::create_mleader_style(&mut before, "NOTE").unwrap();
    crate::table::create_table_style(&mut before, "SCHEDULE").unwrap();
    let mut after = before.clone();
    after.dim_styles.iter_mut().find(|s| s.name == "TIGHT").unwrap().text_height = 4.0;
    after.mleader_styles.iter_mut().find(|s| s.name == "NOTE").unwrap().dogleg = 1.5;
    after.table_styles.iter_mut().find(|s| s.name == "SCHEDULE").unwrap().text_height = 3.0;

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    for kind in [RecordKind::DimStyle, RecordKind::MLeaderStyle, RecordKind::TableStyle] {
        assert!(
            changes.iter().any(|c| matches!(c, Change::RecordUpdate { kind: k, .. } if *k == kind)),
            "the {kind:?} edit travels as an update: {changes:?}"
        );
        assert!(
            !changes.iter().any(|c| matches!(c, Change::TableCreate { kind: k, .. } | Change::TableDelete { kind: k, .. } if *k == kind)),
            "a property edit is not a recreate: {changes:?}"
        );
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.dim_styles, after.dim_styles);
    assert_eq!(applied.mleader_styles, after.mleader_styles);
    assert_eq!(applied.table_styles, after.table_styles);
}

/// Deleting a dimension, multileader or table style is one record change; the built-in ones are
/// refused, and a deleted style comes back with its properties when an undo recreates it.
#[test]
fn deleting_a_dimension_multileader_or_table_style_is_one_change() {
    let mut before = Drawing::new_metric();
    crate::table::create_dim_style(&mut before, "TIGHT").unwrap();
    crate::table::create_mleader_style(&mut before, "NOTE").unwrap();
    crate::table::create_table_style(&mut before, "SCHEDULE").unwrap();
    let mut after = before.clone();
    crate::table::delete_dim_style(&mut after, "TIGHT").unwrap();
    crate::table::delete_mleader_style(&mut after, "NOTE").unwrap();
    crate::table::delete_table_style(&mut after, "SCHEDULE").unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    for kind in [RecordKind::DimStyle, RecordKind::MLeaderStyle, RecordKind::TableStyle] {
        assert!(changes.iter().any(|c| matches!(c, Change::TableDelete { kind: k, .. } if *k == kind)), "the {kind:?} delete travels: {changes:?}");
    }
    assert!(!changes.iter().any(|c| matches!(c, Change::EntityDelete { .. })), "none of these records has objects: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.dim_styles, after.dim_styles);
    assert_eq!(applied.mleader_styles, after.mleader_styles);
    assert_eq!(applied.table_styles, after.table_styles);

    // The undo direction: a deleted style comes back as a creation carrying its properties.
    let mut recreated = after.clone();
    crate::table::create_dim_style(&mut recreated, "TIGHT").unwrap();
    recreated.dim_styles.iter_mut().find(|s| s.name == "TIGHT").unwrap().arrow_size = 3.5;
    let mut registry = TableRegistry::new();
    registry.reconcile(&after);
    let undo = crate::diff_all(&after, &recreated, &mut registry, &TableRenames::default()).unwrap();
    let mut applied = after.clone();
    apply(&mut applied, &undo).unwrap();
    assert_eq!(applied.dim_style("TIGHT").map(|s| s.arrow_size), Some(3.5), "the creation carries the properties");

    let mut drawing = Drawing::new_metric();
    let deletes: [fn(&mut Drawing, &str) -> Result<(), CollabError>; 3] =
        [crate::table::delete_dim_style, crate::table::delete_mleader_style, crate::table::delete_table_style];
    for delete in deletes {
        assert!(matches!(delete(&mut drawing, "Standard"), Err(CollabError::InvalidName(_))), "the built-in style stays");
    }
    assert!(matches!(crate::table::rename_dim_style(&mut drawing, "Standard", "X"), Err(CollabError::InvalidName(_))));
    assert!(matches!(crate::table::rename_mleader_style(&mut drawing, "Standard", "X"), Err(CollabError::InvalidName(_))));
    assert!(matches!(crate::table::rename_table_style(&mut drawing, "Standard", "X"), Err(CollabError::InvalidName(_))));
}

/// The new record changes are part of the wire format: they round-trip through JSON with their
/// kind.
#[test]
fn the_dimension_multileader_and_table_style_changes_round_trip_through_json() {
    let changes = vec![
        Change::TableRename { kind: RecordKind::DimStyle, id: RecordId(5), from: "TIGHT".into(), to: "SNUG".into() },
        Change::TableDelete { kind: RecordKind::MLeaderStyle, id: RecordId(6), name: "NOTE".into() },
        Change::TableCreate { kind: RecordKind::TableStyle, id: RecordId(7), name: "SCHEDULE".into(), properties: None },
    ];
    let text = serde_json::to_string(&changes).unwrap();
    let back: Vec<Change> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, changes);
    for kind in ["\"dimStyle\"", "\"mleaderStyle\"", "\"tableStyle\""] {
        assert!(text.contains(kind), "the {kind} spelling is on the wire: {text}");
    }
}

/// A text-style rename repoints the dimension and multileader styles that name it; those edits
/// now travel as property updates, so a replica's styles follow too.
#[test]
fn a_text_style_rename_updates_the_styles_that_name_it() {
    let mut before = Drawing::new_metric();
    before.text_styles.push(TextStyle { name: "Notes".into(), ..Default::default() });
    crate::table::create_dim_style(&mut before, "TEXTED").unwrap();
    before.dim_styles.iter_mut().find(|s| s.name == "TEXTED").unwrap().text_style = "Notes".into();
    crate::table::create_mleader_style(&mut before, "CALLOUT").unwrap();
    before.mleader_styles.iter_mut().find(|s| s.name == "CALLOUT").unwrap().text_style = "Notes".into();

    let mut renamed = before.clone();
    crate::table::rename_text_style(&mut renamed, "Notes", "Annotations").unwrap();
    let renames = TableRenames { text_styles: vec![("Notes".into(), "Annotations".into())], ..Default::default() };
    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &renamed, &mut registry, &renames).unwrap();
    for kind in [RecordKind::DimStyle, RecordKind::MLeaderStyle] {
        assert!(
            changes.iter().any(|c| matches!(c, Change::RecordUpdate { kind: k, .. } if *k == kind)),
            "the {kind:?} text style follows as an update: {changes:?}"
        );
    }

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.dim_styles, renamed.dim_styles);
    assert_eq!(applied.mleader_styles, renamed.mleader_styles);
}

/// A named plot style table with one style, so two tables differ by one field.
fn named_table(name: &str, screening: u8) -> PlotStyleTable {
    PlotStyleTable::named(name, "A test table", vec![PlotStyle { name: "Screened".into(), screening, ..PlotStyle::default() }])
}

/// A plot style table stored in the drawing is a record like any other: it is created before the
/// layout whose page setup names it, and its edits and deletion are one change each.
#[test]
fn a_plot_style_table_travels_before_the_layout_that_names_it() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.plot_style_tables.push(named_table("test.stb", 50));
    after.layouts[0].page.plot_style_table = "test.stb".into();
    after.layouts[0].page.show_plot_styles = true;

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let created = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::PlotStyle, name, .. } if name == "test.stb"));
    let page = changes.iter().position(|c| matches!(c, Change::RecordUpdate { kind: RecordKind::Layout, .. }));
    assert!(matches!((created, page), (Some(created), Some(page)) if created < page), "the table precedes the page setup: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.plot_style_tables, after.plot_style_tables);
    assert_eq!(applied.layouts, after.layouts);
}

/// Editing a stored table is a property update, and deleting it removes the record: a layout that
/// still names it falls back to the built-in table, as `STYLESMANAGER delete` leaves it.
#[test]
fn a_plot_style_table_edit_and_delete_reach_the_replica() {
    let mut before = Drawing::new_metric();
    before.plot_style_tables.push(named_table("test.stb", 50));
    before.layouts[0].page.plot_style_table = "test.stb".into();
    let mut edited = before.clone();
    edited.plot_style_tables = vec![named_table("test.stb", 80)];

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &edited, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.len(), 1, "one update, not a delete and a create: {changes:?}");
    assert!(matches!(&changes[0], Change::RecordUpdate { kind: RecordKind::PlotStyle, name, .. } if name == "test.stb"), "{changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.plot_style_tables, edited.plot_style_tables);

    // The drawing drops the table but keeps the layout's page setup naming it: one record change,
    // and the name stays, as `STYLESMANAGER delete` leaves it (the built-in table shows through).
    let mut removed = edited.clone();
    removed.plot_style_tables.clear();
    let changes = crate::diff_all(&edited, &removed, &mut registry, &TableRenames::default()).unwrap();
    assert!(
        changes.iter().any(|c| matches!(c, Change::TableDelete { kind: RecordKind::PlotStyle, name, .. } if name == "test.stb")),
        "the deletion is one record change: {changes:?}"
    );
    assert!(!changes.iter().any(|c| matches!(c, Change::EntityDelete { .. } | Change::RecordUpdate { .. })), "nothing else moves: {changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.plot_style_tables, removed.plot_style_tables);
    assert_eq!(applied.layouts, removed.layouts, "the page setup keeps the table's name");

    let mut drawing = Drawing::new_metric();
    let rename = Change::TableRename { kind: RecordKind::PlotStyle, id: RecordId(9), from: "a.stb".into(), to: "b.stb".into() };
    assert!(matches!(apply(&mut drawing, &[rename]), Err(CollabError::InvalidName(_))), "no command renames a table");
}

/// A constraint names its objects by handle, so it arrives after the entity changes and leaves
/// before them.
#[test]
fn a_new_constraint_travels_after_the_objects_it_names() {
    let mut before = Drawing::new_metric();
    let a = add(&mut before, &Space::Model, 1.0);
    let b = add(&mut before, &Space::Model, 2.0);
    let mut after = before.clone();
    let made = add(&mut after, &Space::Model, 3.0);
    after.constraints.push(Constraint {
        id: 1,
        kind: ConstraintKind::Coincident,
        refs: vec![GeomRef::new(made, Sub::Whole), GeomRef::new(a, Sub::End)],
        name: String::new(),
        expr: String::new(),
    });
    after.constraints.push(Constraint {
        id: 2,
        kind: ConstraintKind::Parallel,
        refs: vec![GeomRef::new(made, Sub::Whole), GeomRef::new(b, Sub::Whole)],
        name: String::new(),
        expr: String::new(),
    });

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let entity = changes.iter().position(|c| matches!(c, Change::EntityCreate { .. }));
    let constraint = changes.iter().position(|c| matches!(c, Change::ConstraintCreate { .. }));
    assert!(matches!((entity, constraint), (Some(entity), Some(constraint)) if entity < constraint), "the objects come first: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.constraints, after.constraints);

    // An undo of the creation removes the constraints first and the objects after them.
    let changes = crate::diff_all(&applied, &before, &mut registry, &TableRenames::default()).unwrap();
    let delete = changes.iter().position(|c| matches!(c, Change::ConstraintDelete { id } if *id == 1));
    let entity = changes.iter().position(|change| matches!(change, Change::EntityDelete { handle } if *handle == made));
    assert!(matches!((delete, entity), (Some(delete), Some(entity)) if delete < entity), "the constraints leave first: {changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert!(applied.constraints.is_empty());
}

/// An expression edit is an update of the same identifier, not a delete and a create; the solver
/// ran on the server, so the moved geometry is a separate entity change on the replica.
#[test]
fn a_parameter_expression_edit_is_an_update() {
    let mut before = Drawing::new_metric();
    let a = add(&mut before, &Space::Model, 1.0);
    let b = add(&mut before, &Space::Model, 2.0);
    before.constraints.push(Constraint {
        id: 4,
        kind: ConstraintKind::Distance(DistAxis::Aligned),
        refs: vec![GeomRef::new(a, Sub::Whole), GeomRef::new(b, Sub::Whole)],
        name: "width".into(),
        expr: "10".into(),
    });
    let mut after = before.clone();
    after.constraints[0].expr = "width_max".into();
    after.parametric.parameters.push(Parameter { name: "width_max".into(), expr: "12".into(), description: "widest".into() });

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.len(), 2, "the parameter and the constraint, nothing else: {changes:?}");
    let parametric = changes.iter().position(|c| matches!(c, Change::ParametricSet { .. }));
    let update = changes.iter().position(|c| matches!(c, Change::ConstraintUpdate { id, .. } if *id == 4));
    assert!(matches!((parametric, update), (Some(parametric), Some(update)) if parametric < update), "the parameter comes first: {changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.constraints, after.constraints);
    assert_eq!(applied.parametric, after.parametric);

    let missing = Change::ConstraintUpdate {
        id: 99,
        constraint: Constraint { id: 99, kind: ConstraintKind::Fix, refs: Vec::new(), name: String::new(), expr: String::new() },
    };
    assert!(matches!(apply(&mut applied, &[missing]), Err(CollabError::NoConstraint(99))));
}

/// The constraint and parametric changes are part of the wire format: they round-trip through
/// JSON, and an identifier that does not fit is a protocol error.
#[test]
fn the_constraint_changes_round_trip_through_json() {
    let constraint = Constraint {
        id: 7,
        kind: ConstraintKind::Radius,
        refs: vec![GeomRef::new(Handle(0x120), Sub::Center)],
        name: "rad1".into(),
        expr: "r".into(),
    };
    let changes = vec![
        Change::ConstraintCreate { constraint: constraint.clone() },
        Change::ConstraintUpdate { id: 7, constraint },
        Change::ConstraintDelete { id: 7 },
        Change::ParametricSet { parametric: Parametric::default() },
        Change::TableDelete { kind: RecordKind::PlotStyle, id: RecordId(8), name: "test.stb".into() },
    ];
    let text = serde_json::to_string(&changes).unwrap();
    let back: Vec<Change> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, changes);
    for tag in ["\"constraintCreate\"", "\"constraintUpdate\"", "\"constraintDelete\"", "\"parametricSet\"", "\"plotStyle\""] {
        assert!(text.contains(tag), "the {tag} tag is on the wire: {text}");
    }

    let mut drawing = Drawing::new_metric();
    let create = Change::ConstraintCreate {
        constraint: Constraint { id: 3, kind: ConstraintKind::Fix, refs: Vec::new(), name: String::new(), expr: String::new() },
    };
    apply(&mut drawing, std::slice::from_ref(&create)).unwrap();
    assert!(matches!(apply(&mut drawing, &[create]), Err(CollabError::DuplicateConstraint(3))));
    let mismatched = Change::ConstraintUpdate { id: 4, constraint: drawing.constraints[0].clone() };
    assert!(matches!(apply(&mut drawing, &[mismatched]), Err(CollabError::ConstraintMismatch { change: 4, constraint: 3 })));
}

/// A group is a named record like the others: it travels with its members as handles, an
/// unnamed group (`*A1`) is recreated whole, and a rename is one change, not a delete and a
/// create.
#[test]
fn a_group_travels_with_its_members_and_renames_in_one_change() {
    let mut before = Drawing::new_metric();
    let a = add(&mut before, &Space::Model, 1.0);
    let b = add(&mut before, &Space::Model, 2.0);
    let mut after = before.clone();
    after.groups.push(cadcraft_doc::Group { name: "*A1".into(), description: "walls".into(), selectable: false, members: vec![a, b] });

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(matches!(&changes[..], [Change::TableCreate { kind: RecordKind::Group, name, .. }] if name == "*A1"), "{changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.groups, after.groups, "the members are handles carried as data");

    let mut renamed = after.clone();
    renamed.groups[0].name = "WALLS".into();
    let changes =
        crate::diff_all(&after, &renamed, &mut registry, &TableRenames { groups: vec![("*A1".into(), "WALLS".into())], ..Default::default() })
            .unwrap();
    assert_eq!(changes.len(), 1, "one rename, not a delete and a create: {changes:?}");
    assert!(matches!(&changes[0], Change::TableRename { kind: RecordKind::Group, from, to, .. } if from == "*A1" && to == "WALLS"));
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.groups, renamed.groups);

    let mut removed = renamed.clone();
    removed.groups.clear();
    let changes = crate::diff_all(&renamed, &removed, &mut registry, &TableRenames::default()).unwrap();
    assert!(matches!(&changes[..], [Change::TableDelete { kind: RecordKind::Group, .. }]), "{changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert!(applied.groups.is_empty());
}

/// A layer state travels before the view that restores it, and a deleted view does not take the
/// snapshot with it: `VIEW delete` removes `*VIEW <name>` as its own layer-state record.
#[test]
fn a_named_view_and_its_layer_state_travel_in_order() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.layer_states.push(cadcraft_doc::LayerState::new("WALLS ON", after.layers.clone(), "0"));
    after.views.push(cadcraft_doc::NamedView {
        name: "TOP".into(),
        center: Vec2::new(1.0, 2.0),
        height: 10.0,
        width: 20.0,
        layer_state: Some("WALLS ON".into()),
        twist: 0.0,
        layout: Some("Layout1".into()),
    });

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let state = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::LayerState, name, .. } if name == "WALLS ON"));
    let view = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::View, name, .. } if name == "TOP"));
    assert!(matches!((state, view), (Some(state), Some(view)) if state < view), "the snapshot precedes its view: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.layer_states, after.layer_states);
    assert_eq!(applied.views, after.views);

    let mut gone = after.clone();
    gone.views.clear();
    let changes = crate::diff_all(&after, &gone, &mut registry, &TableRenames::default()).unwrap();
    assert!(matches!(&changes[..], [Change::TableDelete { kind: RecordKind::View, .. }]), "{changes:?}");
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.layer_states, gone.layer_states);
}

/// A named view rename is one change, and a name `RENAME` would refuse is a protocol error rather
/// than a silently renamed record.
#[test]
fn a_view_rename_is_one_change_and_a_bad_name_is_refused() {
    let mut before = Drawing::new_metric();
    before.views.push(cadcraft_doc::NamedView { name: "TOP".into(), ..Default::default() });
    let mut after = before.clone();
    after.views[0].name = "PLAN".into();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let renames = TableRenames { views: vec![("TOP".into(), "PLAN".into())], ..Default::default() };
    let changes = crate::diff_all(&before, &after, &mut registry, &renames).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(matches!(&changes[0], Change::TableRename { kind: RecordKind::View, from, to, .. } if from == "TOP" && to == "PLAN"));
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.views, after.views);

    let bad = Change::TableRename { kind: RecordKind::View, id: RecordId(1), from: "PLAN".into(), to: "*BAD".into() };
    assert!(matches!(apply(&mut applied, &[bad]), Err(CollabError::InvalidName(_))), "a name the engine refuses must not poison silently");
}

/// Saved viewport configurations are records; the shown one (`*Active`) is created and deleted
/// like any other, but `RENAME` never renames it.
#[test]
fn saved_viewport_configurations_travel_and_the_shown_one_is_not_renamed() {
    let before = Drawing::new_metric();
    let tile = cadcraft_doc::VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: Vec2::ZERO, height: 5.0, aspect: 1.5, twist: 0.0 };
    let mut after = before.clone();
    after.vports.push(cadcraft_doc::VportConfig { name: cadcraft_doc::VportConfig::ACTIVE.into(), tiles: vec![tile] });
    after.vports.push(cadcraft_doc::VportConfig { name: "QUAD".into(), tiles: vec![tile; 4] });

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.iter().filter(|c| matches!(c, Change::TableCreate { kind: RecordKind::Vport, .. })).count(), 2, "{changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.vports, after.vports);

    let mut edited = after.clone();
    edited.vports[1].tiles.truncate(2);
    let changes = crate::diff_all(&after, &edited, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.len(), 1, "a tile layout edit is one property update: {changes:?}");
    assert!(matches!(&changes[0], Change::RecordUpdate { kind: RecordKind::Vport, name, .. } if name == "QUAD"));
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.vports, edited.vports);

    let renamed = Change::TableRename { kind: RecordKind::Vport, id: RecordId(3), from: "QUAD".into(), to: "TWO".into() };
    apply(&mut applied, &[renamed]).unwrap();
    assert_eq!(applied.vports[1].name, "TWO");

    let active = Change::TableRename { kind: RecordKind::Vport, id: RecordId(2), from: "*Active".into(), to: "SHOWN".into() };
    assert!(matches!(apply(&mut applied, &[active]), Err(CollabError::InvalidName(_))), "`RENAME` never renames the shown configuration");
}

/// A named UCS is a record; deleting it removes the name while the current frames travel as the
/// header and layout changes of the same set, and the local UCS Previous history is cleaned here
/// because no change carries it.
#[test]
fn a_named_ucs_travels_and_deleting_it_clears_the_local_history() {
    let north = Ucs { name: "NORTH".into(), origin: Vec3::new(1.0, 0.0, 0.0), x_axis: Vec3::new(1.0, 0.0, 0.0), y_axis: Vec3::new(0.0, 1.0, 0.0) };
    let mut before = Drawing::new_metric();
    before.header.set_str("UCSNAME", "NORTH");
    before.ucss.push(north.clone());
    before.ucs_previous.push(north.clone());
    before.layouts[0].ucs = Some(north.clone());
    before.layouts[0].ucs_previous.push(north.clone());

    let mut after = before.clone();
    after.ucss.clear();
    after.header.set_str("UCSNAME", "");
    after.layouts[0].ucs = Some(Ucs { name: String::new(), ..north.clone() });
    after.ucs_previous[0].name.clear();
    after.layouts[0].ucs_previous[0].name.clear();

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::TableDelete { kind: RecordKind::Ucs, name, .. } if name == "NORTH")), "{changes:?}");
    assert!(changes.iter().any(|c| matches!(c, Change::HeaderSet { name, .. } if name == "UCSNAME")), "{changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.ucss, after.ucss);
    assert_eq!(applied.ucs_previous, after.ucs_previous);
    assert_eq!(applied.layouts, after.layouts);
    assert_eq!(applied.header.str("UCSNAME", ""), "");

    // Undo recreates the record with its axes, before the layout that names it is updated back.
    // The UCS Previous history is session-local and has no change of its own, so it stays unnamed.
    let changes = crate::diff_all(&after, &before, &mut registry, &TableRenames::default()).unwrap();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.ucss, before.ucss);
    assert_eq!(applied.layouts[0].ucs, before.layouts[0].ucs, "the current frame travels with the layout");
    assert!(applied.ucs_previous[0].name.is_empty(), "the local history is not carried by a change");
    assert!(applied.layouts[0].ucs_previous[0].name.is_empty(), "nor is the layout's own history");
}

/// `LAYERSTATE rename` refuses a name any state already holds, its own case included; the replica
/// mirrors that so a rejected rename cannot land half-applied.
#[test]
fn a_layer_state_rename_refuses_a_name_any_state_holds() {
    let mut drawing = Drawing::new_metric();
    let layers = drawing.layers.clone();
    drawing.layer_states.push(cadcraft_doc::LayerState::new("S1", layers, "0"));

    let same_case = Change::TableRename { kind: RecordKind::LayerState, id: RecordId(1), from: "S1".into(), to: "s1".into() };
    assert!(
        matches!(apply(&mut drawing, &[same_case]), Err(CollabError::DuplicateName(RecordKind::LayerState, _))),
        "LAYERSTATE refuses its own case"
    );
    let rename = Change::TableRename { kind: RecordKind::LayerState, id: RecordId(1), from: "S1".into(), to: "S2".into() };
    apply(&mut drawing, &[rename]).unwrap();
    assert_eq!(drawing.layer_states[0].name, "S2");
}

/// The five new record kinds reach the wire as their own `kind` values and survive a JSON round
/// trip, as the earlier tables do.
#[test]
fn the_new_record_kinds_round_trip_through_json() {
    for (kind, wire) in [
        (RecordKind::Scale, "scale"),
        (RecordKind::View, "view"),
        (RecordKind::Vport, "vport"),
        (RecordKind::Ucs, "ucs"),
        (RecordKind::LayerState, "layerState"),
        (RecordKind::Group, "group"),
    ] {
        let change = Change::TableCreate { kind, id: RecordId(5), name: "*A1".into(), properties: None };
        let json = serde_json::to_value(&change).unwrap();
        assert_eq!(json["kind"], wire);
        let back: Change = serde_json::from_value(json).unwrap();
        assert_eq!(back, change);
    }
}

/// `SCALELISTEDIT add` and a `CANNOSCALE` that names the new scale: the record precedes the
/// header, so a replica never shows a current scale its list does not hold.
#[test]
fn a_new_scale_travels_before_the_header_that_names_it() {
    let before = Drawing::new_metric();
    let mut after = before.clone();
    after.scales.push(cadcraft_doc::AnnoScale::new("1:250", 1.0, 250.0));
    after.header.set_str("CANNOSCALE", "1:250");

    let mut registry = TableRegistry::new();
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    let create = changes.iter().position(|c| matches!(c, Change::TableCreate { kind: RecordKind::Scale, name, .. } if name == "1:250"));
    let header = changes.iter().position(|c| matches!(c, Change::HeaderSet { name, .. } if name == "CANNOSCALE"));
    assert!(matches!((create, header), (Some(create), Some(header)) if create < header), "the scale precedes its header: {changes:?}");
    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.scales, after.scales);
    assert_eq!(applied.header.str("CANNOSCALE", "1:1"), "1:250");
}

/// A scale list reset: the records the new list lacks are deleted, the ones it brings back are
/// created, and a deletion still comes after every entity change of the set.
#[test]
fn a_scale_list_reset_creates_and_drops_records() {
    let mut before = Drawing::new_metric();
    before.scales.push(cadcraft_doc::AnnoScale::new("1:250", 1.0, 250.0));
    let mut after = before.clone();
    after.scales = cadcraft_doc::metric_scales();
    after.scales.push(cadcraft_doc::AnnoScale::new("1:2000", 1.0, 2000.0));
    let point = add(&mut after, &Space::Model, 1.0);

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert_eq!(changes.iter().filter(|c| matches!(c, Change::TableCreate { kind: RecordKind::Scale, .. })).count(), 1, "{changes:?}");
    let created = changes.iter().position(|c| matches!(c, Change::EntityCreate { handle, .. } if *handle == point));
    let deleted = changes.iter().position(|c| matches!(c, Change::TableDelete { kind: RecordKind::Scale, name, .. } if name == "1:250"));
    assert!(matches!((created, deleted), (Some(created), Some(deleted)) if created < deleted), "the deletion is last: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.scales, after.scales);
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));
}

/// No command renames a scale: `SCALELISTEDIT` adds a new record and deletes the old, and an
/// annotative object carries its own copy. A `TableRename` for the kind is a protocol error.
#[test]
fn a_renamed_scale_travels_as_a_delete_and_a_create() {
    let scale = cadcraft_doc::AnnoScale::new("1:250", 1.0, 250.0);
    let mut before = Drawing::new_metric();
    before.scales.push(scale.clone());
    let mut common = Common::default();
    common.anno_scales.push(scale);
    let text = EntityKind::Text(Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "note".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    });
    let handle = before.add(&Space::Model, common, text).unwrap();

    let renamed = cadcraft_doc::AnnoScale::new("1:250 (plot)", 1.0, 250.0);
    let mut after = before.clone();
    after.scales.retain(|s| !s.name.eq_ignore_ascii_case("1:250"));
    after.scales.push(renamed.clone());
    after.modify_entity(handle, |e| e.common.anno_scales = vec![renamed.clone()]).unwrap();

    let mut registry = TableRegistry::new();
    registry.reconcile(&before);
    let changes = crate::diff_all(&before, &after, &mut registry, &TableRenames::default()).unwrap();
    assert!(changes.iter().any(|c| matches!(c, Change::TableCreate { kind: RecordKind::Scale, name, .. } if name == "1:250 (plot)")), "{changes:?}");
    assert!(changes.iter().any(|c| matches!(c, Change::EntityReplace { handle: h, .. } if *h == handle)), "the copy follows: {changes:?}");
    let delete = changes.iter().position(|c| matches!(c, Change::TableDelete { kind: RecordKind::Scale, name, .. } if name == "1:250"));
    let replace = changes.iter().position(|c| matches!(c, Change::EntityReplace { handle: h, .. } if *h == handle));
    assert!(matches!((replace, delete), (Some(replace), Some(delete)) if replace < delete), "the object stops naming it first: {changes:?}");

    let mut applied = before.clone();
    apply(&mut applied, &changes).unwrap();
    assert_eq!(applied.scales, after.scales);
    assert_eq!(applied.space(&Space::Model), after.space(&Space::Model));

    let rename = Change::TableRename { kind: RecordKind::Scale, id: RecordId(9), from: "1:250 (plot)".into(), to: "1:250".into() };
    assert!(matches!(apply(&mut applied, &[rename]), Err(CollabError::InvalidName(_))), "a scale is never renamed on the wire");
}

/// `SCALELISTEDIT delete` refuses the current scale, so this fires only when a replica's header
/// was behind: it drops back to 1:1 instead of naming a record the list no longer holds. A missing
/// record stays a protocol error.
#[test]
fn deleting_the_current_scale_falls_back_to_one_to_one() {
    let mut drawing = Drawing::new_metric();
    drawing.scales.push(cadcraft_doc::AnnoScale::new("1:250", 1.0, 250.0));
    drawing.header.set_str("CANNOSCALE", "1:250");
    let change = Change::TableDelete { kind: RecordKind::Scale, id: RecordId(1), name: "1:250".into() };
    apply(&mut drawing, std::slice::from_ref(&change)).unwrap();
    assert!(drawing.scales.iter().all(|s| !s.name.eq_ignore_ascii_case("1:250")));
    assert_eq!(drawing.header.str("CANNOSCALE", "1:1"), "1:1");
    assert!(
        matches!(apply(&mut drawing, std::slice::from_ref(&change)), Err(CollabError::NoRecord(RecordKind::Scale, _))),
        "a missing record is a protocol error"
    );
}

/// The name and the ratio `SCALELISTEDIT add` refuses are refused here too: a replica must not
/// hold a scale the authoritative drawing cannot.
#[test]
fn a_scale_is_created_only_with_a_free_name_and_positive_units() {
    let mut drawing = Drawing::new_metric();
    let create = |name: &str, properties: serde_json::Value| Change::TableCreate {
        kind: RecordKind::Scale,
        id: RecordId(3),
        name: name.into(),
        properties: Some(properties),
    };
    let duplicate = create("1:50", serde_json::json!({ "name": "1:50", "paperUnits": 1.0, "drawingUnits": 50.0 }));
    assert!(matches!(apply(&mut drawing, &[duplicate]), Err(CollabError::DuplicateName(RecordKind::Scale, _))), "the list keeps one name per case");
    let blank = create(" ", serde_json::json!({ "name": " ", "paperUnits": 1.0, "drawingUnits": 50.0 }));
    assert!(matches!(apply(&mut drawing, &[blank]), Err(CollabError::InvalidName(_))), "a scale needs a name");
    let zero = create("1:2.5", serde_json::json!({ "name": "1:2.5", "paperUnits": 0.0, "drawingUnits": 1.0 }));
    assert!(matches!(apply(&mut drawing, &[zero]), Err(CollabError::InvalidName(_))), "a scale needs positive units");
    // A refused change leaves the drawing partly changed, as every change does: the record the
    // refused one pushed stays, and the caller drops the replica and resynchronises. The valid
    // add therefore goes to a fresh replica.
    let added = create("1:2.5", serde_json::json!({ "name": "1:2.5", "paperUnits": 1.0, "drawingUnits": 2.5 }));
    let mut fresh = Drawing::new_metric();
    apply(&mut fresh, &[added]).unwrap();
    assert_eq!(fresh.anno_scale("1:2.5").map(|s| s.factor()), Some(2.5));
}
