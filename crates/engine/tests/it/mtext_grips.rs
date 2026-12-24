//! MTEXT frame grips: the width grip sets the wrap width and, with columns, the column-height
//! grip sets the column height. Neither changes the character height.

use cadcraft_engine::doc::{EntityKind, Handle, MText, MTextColumnType, MTextColumns};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::grips::GripMode;
use cadcraft_engine::{Input, Session};
use serde_json::json;

fn setup() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("mtext", &json!({"at":[0,5],"text":"AAAA AAAA AAAA","height":1,"width":5})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    (s, h)
}

fn text(s: &Session, h: Handle) -> MText {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::MText(t) => t.clone(),
        _ => panic!("not MTEXT"),
    }
}

fn edit(s: &mut Session, h: Handle, f: impl FnOnce(&mut MText)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MText(t) = &mut e.kind {
                f(t);
            }
        })
        .unwrap();
}

fn columns(kind: MTextColumnType, auto_height: bool, heights: Vec<f64>) -> MTextColumns {
    MTextColumns { kind, count: 2, gutter: 0.5, height: 3.0, auto_height, heights, ..Default::default() }
}

fn lines(s: &Session, t: &MText) -> usize {
    cadcraft_render::layout_mtext_entity(s.doc().unwrap(), t).lines.len()
}

/// The top-left corner of the frame, from the width grip and the width.
fn top_left(s: &Session, h: Handle) -> Vec2 {
    let t = text(s, h);
    s.grips_of(h).unwrap()[1] - Vec2::new(t.width, 0.0).rotate(t.rotation)
}

#[test]
fn the_width_grip_rewraps_and_is_one_undo_step() {
    let (mut s, h) = setup();
    let before = text(&s, h);
    assert_eq!(s.grips_of(h).unwrap().len(), 2, "no columns: insertion and width only");
    let narrow_lines = lines(&s, &before);
    s.grip_edit(h, 1, Vec2::new(12.0, 50.0), GripMode::Stretch).unwrap();
    let wide = text(&s, h);
    assert_eq!(wide.width, 12.0);
    assert_eq!((wide.height, &wide.contents, wide.insert), (before.height, &before.contents, before.insert));
    assert!(lines(&s, &wide) < narrow_lines);
    s.undo().unwrap();
    assert_eq!(text(&s, h), before);
    s.redo().unwrap();
    assert_eq!(text(&s, h), wide);
    // The insertion grip still moves the text and leaves its width alone.
    s.grip_edit(h, 0, Vec2::new(3.0, 7.0), GripMode::Stretch).unwrap();
    assert_eq!(text(&s, h).insert.xy(), Vec2::new(3.0, 7.0));
    assert_eq!(text(&s, h).width, 12.0);
}

#[test]
fn text_without_wrapping_has_a_width_grip_at_its_right_edge() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.width = 0.0);
    let grips = s.grips_of(h).unwrap();
    assert_eq!(grips.len(), 2);
    assert!(grips[1].x > grips[0].x, "the grip is at the right edge of the text");
    let narrower = Vec2::new((grips[0].x + grips[1].x) / 2.0, grips[0].y);
    s.grip_edit(h, 1, narrower, GripMode::Stretch).unwrap();
    assert!(text(&s, h).width > 0.0);
    assert!(lines(&s, &text(&s, h)) > 1, "a width now wraps the text");
}

#[test]
fn the_height_grip_exists_only_with_columns_and_sets_the_column_height() {
    let (mut s, h) = setup();
    let plain = text(&s, h);
    assert!(s.grip_edit(h, 2, Vec2::new(2.0, 2.0), GripMode::Stretch).is_err());
    assert_eq!(text(&s, h), plain);

    edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Static, false, vec![])));
    let before = text(&s, h);
    let top = top_left(&s, h);
    let grips = s.grips_of(h).unwrap();
    assert_eq!(grips.len(), 3);
    assert!(grips[2].y < top.y, "the height grip is on the bottom edge");
    s.grip_edit(h, 2, Vec2::new(grips[2].x, top.y - 2.0), GripMode::Stretch).unwrap();
    let short = text(&s, h);
    assert!((short.columns.as_ref().unwrap().height - 2.0).abs() < 1e-9);
    assert_eq!((short.height, short.width, &short.contents), (before.height, before.width, &before.contents));
    assert!(top_left(&s, h).near(top, 1e-9));
    s.undo().unwrap();
    assert_eq!(text(&s, h), before);
}

