//! Multileader landing grip flips to the side of the text facing the leader when dragged across
//! the leader (#5398).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, MLeader};
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::grips::GripMode;
use serde_json::json;

fn mleader(s: &mut Session) -> Handle {
    s.execute("mleader", &json!({ "points": [[0, 0], [10, 0]], "text": "MULTILEADER TEXT" })).unwrap();
    s.doc().unwrap().model.last().unwrap().handle
}

fn get(s: &Session, h: Handle) -> MLeader {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::MLeader(m) => m.clone(),
        other => panic!("not a multileader: {other:?}"),
    }
}

fn text_bounds(s: &Session, m: &MLeader) -> Bounds2 {
    cadcraft_render::layout_mtext_rows_entity(s.doc().unwrap(), m.text.as_ref().unwrap()).bounds
}

#[test]
fn dragging_landing_grip_across_leader_flips_landing_and_attachment() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let m0 = get(&s, h);
    let t0 = m0.text.as_ref().unwrap();
    let b0 = text_bounds(&s, &m0);
    let offset0 = b0.min.x - m0.landing.x;
    assert_eq!(t0.attach, 4);
    assert!(t0.insert.x > m0.landing.x);

    // Drag left without crossing the text's middle: landing stays on the left side.
    let small_delta = Vec2::new(-(b0.center().x - 1.0), 0.0);
    s.grip_edit(h, 1, m0.landing.xy() + small_delta, GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    let t1 = m1.text.as_ref().unwrap();
    assert_eq!(t1.attach, 4, "still left-attached before the leader passes text middle");
    assert!(t1.insert.x > m1.landing.x);

    // Drag left past the arrow so the text sits to the left of the arrow: landing moves to the
    // right side of the text, facing the arrow, without shifting the text box off the drag.
    let b1 = text_bounds(&s, &m1);
    let cross_delta = Vec2::new(-30.0, 0.0);
    s.grip_edit(h, 1, m1.landing.xy() + cross_delta, GripMode::Stretch).unwrap();
    let m2 = get(&s, h);
    let t2 = m2.text.as_ref().unwrap();
    let b2 = text_bounds(&s, &m2);
    assert_eq!(t2.attach, 6, "flipped to right attachment");
    assert!(m2.landing.x > t2.insert.x, "landing moved to the right side facing the arrow");
    assert!((b2.min.x - (b1.min.x + cross_delta.x)).abs() < 1e-6, "text stays where dragged: {b2:?} vs {b1:?}");
    assert!((b2.max.x - (b1.max.x + cross_delta.x)).abs() < 1e-6, "text width preserved: {b2:?} vs {b1:?}");
    assert!(((m2.landing.x - b2.max.x) - offset0).abs() < 1e-6, "dogleg + gap offset preserved");

    // Drag back to the right past the arrow: landing flips back to the left side.
    let back_delta = Vec2::new(45.0, 0.0);
    s.grip_edit(h, 1, m2.landing.xy() + back_delta, GripMode::Stretch).unwrap();
    let m3 = get(&s, h);
    let t3 = m3.text.as_ref().unwrap();
    let b3 = text_bounds(&s, &m3);
    assert_eq!(t3.attach, 4, "flipped back to left attachment");
    assert!(t3.insert.x > m3.landing.x, "landing returned to the left side facing the arrow");
    assert!((b3.min.x - (b2.min.x + back_delta.x)).abs() < 1e-6, "text stays where dragged back");
    assert!(((b3.min.x - m3.landing.x) - offset0).abs() < 1e-6, "offset preserved on return");
}

#[test]
fn preview_flips_landing_once_leader_passes_text_middle() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let m0 = get(&s, h);
    let b0 = text_bounds(&s, &m0);
    let mid0 = b0.center().x;

    s.set_selection(vec![h]);
    s.start_grip_edit(&[(h, 1)]).unwrap();

    // Cursor just before the arrow crosses the text's middle: landing stays on the left.
    let before_mid = m0.landing.xy() + Vec2::new(-(mid0 - 0.5), 0.0);
    let prev_before = s
        .preview(before_mid)
        .into_iter()
        .find_map(|e| if let EntityKind::MLeader(m) = e.kind { Some(m) } else { None })
        .expect("mleader preview before crossing");
    assert_eq!(prev_before.text.as_ref().unwrap().attach, 4);
    assert!(prev_before.text.as_ref().unwrap().insert.x > prev_before.landing.x);

    // Cursor just past the text's middle: preview flips the landing to the right side immediately.
    let after_mid = m0.landing.xy() + Vec2::new(-(mid0 + 0.5), 0.0);
    let prev_after = s
        .preview(after_mid)
        .into_iter()
        .find_map(|e| if let EntityKind::MLeader(m) = e.kind { Some(m) } else { None })
        .expect("mleader preview after crossing");
    let t_after = prev_after.text.as_ref().unwrap();
    let b_after = text_bounds(&s, &prev_after);
    assert_eq!(t_after.attach, 6);
    assert!(prev_after.landing.x > t_after.insert.x);
    assert!((b_after.center().x - (-0.5)).abs() < 1e-6, "text did not jump across the threshold: {b_after:?}");

    s.cancel();
}

