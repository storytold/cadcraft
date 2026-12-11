//! A window selects a TEXT, ATTDEF or MTEXT when it holds what the text draws, turned with the
//! text or not (#3731). The document's box for text is an estimate from its number of characters
//! (and lines), which reaches past what the fonts draw on the side a justification or attachment
//! leaves open. A window that held all of a text tested that box, so it could miss the text. A
//! crossing window still selects the text by touching its box, as before.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Entity, EntityKind, HAlign, MText, RawTag, Space, Text, VAlign, entity_bounds};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use serde_json::{Value, json};

/// Rotations the tests turn the text by, in degrees: none, a right angle and an oblique angle.
const ROTATIONS: [f64; 3] = [0.0, 90.0, 30.0];
/// Justifications: left (baseline), centre, right and middle-centre.
const JUSTIFY: [&str; 4] = ["L", "C", "R", "MC"];

/// The points of what the renderer draws for `e` in model space (none when it draws nothing).
fn drawn_points(s: &Session, e: &Entity) -> Vec<Vec2> {
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &Space::Model, &Default::default());
    list.prims.iter().filter(|p| p.handle == e.handle).flat_map(|p| list.points(p).to_vec()).collect()
}

/// The points of what the renderer draws for `e`, which draws something.
fn drawn(s: &Session, e: &Entity) -> Vec<Vec2> {
    let pts = drawn_points(s, e);
    assert!(!pts.is_empty(), "the text draws strokes");
    pts
}

/// The last entity added, and the box of what it draws. The document's box for it must reach
/// past that box, or the case would not tell the two apart.
fn last_text(s: &Session) -> (Entity, Bounds2) {
    let e = s.doc().unwrap().model.last().unwrap().as_ref().clone();
    let ink = Bounds2::from_points(drawn(s, &e));
    let estimate = entity_bounds(s.doc().unwrap(), &e, 0);
    assert!(!ink.contains_box(&estimate), "the estimated box {estimate:?} reaches past the drawn text {ink:?}");
    (e, ink)
}

/// A session holding one TEXT of narrow characters, which draw narrower than the estimate.
fn one_text(rotation: f64, justify: &str) -> (Session, Entity, Bounds2) {
    let mut s = Session::new();
    s.execute("text", &json!({"at": [3.0, 2.0], "text": "1.1", "height": 0.5, "rotation": rotation, "justify": justify})).unwrap();
    let (e, ink) = last_text(&s);
    (s, e, ink)
}

/// The handles the `entities` query (MCP `query_entities`) finds in window `w`.
fn query(s: &mut Session, w: Bounds2, crossing: bool) -> Vec<Value> {
    let r = s.execute("entities", &json!({"window": [[w.min.x, w.min.y], [w.max.x, w.max.y]], "crossing": crossing})).unwrap();
    r["entities"].as_array().unwrap().iter().map(|e| e["handle"].clone()).collect()
}

/// Whether a window dragged from `w.min` to `w.max` with no command running selects `e`.
fn dragged(s: &mut Session, w: Bounds2, e: &Entity) -> bool {
    s.set_selection(Vec::new());
    assert!(s.begin_window(w.min));
    s.idle_click(w.max, false).unwrap();
    s.state().unwrap().selection.contains(&e.handle)
}

/// Whether `input`, an ERASE ended by one more Enter, erases `e`; the erase is undone. A window
/// that finds nothing ends ERASE by itself, and that Enter then starts it again: it is cancelled.
fn erases(s: &mut Session, input: &str, e: &Entity) -> bool {
    s.cmdline(input).unwrap();
    s.cmdline("").unwrap();
    if s.running.is_some() {
        s.cancel();
    }
    assert!(s.running.is_none(), "{input}: the command ended");
    let gone = s.doc().unwrap().entity(e.handle).is_none();
    if gone {
        s.undo().unwrap();
    }
    gone
}

/// Whether ERASE with the Window option from `w.min` to `w.max` erases `e`.
fn erased(s: &mut Session, w: Bounds2, e: &Entity) -> bool {
    erases(s, &format!("ERASE W {},{} {},{}", w.min.x, w.min.y, w.max.x, w.max.y), e)
}