#[test]
fn manual_dynamic_heights_change_only_the_first_column() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Dynamic, false, vec![3.0, 4.0])));
    let top = top_left(&s, h);
    let x = s.grips_of(h).unwrap()[2].x;
    s.grip_edit(h, 2, Vec2::new(x, top.y - 2.0), GripMode::Stretch).unwrap();
    let c = text(&s, h).columns.unwrap();
    assert_eq!(c.heights.len(), 2);
    assert!((c.heights[0] - 2.0).abs() < 1e-9);
    assert_eq!(c.heights[1], 4.0);
}

#[test]
fn a_rotated_bottom_right_text_keeps_its_top_left_corner() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| {
        t.rotation = std::f64::consts::FRAC_PI_2;
        t.attach = 9;
        t.columns = Some(columns(MTextColumnType::Static, false, vec![]));
    });
    let rotation = text(&s, h).rotation;
    let top = top_left(&s, h);
    s.grip_edit(h, 1, top + Vec2::new(8.0, 3.0).rotate(rotation), GripMode::Stretch).unwrap();
    assert!((text(&s, h).width - 8.0).abs() < 1e-9);
    assert!(top_left(&s, h).near(top, 1e-9));
    let bottom = s.grips_of(h).unwrap()[2];
    s.grip_edit(h, 2, bottom + Vec2::new(0.0, -1.0).rotate(rotation), GripMode::Stretch).unwrap();
    assert!(top_left(&s, h).near(top, 1e-9));
}

#[test]
fn preview_cancel_and_hostile_points_leave_the_drawing_alone() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Static, false, vec![])));
    let before = text(&s, h);
    s.start_grip_edit(&[(h, 1)]).unwrap();
    assert!(s.preview(Vec2::new(9.0, 5.0)).iter().any(|e| matches!(&e.kind, EntityKind::MText(t) if t.width == 9.0)));
    assert_eq!(text(&s, h), before);
    s.cancel();
    assert_eq!(text(&s, h), before);
    let top = top_left(&s, h);
    for (i, p) in [
        (1, top + Vec2::new(-1.0, 0.0)),
        (1, top),
        (2, top + Vec2::new(2.0, 0.5)),
        (2, top + Vec2::new(2.0, -0.5)),
        (1, Vec2::new(f64::NAN, 0.0)),
        (2, Vec2::new(0.0, f64::NEG_INFINITY)),
        (3, top),
        (usize::MAX, Vec2::ZERO),
    ] {
        assert!(s.grip_edit(h, i, p, GripMode::Stretch).is_err(), "grip {i} to {p:?}");
        assert_eq!(text(&s, h), before);
    }
    s.start_grip_edit(&[(h, 1)]).unwrap();
    s.input(Input::Point(top + Vec2::new(8.0, -1.0))).unwrap();
    assert_eq!(text(&s, h).width, 8.0);
    s.undo().unwrap();
    assert_eq!(text(&s, h), before);
}

fn set_annotative(s: &mut Session, h: Handle, on: bool) {
    s.execute("properties.set", &json!({ "handles": [h.hex()], "annotative": on })).unwrap();
}