#[test]
fn dragging_arrow_grip_across_text_flips_landing_and_keeps_text_in_place() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let m0 = get(&s, h);
    let b0 = text_bounds(&s, &m0);

    // Drag the arrowhead to the far right of the text: landing moves to the right side while the
    // text stays put.
    s.grip_edit(h, 0, Vec2::new(b0.max.x + 20.0, 0.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    let t1 = m1.text.as_ref().unwrap();
    let b1 = text_bounds(&s, &m1);
    assert_eq!(t1.attach, 6);
    assert!(m1.landing.x > t1.insert.x);
    assert!((b1.min.x - b0.min.x).abs() < 1e-6 && (b1.max.x - b0.max.x).abs() < 1e-6, "text stayed put: {b1:?} vs {b0:?}");
}

#[test]
fn dragging_landing_grip_with_zero_dogleg_and_zero_gap_flips_both_ways() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                m.dogleg = 0.0;
                if let Some(t) = &mut m.text {
                    t.insert.x = m.landing.x;
                }
            }
        })
        .unwrap();
    let m0 = get(&s, h);
    s.grip_edit(h, 1, m0.landing.xy() + Vec2::new(-30.0, 0.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    let b1 = text_bounds(&s, &m1);
    assert_eq!(m1.text.as_ref().unwrap().attach, 6);
    assert!((m1.landing.x - b1.max.x).abs() < 1e-6);

    s.grip_edit(h, 1, m1.landing.xy() + Vec2::new(45.0, 0.0), GripMode::Stretch).unwrap();
    let m2 = get(&s, h);
    let b2 = text_bounds(&s, &m2);
    assert_eq!(m2.text.as_ref().unwrap().attach, 4);
    assert!((m2.landing.x - b2.min.x).abs() < 1e-6);
}

#[test]
fn dragging_both_mleader_grips_together_moves_without_flipping() {
    for delta in [Vec2::new(50.0, 0.0), Vec2::new(-50.0, 0.0)] {
        for order in [[0usize, 1], [1, 0]] {
            let mut s = Session::new();
            let h = mleader(&mut s);
            let m0 = get(&s, h);
            let b0 = text_bounds(&s, &m0);
            let grips = json!([[h.hex(), order[0]], [h.hex(), order[1]]]);
            s.execute("grip.stretch", &json!({ "grips": grips, "delta": [delta.x, delta.y] })).unwrap();

            let m1 = get(&s, h);
            let t1 = m1.text.as_ref().unwrap();
            let b1 = text_bounds(&s, &m1);
            assert_eq!(t1.attach, 4, "delta={delta:?} order={order:?}: attachment unchanged");
            assert!(t1.insert.x > m1.landing.x, "delta={delta:?} order={order:?}: landing stays on left side");
            assert!(m1.leaders[0][0].xy().near(m0.leaders[0][0].xy() + delta, 1e-6), "delta={delta:?} order={order:?}: arrow translated");
            assert!(m1.landing.xy().near(m0.landing.xy() + delta, 1e-6), "delta={delta:?} order={order:?}: landing translated");
            assert!(b1.min.near(b0.min + delta, 1e-6) && b1.max.near(b0.max + delta, 1e-6), "delta={delta:?} order={order:?}: text translated");
        }
    }
}

#[test]
fn dragging_one_leader_and_landing_of_two_leader_mleader_does_not_spuriously_flip() {
    for order in [[0usize, 2], [2, 0]] {
        let mut s = Session::new();
        let h = mleader(&mut s);
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind {
                    m.leaders = vec![vec![cadcraft_engine::geom::Vec3::new(0.0, 5.0, 0.0)], vec![cadcraft_engine::geom::Vec3::new(-5.0, -5.0, 0.0)]];
                }
            })
            .unwrap();
        let m0 = get(&s, h);
        let b0 = text_bounds(&s, &m0);
        let delta = Vec2::new(-50.0, 0.0);
        let grips = json!([[h.hex(), order[0]], [h.hex(), order[1]]]);
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [delta.x, delta.y] })).unwrap();

        let m1 = get(&s, h);
        let t1 = m1.text.as_ref().unwrap();
        let b1 = text_bounds(&s, &m1);
        assert_eq!(t1.attach, 4, "order={order:?}: straddling leaders keep original attachment");
        assert!(m1.landing.xy().near(m0.landing.xy() + delta, 1e-6), "order={order:?}: landing translated without flipping");
        assert!(b1.min.near(b0.min + delta, 1e-6) && b1.max.near(b0.max + delta, 1e-6), "order={order:?}: text translated");
    }
}

