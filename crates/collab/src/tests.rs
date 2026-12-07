use cadcraft_doc::color::Color;
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, Layer, Layout, Point, Space, Ucs};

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
    let renames = crate::TableRenames { layers: vec![("WALLS".into(), "WALLS-2".into())], layouts: vec![] };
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
    let renames = crate::TableRenames { layers: vec![], layouts: vec![("Plan".into(), "Sheet".into())] };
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
    let renames = crate::TableRenames { layers: vec![], layouts: vec![("Plan".into(), "PLAN".into())] };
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
    foreign.objects.push(cadcraft_doc::foreign::ForeignObject {
        handle: Handle(0x7FFF),
        kind: "XRECORD".into(),
        tags: Vec::new(),
    });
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
    let create = Change::TableCreate {
        kind: crate::RecordKind::Layer,
        id: crate::RecordId(1),
        name: "  ".into(),
        properties: None,
    };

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

#[test]
fn a_created_layout_keeps_its_saved_ucs() {
    let mut drawing = Drawing::new_metric();
    let mut layout = Layout::new("Sheet", 2);
    layout.ucs = Some(Ucs {
        name: "UCS1".into(),
        origin: Vec3::new(1.0, 2.0, 0.0),
        x_axis: Vec3::new(1.0, 0.0, 0.0),
        y_axis: Vec3::new(0.0, 1.0, 0.0),
    });
    let properties = serde_json::to_value(&layout).unwrap();
    let create = Change::LayoutCreate { id: RecordId(1), name: "Sheet".into(), tab_order: 2, properties: Some(properties) };

    apply(&mut drawing, &[create]).unwrap();
    let created = drawing.layouts.iter().find(|l| l.name == "Sheet").unwrap();
    assert_eq!(created.ucs, layout.ucs);
}