/// An MTEXT with only its insertion grip: the frame grips are answered like any grip that is not
/// there, from every way in, and the insertion grip still moves the text.
fn assert_only_the_insertion_grip(s: &mut Session, h: Handle) {
    let before = text(s, h);
    let grips = s.grips_of(h).unwrap();
    assert_eq!(grips.len(), 1, "{grips:?}");
    let to = grips[0] + Vec2::new(40.0, 3.0);
    let modes = [GripMode::Stretch, GripMode::Move, GripMode::Rotate, GripMode::Scale, GripMode::Mirror];
    let no_start = s.start_grip_edit(&[(h, 7)]).unwrap_err().to_string();
    for i in [1, 2] {
        for mode in modes {
            let missing = s.grip_edit(h, 7, to, mode).unwrap_err().to_string();
            assert_eq!(s.grip_edit(h, i, to, mode).unwrap_err().to_string(), missing, "grip {i}, {mode:?}");
        }
        assert!(s.execute("grip.stretch", &json!({ "grips": [[h.hex(), i]], "delta": [1, 0] })).is_err(), "grip {i}");
        assert!(s.execute("grip.move", &json!({ "handle": h.hex(), "index": i, "to": [1, 1] })).is_err(), "grip {i}");
        assert_eq!(s.start_grip_edit(&[(h, i)]).unwrap_err().to_string(), no_start, "grip {i}");
    }
    assert_eq!(text(s, h), before);
    s.grip_edit(h, 0, to, GripMode::Stretch).unwrap();
    assert!(s.grips_of(h).unwrap()[0].near(to, 1e-6));
    s.undo().unwrap();
    assert_eq!(text(s, h), before);
}

#[test]
fn an_annotative_text_has_only_its_insertion_grip() {
    // Made annotative by its text style, then by the object's own property.
    for by_style in [true, false] {
        let mut s = Session::new();
        if by_style {
            s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
        }
        let r = s.execute("mtext", &json!({"at":[0,5],"text":"AAAA AAAA AAAA","height":1,"width":5})).unwrap();
        let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Static, false, vec![])));
        if !by_style {
            set_annotative(&mut s, h, true);
        }
        // At 1:1, at another scale, and through a viewport that shows that other scale.
        assert_only_the_insertion_grip(&mut s, h);
        s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
        s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
        assert_only_the_insertion_grip(&mut s, h);
        s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:1" })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
        let vh = vp["viewports"][0].as_str().and_then(Handle::parse_hex).unwrap();
        s.execute("viewport.set", &json!({ "handle": vh.hex(), "scale": "1:50", "center": [0, 0] })).unwrap();
        s.execute("mspace", &json!({ "handle": vh.hex() })).unwrap();
        assert_only_the_insertion_grip(&mut s, h);
    }
}

#[test]
fn a_text_whose_style_is_annotative_has_only_its_insertion_grip() {
    // The style turned annotative after the text was made, so the object holds no scale itself.
    let (mut s, h) = setup();
    let style = text(&s, h).style;
    s.execute("style", &json!({ "name": style, "annotative": true })).unwrap();
    assert!(s.doc().unwrap().entity(h).unwrap().common.anno_scales.is_empty());
    assert_only_the_insertion_grip(&mut s, h);
}

#[test]
fn switching_to_annotative_and_back_takes_and_returns_the_frame_grips() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Static, false, vec![])));
    let framed = s.grips_of(h).unwrap();
    assert_eq!(framed.len(), 3);
    set_annotative(&mut s, h, true);
    assert_only_the_insertion_grip(&mut s, h);
    set_annotative(&mut s, h, false);
    assert_eq!(s.grips_of(h).unwrap(), framed);
    s.grip_edit(h, 1, framed[1] + Vec2::new(2.0, 0.0), GripMode::Stretch).unwrap();
    assert!(text(&s, h).width > 5.0);
}

#[test]
fn a_shape_grip_never_sits_on_the_insertion_grip() {
    // Where a frame grip lands on the insertion point: the width grip of plain text and of one
    // column at attachment 3 (top right), the width grip of two columns without a gutter at
    // attachment 2 (top middle), the height grip of one column at attachment 8 (bottom middle).
    let configs = [None, Some((1, 0.5)), Some((1, 0.0)), Some((2, 0.0)), Some((2, 0.5))];
    for (config, attach) in configs.into_iter().flat_map(|c| (1..=9).map(move |a| (c, a))) {
        let (mut s, h) = setup();
        edit(&mut s, h, |t| {
            t.attach = attach;
            t.columns = config.map(|(count, gutter)| MTextColumns { count, gutter, ..columns(MTextColumnType::Static, false, vec![]) });
        });
        let grips = s.grips_of(h).unwrap();
        assert_eq!(grips.len(), if config.is_some() { 3 } else { 2 });
        let apart = grips.iter().enumerate().all(|(i, g)| grips[..i].iter().all(|o| g.dist(*o) > 1e-6));
        assert!(apart, "columns {config:?}, attachment {attach}: {grips:?}");
        // The grip a click finds is the one asked for: it can be edited.
        let before = text(&s, h).width;
        s.grip_edit(h, 1, grips[1] + Vec2::new(1.0, 0.0), GripMode::Stretch).unwrap();
        assert!(text(&s, h).width > before, "columns {config:?}, attachment {attach}");
    }
}