fn shown_mleader(s: &mut Session, h: Handle, scale: &str) -> (MLeader, Bounds2) {
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": scale })).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::MLeader(m) = d.anno_shown(d.entity(h).unwrap()) else {
        panic!("expected shown multileader");
    };
    let b = cadcraft_render::layout_mtext_rows_entity(d, m.text.as_ref().unwrap()).bounds;
    (m, b)
}

#[test]
fn stretching_arrow_on_multiscale_annotative_mleader_preserves_other_scales_text() {
    let mut s = Session::new();
    s.execute("mleaderstyle", &json!({ "name": "Anno", "annotative": true })).unwrap();
    let h = mleader(&mut s);
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:10" })).unwrap();

    let (m1_before, b1_before) = shown_mleader(&mut s, h, "1:1");
    let (m10_before, b10_before) = shown_mleader(&mut s, h, "1:10");

    // Stretch the arrow grip across the 1:10 text while 1:10 is active.
    let target = Vec2::new(b10_before.max.x + 20.0, 0.0);
    s.grip_edit(h, 0, target, GripMode::Stretch).unwrap();

    let (m10_after, b10_after) = shown_mleader(&mut s, h, "1:10");
    assert!(m10_after.leaders[0][0].xy().near(target, 1e-6), "arrowhead moved to target");
    assert_eq!(m10_after.text.as_ref().unwrap().attach, m10_before.text.as_ref().unwrap().attach);
    assert!(m10_after.landing.xy().near(m10_before.landing.xy(), 1e-6));
    assert!(b10_after.min.near(b10_before.min, 1e-6) && b10_after.max.near(b10_before.max, 1e-6));

    // Switching back to 1:1 shows its landing and text placement completely untouched.
    let (m1_after, b1_after) = shown_mleader(&mut s, h, "1:1");
    assert_eq!(m1_after.text.as_ref().unwrap().attach, m1_before.text.as_ref().unwrap().attach);
    assert!(m1_after.landing.xy().near(m1_before.landing.xy(), 1e-6), "1:1 landing unchanged: {:?} vs {:?}", m1_after.landing, m1_before.landing);
    assert!(b1_after.min.near(b1_before.min, 1e-6) && b1_after.max.near(b1_before.max, 1e-6), "1:1 text unchanged: {b1_after:?} vs {b1_before:?}");

    // Removing 1:1 leaves a single-scale annotative multileader at 1:10 whose arrow is already on
    // the right side: nudging it further right crosses nothing and leaves the landing alone, while
    // dragging it back left and across to the right flips cleanly.
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:10" })).unwrap();
    s.execute("objectscale", &json!({ "handles": [h.hex()], "delete": "1:1" })).unwrap();
    s.grip_edit(h, 0, target + Vec2::new(5.0, 0.0), GripMode::Stretch).unwrap();
    let (m10_nudged, _) = shown_mleader(&mut s, h, "1:10");
    assert_eq!(m10_nudged.text.as_ref().unwrap().attach, m10_before.text.as_ref().unwrap().attach, "nudge without crossing does not flip");

    s.grip_edit(h, 0, Vec2::new(b10_before.min.x - 20.0, 0.0), GripMode::Stretch).unwrap();
    s.grip_edit(h, 0, target, GripMode::Stretch).unwrap();
    let (m10_single, b10_single) = shown_mleader(&mut s, h, "1:10");
    assert_eq!(m10_single.text.as_ref().unwrap().attach, 6, "single-scale annotative mleader flips to right attachment when crossing");
    assert!(m10_single.landing.x > m10_single.text.as_ref().unwrap().insert.x);
    assert!(b10_single.min.near(b10_before.min, 1e-6) && b10_single.max.near(b10_before.max, 1e-6), "1:10 text stays put on flip");
}

fn line_at(s: &mut Session, a: Vec2, b: Vec2) -> Handle {
    s.execute("line", &json!({ "points": [[a.x, a.y], [b.x, b.y]] })).unwrap();
    s.doc().unwrap().model.last().unwrap().handle
}

