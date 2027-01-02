//! Selecting a framed multiline text: its frame is part of what is drawn (#1430).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, EntityKind, MText, MTextBackground, Space};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use serde_json::json;

fn found(s: &mut Session, w: Bounds2, crossing: bool) -> usize {
    let r = s.execute("entities", &json!({"window": [[w.min.x, w.min.y], [w.max.x, w.max.y]], "crossing": crossing})).unwrap();
    r["entities"].as_array().unwrap().len()
}

#[test]
fn a_framed_text_window_and_crossing_selection_take_the_frame_with_them() {
    let mut s = Session::new();
    let text = MText {
        insert: Vec3::new(3.0, 2.0, 0.0),
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "Hello".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: Some(MTextBackground { mask: 16, color: None, scale: 3.0 }),
    };
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::MText(text)).unwrap();
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &Space::Model, &Default::default());
    let drawn = Bounds2::from_points(list.prims.iter().flat_map(|p| list.points(p).to_vec()));
    // The frame is 5 outside the text (factor 3, height 2.5).
    let all = Bounds2 { min: drawn.min - Vec2::new(0.1, 0.1), max: drawn.max + Vec2::new(0.1, 0.1) };
    let letters = Bounds2 { min: drawn.min + Vec2::new(4.0, 4.0), max: drawn.max - Vec2::new(4.0, 4.0) };
    assert_eq!(found(&mut s, all, false), 1, "a window round the frame");
    assert_eq!(found(&mut s, letters, false), 0, "a window round the letters only");
    let middle = (drawn.min.x + drawn.max.x) / 2.0;
    let top_line = Bounds2 { min: Vec2::new(middle - 0.2, drawn.max.y - 0.2), max: Vec2::new(middle + 0.2, drawn.max.y + 0.2) };
    assert_eq!(found(&mut s, top_line, true), 1, "a crossing window over the top line of the frame");
}