#[test]
fn columns_running_right_to_left_keep_the_boxs_top_left_corner() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(MTextColumns { flow_reversed: true, ..columns(MTextColumnType::Static, false, vec![]) }));
    let corner = |s: &Session| {
        let b = cadcraft_render::layout_mtext_entity(s.doc().unwrap(), &text(s, h)).bounds;
        Vec2::new(b.min.x, b.max.y)
    };
    let top = corner(&s);
    let grip = s.grips_of(h).unwrap()[1];
    s.grip_edit(h, 1, grip + Vec2::new(2.0, 0.0), GripMode::Stretch).unwrap();
    assert!(text(&s, h).width > 5.0);
    assert!(corner(&s).near(top, 1e-9));
}

#[test]
fn a_one_entry_height_list_keeps_the_later_columns_height() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(columns(MTextColumnType::Dynamic, false, vec![3.0])));
    let top = top_left(&s, h);
    let x = s.grips_of(h).unwrap()[2].x;
    s.grip_edit(h, 2, Vec2::new(x, top.y - 2.0), GripMode::Stretch).unwrap();
    let c = text(&s, h).columns.unwrap();
    assert_eq!(c.heights.len(), 2);
    assert!((c.heights[0] - 2.0).abs() < 1e-9);
    assert_eq!(c.heights[1], 3.0);
}

#[test]
fn reversed_columns_follow_the_width_grip_exactly() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| t.columns = Some(MTextColumns { flow_reversed: true, ..columns(MTextColumnType::Static, false, vec![]) }));
    let grip = s.grips_of(h).unwrap()[1];
    s.grip_edit(h, 1, grip + Vec2::new(2.0, 0.0), GripMode::Stretch).unwrap();
    // The width is per column: two columns, one gutter, so the box grows by twice the column
    // growth and the grip must land where it was dragged.
    let after = s.grips_of(h).unwrap()[1];
    assert!(after.near(grip + Vec2::new(2.0, 0.0), 1e-6), "{grip:?} -> {after:?}");
    assert!((text(&s, h).width - 6.0).abs() < 1e-6);
}

#[test]
fn the_column_height_cannot_go_below_the_formatted_line_height() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| {
        t.contents = "\\H3x;X".into();
        t.columns = Some(columns(MTextColumnType::Static, false, vec![]));
    });
    let top = top_left(&s, h);
    let x = s.grips_of(h).unwrap()[2].x;
    // The line is three units tall, though the character height is one.
    let _ = s.grip_edit(h, 2, Vec2::new(x, top.y - 2.0), GripMode::Stretch);
    assert_eq!(text(&s, h).columns.unwrap().height, 3.0);
    s.grip_edit(h, 2, Vec2::new(x, top.y - 4.0), GripMode::Stretch).unwrap();
    assert_eq!(text(&s, h).columns.unwrap().height, 4.0);
}

#[test]
fn hot_grips_give_the_same_result_in_either_order() {
    let run = |order: [usize; 2]| {
        let (mut s, h) = setup();
        let grips: Vec<_> = order.iter().map(|i| json!([h.hex(), i])).collect();
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [2, 0] })).unwrap();
        let t = text(&s, h);
        (t.width, t.insert.x)
    };
    let (w, x) = run([0, 1]);
    assert_eq!((w, x), run([1, 0]));
    assert!((w - 5.0).abs() < 1e-9 && (x - 2.0).abs() < 1e-9, "{w} {x}");
}