fn line_ends(s: &Session, h: Handle) -> (Vec2, Vec2) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Line(l) => (l.a.xy(), l.b.xy()),
        other => panic!("not a line: {other:?}"),
    }
}

fn line_ends_in(preview: &[cadcraft_engine::doc::Entity]) -> (Vec2, Vec2) {
    preview
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a.xy(), l.b.xy())),
            _ => None,
        })
        .expect("line in preview")
}

fn mleader_in(preview: &[cadcraft_engine::doc::Entity]) -> MLeader {
    preview
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::MLeader(m) => Some(m.clone()),
            _ => None,
        })
        .expect("mleader in preview")
}

fn visible_span(s: &Session, m: &MLeader) -> (f64, f64) {
    let t = m.text.as_ref().unwrap();
    let (u0, u1) = cadcraft_render::mtext_content_span_entity(s.doc().unwrap(), t).expect("visible text span");
    let axis = Vec2::from_angle(t.rotation);
    let a = t.insert.xy() + axis * u0;
    let b = t.insert.xy() + axis * u1;
    (a.x.min(b.x), a.x.max(b.x))
}

#[test]
fn connected_line_stays_attached_when_landing_is_dragged_across_leader() {
    // (a) Dragging the landing grip across the leader (commit via grip_edit, grip.stretch, and preview).
    for via_multi in [false, true] {
        let mut s = Session::new();
        let mh = mleader(&mut s);
        let m0 = get(&s, mh);
        let lh = line_at(&mut s, m0.landing.xy(), m0.landing.xy() + Vec2::new(0.0, 10.0));
        let delta = Vec2::new(-30.0, 0.0);
        s.set_selection(vec![mh, lh]);

        s.start_grip_edit(&[(mh, 1)]).unwrap();
        let prev = s.preview(m0.landing.xy() + delta);
        let pm = mleader_in(&prev);
        let (pa, pb) = line_ends_in(&prev);
        assert_eq!(pm.text.as_ref().unwrap().attach, 6);
        assert!(pa.near(pm.landing.xy(), 1e-6), "case (a) preview: line detached from flipped landing: {pa:?} vs {:?}", pm.landing);
        assert!(pb.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6), "case (a) preview: far endpoint stayed put");
        s.cancel();

        if via_multi {
            s.execute("grip.stretch", &json!({ "grips": [[mh.hex(), 1]], "delta": [delta.x, delta.y] })).unwrap();
        } else {
            s.grip_edit(mh, 1, m0.landing.xy() + delta, GripMode::Stretch).unwrap();
        }
        let m1 = get(&s, mh);
        let (a1, b1) = line_ends(&s, lh);
        assert_eq!(m1.text.as_ref().unwrap().attach, 6);
        assert!(a1.near(m1.landing.xy(), 1e-6), "case (a) via_multi={via_multi}: line detached from flipped landing: {a1:?} vs {:?}", m1.landing);
        assert!(b1.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6));
    }
}

#[test]
fn connected_line_stays_attached_when_both_grips_dragged_together() {
    // (b) Dragging both arrow and landing together translates the connected line with the landing.
    let mut s = Session::new();
    let mh = mleader(&mut s);
    let m0 = get(&s, mh);
    let lh = line_at(&mut s, m0.landing.xy(), m0.landing.xy() + Vec2::new(0.0, 10.0));
    let delta = Vec2::new(25.0, 0.0);
    s.set_selection(vec![mh, lh]);
    s.execute("grip.stretch", &json!({ "grips": [[mh.hex(), 0], [mh.hex(), 1]], "delta": [delta.x, delta.y] })).unwrap();
    let m1 = get(&s, mh);
    let (a1, _) = line_ends(&s, lh);
    assert_eq!(m1.text.as_ref().unwrap().attach, 4, "case (b): dragging both arrow and landing translates without flipping");
    assert!(a1.near(m1.landing.xy(), 1e-6), "case (b): connected line stayed attached to landing");

    // Dragging landing and the hot line endpoint together across the arrow keeps them attached after the flip.
    let mut s = Session::new();
    let mh = mleader(&mut s);
    let m0 = get(&s, mh);
    let b0 = text_bounds(&s, &m0);
    let lh = line_at(&mut s, m0.landing.xy(), m0.landing.xy() + Vec2::new(0.0, 10.0));
    let delta = Vec2::new(-30.0, 0.0);
    s.set_selection(vec![mh, lh]);
    s.start_grip_edit(&[(mh, 1), (lh, 0)]).unwrap();
    let prev = s.preview(m0.landing.xy() + delta);
    let pm = mleader_in(&prev);
    let (pa, _) = line_ends_in(&prev);
    assert_eq!(pm.text.as_ref().unwrap().attach, 6);
    assert!(pa.near(pm.landing.xy(), 1e-6), "case (b) hot-line preview: line detached from flipped landing: {pa:?} vs {:?}", pm.landing);
    s.cancel();

    s.execute("grip.stretch", &json!({ "grips": [[mh.hex(), 1], [lh.hex(), 0]], "delta": [delta.x, delta.y] })).unwrap();
    let m1 = get(&s, mh);
    let (a1, _) = line_ends(&s, lh);
    assert_eq!(m1.text.as_ref().unwrap().attach, 6);
    assert!(a1.near(m1.landing.xy(), 1e-6), "case (b) hot-line: line detached from flipped landing: {a1:?} vs {:?}", m1.landing);
    assert!((text_bounds(&s, &m1).min.x - (b0.min.x + delta.x)).abs() < 1e-6);
}