/// `w` with one side moved in by `by`: 0 left, 1 bottom, 2 right, 3 top.
fn nudged(w: Bounds2, side: usize, by: f64) -> Bounds2 {
    let (mut min, mut max) = (w.min, w.max);
    match side {
        0 => min.x += by,
        1 => min.y += by,
        2 => max.x -= by,
        _ => max.y -= by,
    }
    Bounds2::new(min, max)
}

#[test]
fn a_window_on_the_edges_of_a_turned_text_selects_it() {
    for rotation in ROTATIONS {
        for justify in JUSTIFY {
            let (mut s, e, ink) = one_text(rotation, justify);
            let case = format!("{rotation} degrees, {justify}");
            let handle = json!(e.handle.hex());
            assert_eq!(query(&mut s, ink, false), vec![handle.clone()], "query, {case}");
            assert!(dragged(&mut s, ink, &e), "dragged window, {case}");
            assert!(erased(&mut s, ink, &e), "ERASE W, {case}");
            // A window that leaves out a sliver of the text on any side does not hold it.
            for side in 0..4 {
                let w = nudged(ink, side, 1e-3);
                assert!(query(&mut s, w, false).is_empty(), "query, {case}, side {side}");
                assert!(!dragged(&mut s, w, &e), "dragged window, {case}, side {side}");
                assert!(!erased(&mut s, w, &e), "ERASE W, {case}, side {side}");
            }
        }
    }
}

#[test]
fn a_crossing_window_still_selects_a_text_it_touches() {
    for rotation in ROTATIONS {
        for justify in JUSTIFY {
            let (mut s, e, ink) = one_text(rotation, justify);
            let handle = json!(e.handle.hex());
            for w in [ink, nudged(ink, 0, 1e-3), nudged(ink, 1, 1e-3), nudged(ink, 2, 1e-3), nudged(ink, 3, 1e-3)] {
                assert_eq!(query(&mut s, w, true), vec![handle.clone()], "{rotation} degrees, {justify}: {w:?}");
            }
            // One clear of the text's box selects nothing.
            let b = entity_bounds(s.doc().unwrap(), &e, 0);
            // Unturned and left-justified, its box reaches right of the strokes (the estimate
            // counts 0.9 of the height a character); a crossing window there, touching the
            // box and no stroke, still selects it, as before. For the other justifications
            // the box ends at or inside the strokes' edge, so no such window exists.
            if rotation == 0.0 && justify == "L" {
                assert!(b.max.x > ink.max.x + 0.02, "{justify}: the box reaches right of the strokes");
                let mid = (ink.min.y + ink.max.y) / 2.0;
                let past = Bounds2::new(Vec2::new(ink.max.x + 0.01, mid), Vec2::new(b.max.x + 0.01, mid + 0.01));
                assert_eq!(query(&mut s, past, true), vec![handle.clone()], "{justify}: crossing past the strokes");
            }
            let clear = Bounds2::new(Vec2::new(b.max.x + 0.1, b.min.y), Vec2::new(b.max.x + 1.0, b.max.y));
            assert!(query(&mut s, clear, true).is_empty(), "{rotation} degrees, {justify}");
        }
    }
}