#[test]
fn reversed_dynamic_columns_land_the_grip_where_it_was_dragged() {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| {
        t.attach = 1;
        t.contents = "A A".into();
        t.width = 1.0;
        t.columns = Some(MTextColumns { flow_reversed: true, height: 1.0, ..columns(MTextColumnType::Dynamic, false, vec![]) });
    });
    // Two columns now; a wide target makes the text fit one, so the width is solved for the
    // count the new layout has, not the old one.
    let grip = s.grips_of(h).unwrap()[1];
    let to = Vec2::new(100.0, grip.y);
    s.grip_edit(h, 1, to, GripMode::Stretch).unwrap();
    let after = s.grips_of(h).unwrap()[1];
    assert!(after.near(to, 1e-6), "{to:?} -> {after:?}");
}

/// Dynamic right-to-left text in 1-unit-high columns: one line per column.
fn reversed_dynamic_words() -> (Session, Handle) {
    let (mut s, h) = setup();
    edit(&mut s, h, |t| {
        t.attach = 1;
        t.width = 20.0;
        t.columns =
            Some(MTextColumns { flow_reversed: true, count: 2, gutter: 0.0, height: 1.0, ..columns(MTextColumnType::Dynamic, false, vec![]) });
    });
    (s, h)
}

#[test]
fn reversed_dynamic_columns_can_grow_past_the_stored_count() {
    // One column at width 20; a target of 10.4 is reached with three narrower columns, more than
    // both the stored count (2) and the current one (1).
    let (mut s, h) = reversed_dynamic_words();
    let top = top_left(&s, h);
    let to = Vec2::new(top.x + 10.4, s.grips_of(h).unwrap()[1].y);
    s.grip_edit(h, 1, to, GripMode::Stretch).unwrap();
    let after = s.grips_of(h).unwrap()[1];
    assert!(after.near(to, 1e-6), "{to:?} -> {after:?}");
}

#[test]
fn a_reversed_dynamic_width_grip_lands_where_dragged_or_stays() {
    // Whatever the target, the grip ends exactly there or the edit is refused: never somewhere
    // in between.
    let (s0, h) = reversed_dynamic_words();
    let top = top_left(&s0, h);
    drop(s0);
    let mut landed = 0;
    for i in 1..=240 {
        let mut s = reversed_dynamic_words().0;
        let before = s.grips_of(h).unwrap()[1];
        let to = Vec2::new(top.x + f64::from(i) * 0.25, before.y);
        let _ = s.grip_edit(h, 1, to, GripMode::Stretch);
        let after = s.grips_of(h).unwrap()[1];
        if !after.near(before, 1e-9) {
            assert!(after.near(to, 1e-6), "target {to:?}, grip {after:?}");
            landed += 1;
        }
    }
    assert!(landed > 100, "only {landed} of 240 targets were reachable");
}

#[test]
fn a_reversed_width_grip_finds_a_count_the_first_iteration_skips() {
    // Formatted lines make the column count fall as the width falls: 7.5 gives two columns and
    // 3.75 one, so iterating the count alternates 1, 2, 1, 2. Three columns of 2.5 reach the
    // edge exactly.
    let (mut s, h) = setup();
    edit(&mut s, h, |t| {
        t.attach = 1;
        t.contents = "{\\H0.5;A} A A {\\H2;A} {\\H2;A}".into();
        t.width = 1.0;
        t.columns =
            Some(MTextColumns { flow_reversed: true, count: 2, gutter: 0.0, height: 5.0, ..columns(MTextColumnType::Dynamic, false, vec![]) });
    });
    let anchor_x = {
        let b = cadcraft_render::layout_mtext_entity(s.doc().unwrap(), &text(&s, h)).bounds;
        b.min.x
    };
    let before = s.grips_of(h).unwrap()[1];
    let to = Vec2::new(anchor_x + 7.5, before.y);
    s.grip_edit(h, 1, to, GripMode::Stretch).unwrap();
    let after = s.grips_of(h).unwrap()[1];
    assert!(after.near(to, 1e-6), "{to:?} -> {after:?}");
    assert!((text(&s, h).width - 2.5).abs() < 1e-6, "width {}", text(&s, h).width);
}