#[test]
fn connected_line_stays_attached_when_arrow_is_dragged_across_text() {
    // (c) Dragging the arrow grip across the text while a line ends on the landing.
    for via_multi in [false, true] {
        let mut s = Session::new();
        let mh = mleader(&mut s);
        let m0 = get(&s, mh);
        let b0 = text_bounds(&s, &m0);
        let lh = line_at(&mut s, m0.landing.xy(), m0.landing.xy() + Vec2::new(0.0, 10.0));
        let arrow_to = Vec2::new(b0.max.x + 20.0, 0.0);
        let delta = arrow_to - m0.leaders[0][0].xy();
        s.set_selection(vec![mh, lh]);

        s.start_grip_edit(&[(mh, 0)]).unwrap();
        let prev = s.preview(arrow_to);
        let pm = mleader_in(&prev);
        let (pa, pb) = line_ends_in(&prev);
        assert_eq!(pm.text.as_ref().unwrap().attach, 6);
        assert!(pa.near(pm.landing.xy(), 1e-6), "case (c) preview: line detached from flipped landing: {pa:?} vs {:?}", pm.landing);
        assert!(pb.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6));
        s.cancel();

        if via_multi {
            s.execute("grip.stretch", &json!({ "grips": [[mh.hex(), 0]], "delta": [delta.x, delta.y] })).unwrap();
        } else {
            s.grip_edit(mh, 0, arrow_to, GripMode::Stretch).unwrap();
        }
        let m1 = get(&s, mh);
        let (a1, b1) = line_ends(&s, lh);
        assert_eq!(m1.text.as_ref().unwrap().attach, 6);
        assert!(a1.near(m1.landing.xy(), 1e-6), "case (c) via_multi={via_multi}: line detached from flipped landing: {a1:?} vs {:?}", m1.landing);
        assert!(b1.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6));
    }
}

#[test]
fn connected_line_stays_attached_when_line_endpoint_pulls_landing_across_leader() {
    // (d) Dragging the connected line's endpoint across the leader, pulling the mleader landing along.
    for via_multi in [false, true] {
        let mut s = Session::new();
        let mh = mleader(&mut s);
        let m0 = get(&s, mh);
        let lh = line_at(&mut s, m0.landing.xy(), m0.landing.xy() + Vec2::new(0.0, 10.0));
        let delta = Vec2::new(-30.0, 0.0);
        s.set_selection(vec![mh, lh]);

        s.start_grip_edit(&[(lh, 0)]).unwrap();
        let prev = s.preview(m0.landing.xy() + delta);
        let pm = mleader_in(&prev);
        let (pa, pb) = line_ends_in(&prev);
        assert_eq!(pm.text.as_ref().unwrap().attach, 6);
        assert!(pa.near(pm.landing.xy(), 1e-6), "case (d) preview: line detached from flipped landing: {pa:?} vs {:?}", pm.landing);
        assert!(pb.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6));
        s.cancel();

        if via_multi {
            s.execute("grip.stretch", &json!({ "grips": [[lh.hex(), 0]], "delta": [delta.x, delta.y] })).unwrap();
        } else {
            s.grip_edit(lh, 0, m0.landing.xy() + delta, GripMode::Stretch).unwrap();
        }
        let m1 = get(&s, mh);
        let (a1, b1) = line_ends(&s, lh);
        assert_eq!(m1.text.as_ref().unwrap().attach, 6);
        assert!(a1.near(m1.landing.xy(), 1e-6), "case (d) via_multi={via_multi}: line detached from flipped landing: {a1:?} vs {:?}", m1.landing);
        assert!(b1.near(m0.landing.xy() + Vec2::new(0.0, 10.0), 1e-6));
    }
}

