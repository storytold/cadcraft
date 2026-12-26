//! Window and WPolygon selection of block references holding text or tolerance frames (#4950).

use std::sync::Arc;

use cadcraft_engine::doc::{
    Attrib, AttribModes, AttribProps, Block, Common, Drawing, Entity, EntityKind, HAlign, Handle, Insert, Line, MText, Space, Text, Tolerance,
    VAlign, entity_bounds,
};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::render;
use cadcraft_engine::select::{select_fence, select_polygon, select_window};

/// Tight bounding box of what the renderer actually draws for entity `h`.
fn drawn_bounds(d: &Drawing, h: Handle) -> Bounds2 {
    let e = d.entity(h).expect("entity");
    let list = render::build_entities(d, std::iter::once(e.as_ref()), &render::Options::default());
    let b = Bounds2::from_points(list.verts.iter().copied().filter(|p| p.is_finite()));
    assert!(!b.is_empty(), "entity drew nothing");
    b
}

/// Rectangle polygon matching `b`'s four corners.
fn rect_poly(b: Bounds2) -> [Vec2; 4] {
    b.corners()
}

fn text_entity(value: &str, height: f64) -> Text {
    Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    }
}

fn narrow_text(value: &str, height: f64) -> EntityKind {
    EntityKind::Text(text_entity(value, height))
}

fn narrow_mtext(contents: &str, height: f64) -> EntityKind {
    EntityKind::MText(MText {
        insert: Vec3::ZERO,
        height,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    })
}

fn narrow_tolerance() -> EntityKind {
    EntityKind::Tolerance(Tolerance {
        insert: Vec3::ZERO,
        dir: Vec3::new(1.0, 0.0, 0.0),
        style: "Standard".into(),
        text: r"{\Fgdt;j}%%v0.11111111%%vA%%vB".into(),
    })
}

#[test]
fn window_and_wpolygon_select_block_refs_with_text_or_tolerance_frames() {
    let mut d = Drawing::new_metric();

    let mut text_blk = Block::new("TXT_BLK");
    text_blk.entities.push(Entity::new(Handle(10), narrow_text("IIIIIIIIIIII", 2.5)));
    d.blocks.insert("TXT_BLK".into(), Arc::new(text_blk));
    let txt_ref = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "TXT_BLK".into(), ..Insert::default() })).unwrap();

    let mut tol_blk = Block::new("TOL_BLK");
    tol_blk.entities.push(Entity::new(Handle(11), narrow_tolerance()));
    d.blocks.insert("TOL_BLK".into(), Arc::new(tol_blk));
    let tol_ref = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "TOL_BLK".into(), insert: Vec3::new(0.0, 40.0, 0.0), ..Insert::default() }),
        )
        .unwrap();

    let mut mtext_blk = Block::new("MTXT_BLK");
    mtext_blk.entities.push(Entity::new(Handle(12), narrow_mtext("IIIIIIIIIIII", 2.5)));
    d.blocks.insert("MTXT_BLK".into(), Arc::new(mtext_blk));
    let mtxt_ref = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "MTXT_BLK".into(), insert: Vec3::new(0.0, 80.0, 0.0), ..Insert::default() }),
        )
        .unwrap();

    let mut attr_blk = Block::new("ATTR_BLK");
    attr_blk.entities.push(Entity::new(Handle(13), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    d.blocks.insert("ATTR_BLK".into(), Arc::new(attr_blk));
    let attr_ref = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "ATTR_BLK".into(),
                insert: Vec3::new(0.0, 120.0, 0.0),
                attribs: vec![Attrib {
                    tag: "T".into(),
                    text: Text { insert: Vec3::new(0.0, 120.0, 0.0), ..text_entity("IIIIIIIIIIII", 2.5) },
                    invisible: false,
                    constant: false,
                    prompt: String::new(),
                    props: AttribProps::default(),
                    multiline: None,
                    modes: AttribModes::default(),
                }],
                ..Insert::default()
            }),
        )
        .unwrap();

    for (label, h) in [("text block", txt_ref), ("tolerance block", tol_ref), ("mtext block", mtxt_ref), ("attrib block", attr_ref)] {
        let drawn = drawn_bounds(&d, h);
        let doc_box = entity_bounds(&d, d.entity(h).unwrap(), 0);
        assert!(doc_box.width() > drawn.width(), "{label}: document box should overestimate drawn width");

        // A tight window around what is drawn (strictly narrower than the overestimated doc box).
        let margin = (doc_box.width() - drawn.width()) * 0.25;
        let tight = Bounds2::new(Vec2::new(drawn.min.x - margin, drawn.min.y - margin), Vec2::new(drawn.max.x + margin, drawn.max.y + margin));
        assert!(!tight.contains_box(&doc_box), "{label}: tight window must not hold overestimated doc_box");

        assert_eq!(select_window(&d, &Space::Model, tight, false), vec![h], "{label}: Window must select");
        assert_eq!(select_polygon(&d, &Space::Model, &rect_poly(tight), false), vec![h], "{label}: WPolygon must select");

        // Crossing, CPolygon and Fence continue to select it.
        let mid_x = (drawn.min.x + drawn.max.x) * 0.5;
        let partial = Bounds2::new(Vec2::new(drawn.min.x - margin, drawn.min.y - margin), Vec2::new(mid_x, drawn.max.y + margin));
        assert_eq!(select_window(&d, &Space::Model, partial, true), vec![h], "{label}: Crossing selects");
        assert_eq!(select_polygon(&d, &Space::Model, &rect_poly(partial), true), vec![h], "{label}: CPolygon selects");
        let fence = [Vec2::new(mid_x, drawn.min.y - 1.0), Vec2::new(mid_x, drawn.max.y + 1.0)];
        assert_eq!(select_fence(&d, &Space::Model, &fence), vec![h], "{label}: Fence selects");

        // A window that leaves part of the drawn strokes outside must NOT select it.
        assert!(select_window(&d, &Space::Model, partial, false).is_empty(), "{label}: partial Window must miss");
        assert!(select_polygon(&d, &Space::Model, &rect_poly(partial), false).is_empty(), "{label}: partial WPolygon must miss");
    }
}

