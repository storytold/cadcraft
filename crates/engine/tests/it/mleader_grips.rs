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
    let mut s = Session::new();
    let h = mleader(&mut s);
    let m0 = get(&s, h);
    s.execute("grip.stretch", &json!({ "grips": [[h.hex(), 0], [h.hex(), 1]], "delta": [-50, 0] })).unwrap();
    let m1 = get(&s, h);
    let t1 = m1.text.as_ref().unwrap();
    assert_eq!(t1.attach, 4);
    assert!(t1.insert.x > m1.landing.x);
    assert!((m1.landing.x - (m0.landing.x - 50.0)).abs() < 1e-6);
}