#[test]
fn wide_wrap_width_flips_around_visible_text_without_jumping() {
    for contents in ["HI", "\\pql;HI"] {
        let mut s = Session::new();
        s.execute("mleader", &json!({ "points": [[0, 0], [10, 0]], "text": contents })).unwrap();
        let h = s.doc().unwrap().model.last().unwrap().handle;
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind
                    && let Some(t) = &mut m.text
                {
                    // Wrap box is far wider than the visible word "HI".
                    t.width = 50.0;
                }
            })
            .unwrap();
        let m0 = get(&s, h);
        let (vis_l0, vis_r0) = visible_span(&s, &m0);
        let vis_w = vis_r0 - vis_l0;
        let vis_mid0 = (vis_l0 + vis_r0) * 0.5;
        let offset0 = vis_l0 - m0.landing.x;
        assert!(vis_w < 10.0, "contents={contents}: expected short word, got width {vis_w}");

        // Move the arrow just past the visible words' midpoint (far short of the empty wrap box midpoint).
        let arrow_past_words = Vec2::new(vis_mid0 + 0.5, 0.0);
        s.grip_edit(h, 0, arrow_past_words, GripMode::Stretch).unwrap();
        let m1 = get(&s, h);
        let (vis_l1, vis_r1) = visible_span(&s, &m1);
        assert_eq!(m1.text.as_ref().unwrap().attach, 6, "contents={contents}: flipped around visible word midpoint");
        assert!((vis_l1 - vis_l0).abs() < 1e-6 && (vis_r1 - vis_r0).abs() < 1e-6, "contents={contents}: visible text stayed in place");
        assert!(((m1.landing.x - vis_r1) - offset0).abs() < 1e-6, "contents={contents}: landing hugged visible words, not empty wrap box");
        let dir1 = cadcraft_render::mleader_text_dogleg_dir(s.doc().unwrap(), &m1, m1.text.as_ref().unwrap());
        assert_eq!(dir1, -1.0, "contents={contents}: dogleg runs left toward visible words after flipping right");
        // Verify EXPLODE emits the dogleg pointing left (toward visible words), not right toward `t.insert`.
        s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
        let dogleg_end = s
            .doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Line(l) if l.a.xy().near(m1.landing.xy(), 1e-6) && (l.b.x - l.a.x).abs() > 1e-6 => Some(l.b.x),
                _ => None,
            })
            .expect("exploded dogleg line");
        assert!(dogleg_end < m1.landing.x, "contents={contents}: exploded dogleg points left toward visible text ({dogleg_end} vs {})", m1.landing.x);
        s.undo().unwrap();

        // Flip back to the left side.
        s.grip_edit(h, 0, Vec2::new(vis_mid0 - 5.0, 0.0), GripMode::Stretch).unwrap();
        let m2 = get(&s, h);
        let (vis_l2, vis_r2) = visible_span(&s, &m2);
        assert_eq!(m2.text.as_ref().unwrap().attach, 4, "contents={contents}: flipped back to left attachment");
        assert!((vis_l2 - vis_l0).abs() < 1e-6 && (vis_r2 - vis_r0).abs() < 1e-6, "contents={contents}: visible text stayed put on return");
        assert!(((vis_l2 - m2.landing.x) - offset0).abs() < 1e-6, "contents={contents}: landing returned cleanly");
    }
}

