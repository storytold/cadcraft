//! EXPLODE of a mirrored block reference leaves its text where the reference drew it (#5540).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, Block, Entity, EntityKind, HAlign, Insert, MText, MultilineAttrib, Text, VAlign};
use cadcraft_engine::geom::{Mat3, Vec2, Vec3};
use cadcraft_engine::render::{layout_mtext_entity, place_text_entity};
use serde_json::json;

fn block(s: &mut Session, name: &str, kinds: Vec<EntityKind>) {
    let d = s.doc_mut().unwrap();
    let mut b = Block::new(name);
    b.base = Vec3::new(1.0, 2.0, 0.0);
    for kind in kinds {
        let e = Entity::new(d.new_handle(), kind);
        b.entities.push(e);
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn reference(block: &str, scale: (f64, f64), rotation: f64) -> Insert {
    Insert { block: block.into(), insert: Vec3::new(10.0, -3.0, 0.0), scale: Vec3::new(scale.0, scale.1, 1.0), rotation, ..Default::default() }
}

/// Add `ins`, EXPLODE it and return the transform it drew with and the pieces.
fn explode(s: &mut Session, ins: Insert, command: &str) -> (Mat3, Vec<EntityKind>) {
    let d = s.doc_mut().unwrap();
    let base = d.block(&ins.block).unwrap().base.xy();
    let m = ins.transform(base);
    let h = d.add(&cadcraft_engine::doc::Space::Model, Default::default(), EntityKind::Insert(ins)).unwrap();
    let r = s.execute(command, &json!({"handles": [h.hex()]})).unwrap();
    let d = s.doc().unwrap();
    let pieces = r["handles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| d.entity(cadcraft_engine::doc::Handle::parse_hex(v.as_str().unwrap()).unwrap()).unwrap().kind.clone())
        .collect();
    (m, pieces)
}

fn text(halign: HAlign, valign: VAlign, rotation: f64) -> Text {
    let at = Vec3::new(3.0, 5.0, 0.0);
    let two = matches!(halign, HAlign::Aligned | HAlign::Fit);
    // Justified text is placed by its alignment point, apart from its insertion point.
    let align_pt = if two { Some(at + Vec2::from_angle(rotation).to3(0.0) * 9.0) } else { Some(at + Vec3::new(1.0, 0.7, 0.0)) };
    Text {
        insert: at,
        align_pt: (two || halign != HAlign::Left || valign != VAlign::Baseline).then_some(align_pt.unwrap()),
        height: 2.0,
        value: "Fg7".into(),
        rotation,
        width_factor: 0.8,
        oblique: 0.2,
        style: "Standard".into(),
        halign,
        valign,
        backwards: false,
        upside_down: false,
    }
}

fn points(s: &Session, t: &Text) -> Vec<Vec2> {
    let shaped = place_text_entity(s.doc().unwrap(), t, &t.value).0;
    shaped.strokes.into_iter().chain(shaped.glyphs.into_iter().flatten()).flatten().collect()
}

/// `got` draws what `was` draws through `m`.
#[track_caller]
fn same_picture(s: &Session, was: &Text, got: &Text, m: &Mat3) {
    let want: Vec<Vec2> = points(s, was).into_iter().map(|p| m.apply(p)).collect();
    let got_points = points(s, got);
    assert!(!want.is_empty());
    assert_eq!(want.len(), got_points.len(), "{got:?}");
    for (a, b) in want.iter().zip(&got_points) {
        assert!(a.dist(*b) < 1e-6, "{a:?} != {b:?} for {got:?}");
    }
}

/// X mirrored, Y mirrored, mirrored and turned, mirrored along a slant.
const MIRRORS: [((f64, f64), f64); 5] =
    [((-1.0, 1.0), 0.0), ((1.0, -1.0), 0.0), ((-2.0, 2.0), 0.7), ((1.0, -1.0), 2.1), ((-1.0, 1.0), std::f64::consts::FRAC_PI_2)];

#[test]
fn text_of_every_justification_is_drawn_where_the_block_drew_it() {
    let justifications = [
        (HAlign::Left, VAlign::Baseline),
        (HAlign::Left, VAlign::Top),
        (HAlign::Center, VAlign::Bottom),
        (HAlign::Right, VAlign::Middle),
        (HAlign::Middle, VAlign::Baseline),
        (HAlign::Aligned, VAlign::Baseline),
        (HAlign::Fit, VAlign::Baseline),
    ];
    for (scale, turn) in MIRRORS {
        for (halign, valign) in justifications {
            for rotation in [0.0, 0.4, std::f64::consts::FRAC_PI_2, 3.6] {
                for (backwards, upside_down) in [(false, false), (true, false), (false, true)] {
                    let was = Text { backwards, upside_down, ..text(halign, valign, rotation) };
                    check_text(was, scale, turn);
                }
            }
        }
    }
    // Aligned and fit text whose two points coincide are drawn at their own angle.
    for (scale, turn) in MIRRORS {
        for halign in [HAlign::Aligned, HAlign::Fit] {
            let t = text(halign, VAlign::Baseline, 0.4);
            check_text(Text { align_pt: Some(t.insert), ..t }, scale, turn);
        }
    }
}

#[track_caller]
fn check_text(was: Text, scale: (f64, f64), turn: f64) {
    let mut s = Session::new();
    block(&mut s, "B", vec![EntityKind::Text(was.clone())]);
    let (m, pieces) = explode(&mut s, reference("B", scale, turn), "explode");
    let [EntityKind::Text(got)] = &pieces[..] else { panic!("{pieces:?}") };
    assert!((0.0..std::f64::consts::TAU).contains(&got.rotation), "{got:?}");
    same_picture(&s, &was, got, &m);
}

/// An unevenly scaled text can't keep its shape (the size is the mean of the scales), but its
/// point, its line's direction and which way it is mirrored are the block's.
#[test]
fn an_unevenly_mirrored_text_runs_the_way_the_block_drew_it() {
    let was = text(HAlign::Left, VAlign::Baseline, 0.0);
    let mut s = Session::new();
    block(&mut s, "B", vec![EntityKind::Text(was)]);
    let (m, pieces) = explode(&mut s, reference("B", (-3.0, 1.0), 0.0), "explode");
    let [EntityKind::Text(got)] = &pieces[..] else { panic!("{pieces:?}") };
    let anchor = m.apply(Vec2::new(3.0, 5.0));
    assert!(got.backwards && !got.upside_down && got.rotation.abs() < 1e-9, "{got:?}");
    assert!(points(&s, got).iter().all(|p| p.x <= anchor.x + 1e-6));
}

#[test]
fn an_unevenly_mirrored_slanted_mtext_runs_along_the_blocks_line() {
    // The mirror turns the first line round and leaves the second, steeper one the way it ran.
    for rotation in [0.4, 1.4] {
        let mut s = Session::new();
        block(&mut s, "B", vec![EntityKind::MText(mtext(1, rotation))]);
        let (m, pieces) = explode(&mut s, reference("B", (-3.0, 1.0), 0.0), "explode");
        let [EntityKind::MText(got)] = &pieces[..] else { panic!("{pieces:?}") };
        let line = m.apply_vec(Vec2::from_angle(rotation)).normalized();
        assert!(Vec2::from_angle(got.rotation).dot(line).abs() > 1.0 - 1e-9, "{got:?}");
    }
}

/// The direction text runs in after EXPLODE does not depend on how small the reference is.
#[test]
fn a_tiny_mirrored_reference_turns_text_as_a_full_size_one_does() {
    let turns = |scale: (f64, f64), rotation: f64, turn: f64| {
        let mut s = Session::new();
        let inner = Insert {
            attribs: vec![Attrib { text: text(HAlign::Left, VAlign::Baseline, rotation), ..attrib("A", false, false) }],
            ..reference("INNER", (1.0, 1.0), 0.0)
        };
        let mut many = attrib("B", false, true);
        many.multiline.as_mut().unwrap().mtext.rotation = rotation;
        block(&mut s, "INNER", vec![]);
        block(
            &mut s,
            "B",
            vec![
                EntityKind::Text(text(HAlign::Left, VAlign::Baseline, rotation)),
                EntityKind::MText(mtext(1, rotation)),
                EntityKind::AttDef(many),
                EntityKind::Insert(inner),
            ],
        );
        let (_, pieces) = explode(&mut s, reference("B", scale, turn), "explode");
        let [EntityKind::Text(t), EntityKind::MText(m), EntityKind::AttDef(a), EntityKind::Insert(i)] = &pieces[..] else { panic!("{pieces:?}") };
        let text_turn = |t: &Text| (Vec2::from_angle(t.rotation), t.backwards, t.upside_down);
        let mtext_turn = |m: &MText| (Vec2::from_angle(m.rotation), m.attach);
        (text_turn(t), mtext_turn(m), mtext_turn(&a.multiline.as_ref().unwrap().mtext), text_turn(&i.attribs[0].text))
    };
    for (x, y) in [(-1.0, 1.0), (1.0, -1.0)] {
        // Across the mirror line and along it, the latter exactly 90 degrees from the former.
        for rotation in [0.0, 0.4, std::f64::consts::FRAC_PI_2, 3.6] {
            let full = turns((x, y), rotation, 0.0);
            let tiny = turns((x * 1e-10, y * 1e-10), rotation, 0.0);
            let same = |a: Vec2, b: Vec2| a.dist(b) < 1e-9;
            assert!(same(full.0.0, tiny.0.0) && same(full.1.0, tiny.1.0), "{rotation}: {full:?} {tiny:?}");
            assert!(same(full.2.0, tiny.2.0) && same(full.3.0, tiny.3.0), "{rotation}: {full:?} {tiny:?}");
            assert_eq!(
                (full.0.1, full.0.2, full.1.1, full.2.1, full.3.1, full.3.2),
                (tiny.0.1, tiny.0.2, tiny.1.1, tiny.2.1, tiny.3.1, tiny.3.2),
                "{rotation}"
            );
        }
    }
    // A line the mirror turns exactly 90 degrees is not turned round: it takes Upside down.
    for scale in [1.0, 1e-10] {
        let text = turns((-scale, scale), 0.0, std::f64::consts::FRAC_PI_2).0;
        assert!(!text.1 && text.2, "{scale}: {text:?}");
    }
}

#[test]
fn a_reference_that_is_not_mirrored_explodes_as_before() {
    for scale in [(1.0, 1.0), (-1.0, -1.0)] {
        let mut s = Session::new();
        let was = text(HAlign::Left, VAlign::Baseline, 0.3);
        block(&mut s, "B", vec![EntityKind::Text(was.clone()), EntityKind::MText(mtext(1, 0.0))]);
        let (m, pieces) = explode(&mut s, reference("B", scale, 0.0), "explode");
        let [EntityKind::Text(got), EntityKind::MText(got_m)] = &pieces[..] else { panic!("{pieces:?}") };
        let mut plain = EntityKind::Text(was);
        plain.transform(&m);
        assert_eq!(plain, EntityKind::Text(got.clone()));
        assert_eq!(got_m.attach, 1);
    }
}

fn mtext(attach: u8, rotation: f64) -> MText {
    MText {
        insert: Vec3::new(3.0, 5.0, 0.0),
        height: 2.0,
        width: 30.0,
        attach,
        rotation,
        style: "Standard".into(),
        contents: "Wide first line\\PII".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

/// The box of `got` is the mirror image of the box of `was`, and `got` reads forward.
#[track_caller]
fn same_box(s: &Session, was: &MText, got: &MText, m: &Mat3) {
    let d = s.doc().unwrap();
    let corners = |t: &MText| {
        // Measure the box in the text's own directions, so that a slanted text is compared tightly.
        let level = layout_mtext_entity(d, &MText { rotation: 0.0, ..t.clone() }).bounds;
        let o = t.insert.xy();
        [level.min, Vec2::new(level.max.x, level.min.y), level.max, Vec2::new(level.min.x, level.max.y)].map(|p| o + (p - o).rotate(t.rotation))
    };
    let want = corners(was).map(|p| m.apply(p));
    let slack = 0.3 * got.height;
    for p in corners(got) {
        assert!(want.iter().any(|q| q.dist(p) < slack), "{p:?} not in {want:?} for {got:?}");
    }
}

#[test]
fn mtext_reads_forward_over_the_box_the_block_drew_it_in() {
    for (scale, turn) in MIRRORS {
        for attach in 1..=9 {
            for rotation in [0.0, 0.4, std::f64::consts::FRAC_PI_2, 3.6] {
                let was = mtext(attach, rotation);
                let mut s = Session::new();
                block(&mut s, "B", vec![EntityKind::MText(was.clone())]);
                let (m, pieces) = explode(&mut s, reference("B", scale, turn), "explode");
                let [EntityKind::MText(got)] = &pieces[..] else { panic!("{pieces:?}") };
                same_box(&s, &was, got, &m);
                let along = |a: f64| Vec2::from_angle(a);
                let reflected = m.apply_vec(along(rotation)).normalized();
                assert!(along(got.rotation).dot(along(rotation)) >= -1e-9, "upside down: {got:?}");
                assert!(along(got.rotation).dot(reflected).abs() > 1.0 - 1e-9, "{got:?}");
            }
        }
    }
}

/// A file can hold an attachment point outside 1 to 9.
#[test]
fn an_mtext_with_no_such_attachment_point_still_explodes() {
    for attach in [0, 10, 255] {
        let mut s = Session::new();
        block(&mut s, "B", vec![EntityKind::MText(mtext(attach, 0.0))]);
        let (_, pieces) = explode(&mut s, reference("B", (-1.0, 1.0), 0.0), "explode");
        let [EntityKind::MText(got)] = &pieces[..] else { panic!("{pieces:?}") };
        assert!((1..=9).contains(&got.attach), "{got:?}");
    }
}

fn attrib(tag: &str, constant: bool, multiline: bool) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: Text { value: "Fg7".into(), ..text(HAlign::Left, VAlign::Baseline, 0.0) },
        invisible: false,
        constant,
        prompt: String::new(),
        props: Default::default(),
        multiline: multiline.then(|| MultilineAttrib { mtext: mtext(1, 0.0), read_as: "Fg7".into() }),
        modes: Default::default(),
    }
}

#[test]
fn an_attribute_definition_and_its_multiline_text_are_mirrored_too() {
    let was = attrib("A", false, true);
    let mut s = Session::new();
    block(&mut s, "B", vec![EntityKind::AttDef(was.clone())]);
    let (m, pieces) = explode(&mut s, reference("B", (-1.0, 1.0), 0.0), "explode");
    let [EntityKind::AttDef(got)] = &pieces[..] else { panic!("{pieces:?}") };
    assert!(got.text.backwards && got.text.rotation.abs() < 1e-9, "{got:?}");
    same_box(&s, &was.multiline.unwrap().mtext, &got.multiline.as_ref().unwrap().mtext, &m);
}

/// BURST turns a constant attribute's value into TEXT.
#[test]
fn burst_keeps_a_constant_attribute_where_the_block_drew_it() {
    let was = attrib("A", true, false);
    let mut s = Session::new();
    block(&mut s, "B", vec![EntityKind::AttDef(was.clone())]);
    let (m, pieces) = explode(&mut s, reference("B", (-1.0, 1.0), 0.0), "burst");
    let [EntityKind::Text(got)] = &pieces[..] else { panic!("{pieces:?}") };
    same_picture(&s, &was.text, got, &m);
}

#[test]
fn a_nested_reference_keeps_its_attributes_where_they_were_drawn() {
    let was = attrib("A", false, false);
    let multiline = attrib("B", false, true);
    let mut s = Session::new();
    block(&mut s, "INNER", vec![EntityKind::Text(text(HAlign::Left, VAlign::Baseline, 0.0))]);
    let inner = Insert { attribs: vec![was.clone(), multiline.clone()], ..reference("INNER", (1.0, 1.0), 0.0) };
    block(&mut s, "OUTER", vec![EntityKind::Insert(inner)]);
    let (m, pieces) = explode(&mut s, reference("OUTER", (-1.0, 1.0), 0.0), "explode");
    let [EntityKind::Insert(got)] = &pieces[..] else { panic!("{pieces:?}") };
    let [a, b] = &got.attribs[..] else { panic!("{got:?}") };
    same_picture(&s, &was.text, &a.text, &m);
    same_box(&s, &multiline.multiline.unwrap().mtext, &b.multiline.as_ref().unwrap().mtext, &m);
}