#[test]
fn window_and_wpolygon_select_nested_rotated_scaled_refs_and_reject_outside_parts() {
    let mut d = Drawing::new_metric();

    let mut inner = Block::new("INNER");
    inner.entities.push(Entity::new(Handle(20), narrow_text("IIIIIIIIII", 2.0)));
    inner.entities.push(Entity::new(Handle(21), narrow_tolerance()));
    d.blocks.insert("INNER".into(), Arc::new(inner));

    let mut outer = Block::new("OUTER");
    outer.entities.push(Entity::new(
        Handle(22),
        EntityKind::Insert(Insert {
            block: "INNER".into(),
            insert: Vec3::new(2.0, 1.0, 0.0),
            scale: Vec3::new(1.5, 1.5, 1.0),
            rotation: std::f64::consts::FRAC_PI_6,
            ..Insert::default()
        }),
    ));
    d.blocks.insert("OUTER".into(), Arc::new(outer));

    let nested_ref = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "OUTER".into(),
                insert: Vec3::new(10.0, 10.0, 0.0),
                scale: Vec3::new(1.2, 0.7, 1.0),
                rotation: std::f64::consts::FRAC_PI_4,
                ..Insert::default()
            }),
        )
        .unwrap();

    // A second block reference that also has a line extending well outside the text's drawn bounds.
    let mut with_tail = Block::new("WITH_TAIL");
    with_tail.entities.push(Entity::new(Handle(30), narrow_text("IIIIIIIIII", 2.0)));
    with_tail.entities.push(Entity::new(Handle(31), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })));
    d.blocks.insert("WITH_TAIL".into(), Arc::new(with_tail));
    let tail_ref = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "WITH_TAIL".into(), insert: Vec3::new(0.0, -40.0, 0.0), ..Insert::default() }),
        )
        .unwrap();

    let drawn = drawn_bounds(&d, nested_ref);
    let doc_box = entity_bounds(&d, d.entity(nested_ref).unwrap(), 0);
    assert!(doc_box.width() > drawn.width() || doc_box.height() > drawn.height());

    let eps = 0.05;
    let tight = drawn.expand(eps);
    assert!(!tight.contains_box(&doc_box), "tight box around rotated nested ref must be smaller than doc_box");
    assert_eq!(select_window(&d, &Space::Model, tight, false), vec![nested_ref]);
    assert_eq!(select_polygon(&d, &Space::Model, &rect_poly(tight), false), vec![nested_ref]);

    // A window covering only the text of WITH_TAIL (leaving its line outside) must NOT select it.
    let only_text = Bounds2::new(Vec2::new(-1.0, -42.0), Vec2::new(30.0, -35.0));
    assert!(!select_window(&d, &Space::Model, only_text, false).contains(&tail_ref));
    assert!(!select_polygon(&d, &Space::Model, &rect_poly(only_text), false).contains(&tail_ref));
}

#[test]
fn hostile_minsert_text_array_stays_bounded_in_window_selection() {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("HUGE_TXT");
    blk.entities.push(Entity::new(Handle(40), narrow_text("IIIIIIII", 1.0)));
    d.blocks.insert("HUGE_TXT".into(), Arc::new(blk));
    let h = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "HUGE_TXT".into(), rows: 500, cols: 500, row_spacing: 5.0, col_spacing: 5.0, ..Insert::default() }),
        )
        .unwrap();
    // Window touches one corner of the 500x500 array: must stay bounded and miss cleanly.
    let corner = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(10.0, 10.0));
    assert!(!select_window(&d, &Space::Model, corner, false).contains(&h));
    assert!(!select_polygon(&d, &Space::Model, &rect_poly(corner), false).contains(&h));

    // Exponentially nested block DAG with a tolerance frame at the leaf: must stay bounded.
    let mut leaf = Block::new("DAG_0");
    leaf.entities.push(Entity::new(Handle(50), narrow_tolerance()));
    d.blocks.insert("DAG_0".into(), Arc::new(leaf));
    for level in 1..=24 {
        let name = format!("DAG_{level}");
        let mut parent = Block::new(&name);
        let child = format!("DAG_{}", level - 1);
        parent.entities.push(Entity::new(Handle(50 + level * 2), EntityKind::Insert(Insert { block: child.clone(), ..Insert::default() })));
        parent.entities.push(Entity::new(
            Handle(51 + level * 2),
            EntityKind::Insert(Insert { block: child, insert: Vec3::new(20.0, 0.0, 0.0), ..Insert::default() }),
        ));
        d.blocks.insert(name, Arc::new(parent));
    }
    let dag = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "DAG_24".into(), insert: Vec3::new(0.0, -200.0, 0.0), ..Insert::default() }),
        )
        .unwrap();
    let dag_corner = Bounds2::new(Vec2::new(-1.0, -205.0), Vec2::new(5.0, -195.0));
    assert!(!select_window(&d, &Space::Model, dag_corner, false).contains(&dag));
    assert!(!select_polygon(&d, &Space::Model, &rect_poly(dag_corner), false).contains(&dag));
}