/// The reported case: three labels 0.09375 high, turned by a right angle, whose drawn text
/// starts at y = 11.277, inside the window (-1.25, 11.22)-(14.10, 21.60). Justified to their end,
/// they run up from there, and their estimated box hangs below the window's bottom edge (while
/// one down to y = 10.9 holds it).
#[test]
fn turned_labels_inside_a_window_are_selected() {
    let mut s = Session::new();
    let w = Bounds2::new(Vec2::new(-1.25, 11.22), Vec2::new(14.10, 21.60));
    let lower = Bounds2::new(Vec2::new(-1.25, 10.9), Vec2::new(14.10, 21.60));
    let mut labels = Vec::new();
    for (x, value) in [(1.0, "1.1.1.1"), (5.0, "11.11.1"), (9.0, "1.11.11")] {
        // Measure where the label draws, then place it so its drawn start is at y = 11.277.
        let label = |s: &mut Session, y: f64| {
            s.execute("text", &json!({"at": [x, y], "text": value, "height": 0.09375, "rotation": 90, "justify": "R"})).unwrap();
            last_text(s)
        };
        let (probe, ink) = label(&mut s, 0.0);
        s.execute("erase", &json!({"handles": [probe.handle.hex()]})).unwrap();
        let (e, ink_at) = label(&mut s, 11.277 - ink.min.y);
        let estimate = entity_bounds(s.doc().unwrap(), &e, 0);
        assert!(w.contains_box(&ink_at), "{value} draws inside the window: {ink_at:?}");
        assert!(!w.contains_box(&estimate) && lower.contains_box(&estimate), "{value}: the estimate {estimate:?} hangs below 11.22");
        labels.push(e);
    }
    assert_eq!(query(&mut s, w, false).len(), 3);
    s.script(&format!("ERASE W {},{} {},{}\n\n", w.min.x, w.min.y, w.max.x, w.max.y)).unwrap();
    for e in &labels {
        assert!(s.doc().unwrap().entity(e.handle).is_none(), "{e:?} erased");
    }
}

/// The corners of the box of `pts` in the frame turned by `deg` about `o`, grown by `grow` on
/// each side but `side` (0 left, 1 bottom, 2 right, 3 top), which is pulled in by `grow` instead.
fn turned_box(pts: &[Vec2], o: Vec2, deg: f64, grow: f64, side: Option<usize>) -> [Vec2; 4] {
    let r = deg.to_radians();
    let local = Bounds2::from_points(pts.iter().map(|p| (*p - o).rotate(-r)));
    let mut b = local.expand(grow);
    if let Some(side) = side {
        b = nudged(b, side, 2.0 * grow);
    }
    [b.min, Vec2::new(b.max.x, b.min.y), b.max, Vec2::new(b.min.x, b.max.y)].map(|c| o + c.rotate(r))
}

#[test]
fn a_window_polygon_turned_with_a_text_selects_it() {
    for rotation in ROTATIONS {
        for justify in JUSTIFY {
            let (mut s, e, _) = one_text(rotation, justify);
            let pts = drawn(&s, &e);
            let o = Vec2::new(3.0, 2.0);
            // The polygon ends with one Enter and the selection with the one `erases` gives.
            let mut wp = |poly: [Vec2; 4]| {
                let corners: Vec<String> = poly.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
                s.cmdline(&format!("ERASE WP {}", corners.join(" "))).unwrap();
                erases(&mut s, "", &e)
            };
            let case = format!("{rotation} degrees, {justify}");
            assert!(wp(turned_box(&pts, o, rotation, 1e-3, None)), "{case}");
            for side in 0..4 {
                assert!(!wp(turned_box(&pts, o, rotation, 1e-3, Some(side))), "{case}, side {side}");
            }
        }
    }
}

#[test]
fn a_window_on_the_edges_of_an_attribute_definition_selects_it() {
    for justify in ["L", "C", "R"] {
        let mut s = Session::new();
        s.execute("attdef", &json!({"tag": "I1", "at": [3.0, 2.0], "height": 0.5, "justify": justify})).unwrap();
        let (e, ink) = last_text(&s);
        assert_eq!(query(&mut s, ink, false), vec![json!(e.handle.hex())], "{justify}");
        for side in 0..4 {
            assert!(query(&mut s, nudged(ink, side, 1e-3), false).is_empty(), "{justify}, side {side}");
        }
    }
}