#[test]
fn rotated_mleader_keeps_landing_aligned_with_text_end() {
    let rot = std::f64::consts::FRAC_PI_4;
    let axis = Vec2::from_angle(rot);

    // Horizontal dogleg matching `draw_mleader`, text rotated 45 degrees.
    for attach in [4u8, 1] {
        let mut s = Session::new();
        let h = mleader(&mut s);
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind
                    && let Some(t) = &mut m.text
                {
                    t.rotation = rot;
                    t.attach = attach;
                }
            })
            .unwrap();
        let m0 = get(&s, h);
        let t0 = m0.text.as_ref().unwrap();
        let offset0 = t0.insert.x - m0.landing.x;
        let (u0, u1) = cadcraft_render::mtext_content_span_entity(s.doc().unwrap(), t0).unwrap();
        let vis_w = u1 - u0;

        s.grip_edit(h, 0, t0.insert.xy() + axis * (vis_w + 20.0), GripMode::Stretch).unwrap();
        let m1 = get(&s, h);
        let t1 = m1.text.as_ref().unwrap();
        assert_eq!(t1.attach, attach + 2, "attach={attach}: flipped right");
        assert!(t1.insert.xy().near(t0.insert.xy() + axis * vis_w, 1e-6), "attach={attach}: text stayed in place");
        assert!((m1.landing.y - t1.insert.y).abs() < 1e-6, "attach={attach}: landing followed rotated text end in Y");
        assert!(((m1.landing.x - t1.insert.x) - offset0).abs() < 1e-6, "attach={attach}: horizontal dogleg offset preserved");
    }

    // Axial dogleg aligned with the rotated text axis.
    let mut s = Session::new();
    let h = mleader(&mut s);
    let axial_offset = 2.0;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind
                && let Some(t) = &mut m.text
            {
                t.rotation = rot;
                let land = t.insert.xy() - axis * axial_offset;
                m.landing.x = land.x;
                m.landing.y = land.y;
            }
        })
        .unwrap();
    let m0 = get(&s, h);
    let t0 = m0.text.as_ref().unwrap();
    let (u0, u1) = cadcraft_render::mtext_content_span_entity(s.doc().unwrap(), t0).unwrap();
    let vis_w = u1 - u0;

    s.grip_edit(h, 0, t0.insert.xy() + axis * (vis_w + 20.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    let t1 = m1.text.as_ref().unwrap();
    assert_eq!(t1.attach, 6);
    assert!(t1.insert.xy().near(t0.insert.xy() + axis * vis_w, 1e-6));
    assert!(m1.landing.xy().near(t1.insert.xy() + axis * axial_offset, 1e-6), "landing stayed aligned on rotated text axis");
}

#[test]
fn rotated_45_vertical_arrow_drag_does_not_spuriously_flip() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let rot = std::f64::consts::FRAC_PI_4;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind
                && let Some(t) = &mut m.text
            {
                t.rotation = rot;
            }
        })
        .unwrap();
    let m0 = get(&s, h);
    s.grip_edit(h, 0, Vec2::new(0.0, 35.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    assert_eq!(m1.text.as_ref().unwrap().attach, 4, "arrow dragged straight up stays world-left of text");
    assert!(m1.landing.xy().near(m0.landing.xy(), 1e-6));
}

#[test]
fn vertical_90_mleader_flips_on_horizontal_cross_only() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind
                && let Some(t) = &mut m.text
            {
                t.rotation = std::f64::consts::FRAC_PI_2;
            }
        })
        .unwrap();
    let m0 = get(&s, h);
    let (min_x, max_x) = cadcraft_render::mtext_visible_x_span(s.doc().unwrap(), m0.text.as_ref().unwrap()).unwrap();
    let mid_x = (min_x + max_x) * 0.5;
    let offset0 = min_x - m0.landing.x;

    // Dragging the arrow vertically keeps it world-left: no flip.
    s.grip_edit(h, 0, Vec2::new(0.0, 40.0), GripMode::Stretch).unwrap();
    assert!(get(&s, h).landing.xy().near(m0.landing.xy(), 1e-6), "vertical arrow drag does not flip 90-degree text");

    // Dragging the arrow horizontally past the visible world-X midpoint flips the landing in X only.
    s.grip_edit(h, 0, Vec2::new(mid_x + 20.0, 0.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    assert_eq!(m1.text.as_ref().unwrap().attach, 4, "vertical text keeps its attachment row/col");
    assert!((m1.landing.y - m0.landing.y).abs() < 1e-6, "vertical text flips landing horizontally only");
    assert!(((m1.landing.x - max_x) - offset0).abs() < 1e-6, "landing mirrors cleanly across visible world-X bounds");
}

#[test]
fn obtuse_135_and_180_mleaders_flip_onto_correct_world_ends() {
    for rot in [3.0 * std::f64::consts::FRAC_PI_4, std::f64::consts::PI] {
        let mut s = Session::new();
        let h = mleader(&mut s);
        let axis = Vec2::from_angle(rot);
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind
                    && let Some(t) = &mut m.text
                {
                    t.rotation = rot;
                    t.attach = 4;
                    m.landing.x = t.insert.x + 2.0;
                    m.landing.y = t.insert.y;
                }
            })
            .unwrap();
        let m0 = get(&s, h);
        let t0 = m0.text.as_ref().unwrap();
        let (u0, u1) = cadcraft_render::mtext_content_span_entity(s.doc().unwrap(), t0).unwrap();
        let west_end = t0.insert.xy() + axis * u1;

        // Place leader east first (matches world-east landing), then drag world-west across text.
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind {
                    m.leaders[0][0].x = t0.insert.x + 20.0;
                }
            })
            .unwrap();
        s.grip_edit(h, 0, Vec2::new(west_end.x - 20.0, 0.0), GripMode::Stretch).unwrap();
        let m1 = get(&s, h);
        let t1 = m1.text.as_ref().unwrap();
        assert_eq!(t1.attach, 6, "rot={rot}: flipped to col 2 (world-west end for axis.x < 0)");
        assert!(t1.insert.xy().near(west_end, 1e-6), "rot={rot}: text stayed in place");
        assert!(m1.landing.x < west_end.x, "rot={rot}: landing moved west of west_end");
        assert!((t1.insert.x - (t0.insert.x + axis.x * (u1 - u0))).abs() < 1e-6);
    }
}