/// An annotative text draws at the current annotation scale, and not at all when that scale
/// hides it; a text that matches the layout's orientation draws upright whatever its rotation.
/// A window holds each as it draws.
#[test]
fn a_window_holds_annotative_and_upright_text_as_drawn() {
    let held = |s: &mut Session, e: &Entity, ink: Bounds2, case: &str| {
        assert_eq!(query(s, ink, false), vec![json!(e.handle.hex())], "{case}");
        for side in 0..4 {
            assert!(query(s, nudged(ink, side, 1e-3), false).is_empty(), "{case}, side {side}");
        }
    };
    let mut s = Session::new();
    s.execute("style", &json!({"name": "Notes", "annotative": true, "current": true})).unwrap();
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:50"})).unwrap();
    s.execute("text", &json!({"at": [3.0, 2.0], "text": "1.1", "height": 0.5, "rotation": 30, "justify": "C"})).unwrap();
    let (e, ink) = last_text(&s);
    held(&mut s, &e, ink, "annotative at 1:50");
    // At a scale the text doesn't support, with ANNOALLVISIBLE 0, it draws nothing.
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:20"})).unwrap();
    s.execute("annovisible.current", &json!({})).unwrap();
    let everything = Bounds2::new(Vec2::new(-1e3, -1e3), Vec2::new(1e3, 1e3));
    assert!(query(&mut s, everything, false).is_empty(), "a hidden annotative text");

    let mut s = Session::new();
    let at = Vec3::new(3.0, 2.0, 0.0);
    let text = Text {
        insert: at,
        align_pt: Some(at),
        height: 0.5,
        value: "1.1".into(),
        rotation: std::f64::consts::FRAC_PI_2,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Center,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let common = Common { xdata: vec![tag(1001, "AcadAnnoPO"), tag(1070, "1")], ..Common::default() };
    s.doc_mut().unwrap().add(&Space::Model, common.clone(), EntityKind::Text(text)).unwrap();
    let (e, ink) = last_text(&s);
    assert!(ink.width() > ink.height(), "drawn upright: {ink:?}");
    held(&mut s, &e, ink, "upright");

    let mut s = Session::new();
    let note = MText {
        insert: Vec3::new(3.0, 2.0, 0.0),
        height: 0.5,
        width: 0.0,
        attach: 5,
        rotation: std::f64::consts::FRAC_PI_2,
        style: "Standard".into(),
        contents: "1.1".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    s.doc_mut().unwrap().add(&Space::Model, common, EntityKind::MText(note)).unwrap();
    let (e, ink) = last_text(&s);
    assert!(ink.width() > ink.height(), "MTEXT drawn upright: {ink:?}");
    held(&mut s, &e, ink, "upright MTEXT");
}

/// A TEXT of narrow characters at (3, 2), justified by `halign`/`valign`, added to `s`'s model.
fn add_text(s: &mut Session, value: &str, height: f64, rotation_deg: f64, halign: HAlign, valign: VAlign, edit: impl Fn(&mut Text)) {
    let at = Vec3::new(3.0, 2.0, 0.0);
    let mut t = Text {
        insert: at,
        align_pt: Some(at),
        height,
        value: value.into(),
        rotation: rotation_deg.to_radians(),
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign,
        valign,
        backwards: false,
        upside_down: false,
    };
    edit(&mut t);
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
}

/// Mirrored text (backwards, upside down) and slanted text (an obliquing angle) are held by
/// what they draw too, turned or not.
#[test]
fn a_window_holds_mirrored_and_slanted_text_as_drawn() {
    let variants: [(&str, fn(&mut Text)); 3] =
        [("backwards", |t| t.backwards = true), ("upside down", |t| t.upside_down = true), ("slanted", |t| t.oblique = 20f64.to_radians())];
    for (name, edit) in variants {
        for rotation in ROTATIONS {
            for (halign, valign) in [(HAlign::Left, VAlign::Baseline), (HAlign::Center, VAlign::Baseline), (HAlign::Right, VAlign::Top)] {
                let mut s = Session::new();
                add_text(&mut s, "1.1", 0.5, rotation, halign, valign, edit);
                let (e, ink) = last_text(&s);
                let case = format!("{name}, {rotation} degrees, {halign:?} {valign:?}");
                assert_eq!(query(&mut s, ink, false), vec![json!(e.handle.hex())], "{case}");
                assert!(erased(&mut s, ink, &e), "ERASE W, {case}");
                for side in 0..4 {
                    assert!(query(&mut s, nudged(ink, side, 1e-3), false).is_empty(), "{case}, side {side}");
                }
            }
        }
    }
}

/// Text that draws nothing (blank) is never held. Text with no usable height draws at a height of
/// one, as the renderer draws it, and a window that holds that takes it.
#[test]
fn a_window_holds_blank_and_zero_height_text_as_drawn() {
    let everything = Bounds2::new(Vec2::new(-1e3, -1e3), Vec2::new(1e3, 1e3));
    let mut s = Session::new();
    add_text(&mut s, "   ", 0.5, 30.0, HAlign::Center, VAlign::Baseline, |_| ());
    assert!(query(&mut s, everything, false).is_empty(), "blank text");
    for height in [0.0, -1.0] {
        let mut s = Session::new();
        add_text(&mut s, "1.1", height, 30.0, HAlign::Center, VAlign::Baseline, |_| ());
        let e = s.doc().unwrap().model.last().unwrap().as_ref().clone();
        let ink = Bounds2::from_points(drawn(&s, &e));
        assert!(ink.width() > 0.1, "height {height}: drawn at a usable height, {ink:?}");
        assert_eq!(query(&mut s, ink, false), vec![json!(e.handle.hex())], "height {height}");
    }
}

/// An MTEXT of narrow characters on two lines at (3, 2), attached by `justify`.
fn one_mtext(rotation: f64, justify: &str) -> (Session, Entity, Bounds2) {
    let mut s = Session::new();
    s.execute("mtext", &json!({"at": [3.0, 2.0], "text": r"1.1\P11", "height": 0.5, "rotation": rotation, "justify": justify})).unwrap();
    let (e, ink) = last_text(&s);
    (s, e, ink)
}

#[test]
fn a_window_on_the_edges_of_a_turned_mtext_selects_it() {
    for rotation in ROTATIONS {
        for justify in ["TL", "MC", "BR"] {
            let (mut s, e, ink) = one_mtext(rotation, justify);
            let case = format!("MTEXT {rotation} degrees, {justify}");
            assert_eq!(query(&mut s, ink, false), vec![json!(e.handle.hex())], "query, {case}");
            assert!(erased(&mut s, ink, &e), "ERASE W, {case}");
            for side in 0..4 {
                let w = nudged(ink, side, 1e-3);
                assert!(query(&mut s, w, false).is_empty(), "query, {case}, side {side}");
                assert!(!erased(&mut s, w, &e), "ERASE W, {case}, side {side}");
            }
            // A window polygon turned with it.
            let pts = drawn(&s, &e);
            let o = Vec2::new(3.0, 2.0);
            let mut wp = |poly: [Vec2; 4]| {
                let corners: Vec<String> = poly.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
                s.cmdline(&format!("ERASE WP {}", corners.join(" "))).unwrap();
                erases(&mut s, "", &e)
            };
            assert!(wp(turned_box(&pts, o, rotation, 1e-3, None)), "WP, {case}");
            assert!(!wp(turned_box(&pts, o, rotation, 1e-3, Some(1))), "WP, {case}, bottom");
        }
    }
}

/// A blank MTEXT draws nothing and is still selected by its frame; an MTEXT whose contents are
/// only formatting draws nothing either and keeps the document's box.
#[test]
fn mtext_that_draws_nothing_keeps_its_box() {
    let mut s = Session::new();
    s.execute("mtext", &json!({"at": [3.0, 2.0], "text": " ", "height": 0.5, "width": 4.0, "rotation": 30})).unwrap();
    s.execute("mtext", &json!({"at": [20.0, 2.0], "text": r"{\L}", "height": 0.5, "rotation": 30})).unwrap();
    let d = s.doc().unwrap();
    let texts: Vec<Entity> = d.model.iter().map(|e| e.as_ref().clone()).collect();
    for e in &texts {
        assert!(drawn_points(&s, e).is_empty(), "{e:?} draws nothing");
    }
    // The blank one is held by its frame, around (3, 2).
    let blank = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(10.0, 10.0));
    assert_eq!(query(&mut s, blank, false), vec![json!(texts[0].handle.hex())]);
    let b = entity_bounds(s.doc().unwrap(), &texts[1], 0);
    assert!(!b.is_empty(), "the formatting-only MTEXT has a box");
    assert_eq!(query(&mut s, b, false), vec![json!(texts[1].handle.hex())]);
}