#[test]
fn hot_picture_is_not_pulled_off_diagonal_by_flipped_connected_mleader() {
    let mut s = Session::new();
    let mh = mleader(&mut s);
    let m0 = get(&s, mh);
    let land = m0.landing.xy();
    // Place an image whose corner (grip 0) sits right on the mleader's landing.
    let img = cadcraft_engine::doc::Image {
        insert: land.to3(0.0),
        u: cadcraft_engine::geom::Vec3::new(1.0, 0.0, 0.0),
        v: cadcraft_engine::geom::Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(10.0, 10.0),
        path: "fake.png".into(),
        name: "fake".into(),
        clip: Vec::new(),
        clipping: false,
        display: 7,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: Vec2::new(1.0, 1.0),
        resolution_units: 0,
    };
    let ih = s.add_entity(EntityKind::Image(img)).unwrap();
    s.set_selection(vec![ih, mh]);
    // Drag the picture's corner (grip 0) left so it pulls the mleader across the arrow and flips it.
    let target = land + Vec2::new(-30.0, 0.0);
    s.grip_edit(ih, 0, target, GripMode::Stretch).unwrap();
    let m1 = get(&s, mh);
    assert_eq!(m1.text.as_ref().unwrap().attach, 6, "connected mleader flipped");
    let ih_grips = s.grips_of(ih).unwrap();
    // The hot picture's opposite corner (grip 2) stayed put and its corner (grip 0) followed its own proportion,
    // NOT pulled to the mleader's flipped landing.
    assert!(ih_grips[2].near(land + Vec2::new(10.0, 10.0), 1e-6), "hot picture opposite corner stayed fixed");
    assert!(!ih_grips[0].near(m1.landing.xy(), 1e-6), "hot picture was not pulled off its diagonal by flipped mleader");
}

#[test]
fn precrossed_mleader_does_not_flip_on_unrelated_bend_or_arrow_nudge() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                // 3-point leader [arrow, bend, landing] already crossing left-attached text.
                m.leaders = vec![vec![cadcraft_engine::geom::Vec3::new(0.0, 0.0, 0.0), cadcraft_engine::geom::Vec3::new(40.0, 0.0, 0.0)]];
            }
        })
        .unwrap();
    let m0 = get(&s, h);
    assert_eq!(m0.text.as_ref().unwrap().attach, 4);

    // Nudging the bend vertex vertically without crossing the text leaves the landing alone.
    s.grip_edit(h, 1, Vec2::new(40.0, 2.0), GripMode::Stretch).unwrap();
    let m1 = get(&s, h);
    assert_eq!(m1.text.as_ref().unwrap().attach, 4, "vertical bend nudge does not flip pre-crossed mleader");
    assert!(m1.landing.xy().near(m0.landing.xy(), 1e-6));

    // Nudging the arrowhead (bend vertex unchanged) leaves the landing alone.
    s.grip_edit(h, 0, Vec2::new(-5.0, 3.0), GripMode::Stretch).unwrap();
    let m2 = get(&s, h);
    assert_eq!(m2.text.as_ref().unwrap().attach, 4, "arrow nudge on 3-pt pre-crossed mleader does not flip");
    assert!(m2.landing.xy().near(m0.landing.xy(), 1e-6));

    // Dragging the bend vertex to the left side aligns with the landing (still attach 4), and then
    // dragging it back across to the right side DOES cross and flips to attach 6.
    s.grip_edit(h, 1, Vec2::new(-5.0, 2.0), GripMode::Stretch).unwrap();
    assert_eq!(get(&s, h).text.as_ref().unwrap().attach, 4);
    s.grip_edit(h, 1, Vec2::new(40.0, 2.0), GripMode::Stretch).unwrap();
    let m4 = get(&s, h);
    assert_eq!(m4.text.as_ref().unwrap().attach, 6, "crossing the text flips the landing");
    assert!(m4.landing.x > m4.text.as_ref().unwrap().insert.x);
}
